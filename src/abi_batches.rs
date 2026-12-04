//! Explicit bounded acquisition of independent message owners.
use super::*;
use crate::abi_views::{pls_message_view, publish};
use crate::api::internal::LocalPoolTransport;

#[repr(C)]
pub struct ViewStreamText {
    pub(crate) data: *const u8,
    pub(crate) len: usize,
}

// The caller keeps the array and each byte span valid for the whole call.
pub(super) unsafe fn tag_spans<'a>(
    tags: *const ViewStreamText,
    count: usize,
) -> Result<Vec<&'a str>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if tags.is_null() {
        return Err(Error::new(ErrorKind::Usage).with_message("null tag array"));
    }
    unsafe { std::slice::from_raw_parts(tags, count) }
        .iter()
        .map(|span| {
            let bytes = if span.len == 0 {
                &[][..]
            } else {
                unsafe { feed_input_bytes(span.data, span.len, "tag bytes") }?
            };
            std::str::from_utf8(bytes)
                .map_err(|_| Error::new(ErrorKind::Usage).with_message("tag is not UTF-8"))
        })
        .collect()
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_feed_many_json(
    pool: *mut pls_pool,
    messages: *const ViewStreamText,
    count: usize,
    options: *const pls_feed_options,
    out: *mut pls_feed_receipt,
    error: *mut *mut pls_error,
) -> i32 {
    feed_batch(
        pool,
        messages,
        count,
        options,
        out,
        error,
        |source, json, tags| crate::view::MessageView::from_text_json(json, tags, source),
    )
}

fn feed_batch(
    pool: *mut pls_pool,
    messages: *const ViewStreamText,
    count: usize,
    options: *const pls_feed_options,
    out: *mut pls_feed_receipt,
    error: *mut *mut pls_error,
    prepare: impl Fn(Option<&str>, &[u8], &[&str]) -> Result<crate::view::MessageView, Error>,
) -> i32 {
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    let result = (|| {
        if count == 0 {
            return Ok(());
        }
        if messages.is_null() || count > isize::MAX as usize / size_of::<ViewStreamText>() {
            return Err(Error::new(ErrorKind::Usage).with_message("invalid batch input array"));
        }
        let (durability, tags) = feed_arguments(options)?;
        let tags = tags.unwrap_or_default();
        let views = unsafe { std::slice::from_raw_parts(messages, count) }
            .iter()
            .map(|span| {
                let bytes = unsafe { feed_input_bytes(span.data, span.len, "batch input") }?;
                prepare(pool.pool.source(), bytes, &tags)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let receipts = match &mut pool.pool {
            PoolHandle::Local(pool) => pool.feed_received_batch(&views, durability, None)?,
            PoolHandle::Remote(pool) => pool.feed_many_views(&views, durability)?,
        };
        if !out.is_null() {
            for (index, receipt) in receipts.into_iter().enumerate() {
                unsafe {
                    out.add(index).write(pls_feed_receipt {
                        seq: receipt.seq,
                        time: receipt.time,
                    })
                };
            }
        }
        Ok(())
    })();
    result.map_or_else(|error_value| fail(error, error_value), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_reader_try_next_view(
    stream: *mut pls_reader,
    out: *mut *const pls_message_view,
    error: *mut *mut pls_error,
) -> i32 {
    let mut count = 0;
    pls_internal_reader_try_next_views(stream, 1, out, &mut count, error)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_reader_try_next_views(
    stream: *mut pls_reader,
    max_count: usize,
    out: *mut *const pls_message_view,
    count: *mut usize,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() || count.is_null() || max_count == 0 {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("missing output or zero batch size"),
        );
    }
    unsafe { *count = 0 };
    let stream = match borrow_stream(stream, error) {
        Ok(stream) => stream,
        Err(code) => return code,
    };
    let Ok(mut reader) = stream.state.try_lock() else {
        return 0;
    };
    let StreamState::Local { pool, state } = &mut *reader else {
        return 0;
    };
    match state.try_next_view(pool) {
        Ok(TailOutcome::Item(view)) => {
            publish(view, out).expect("checked owner output");
            let mut written = 1;
            while written < max_count && state.has_read_ahead() {
                // Return the valid prefix. The next read reports a saved error.
                let Ok(TailOutcome::Item(view)) = state.try_next_view(pool) else {
                    break;
                };
                publish(view, unsafe { out.add(written) }).expect("valid batch slot");
                written += 1;
            }
            unsafe { *count = written };
            1
        }
        Ok(TailOutcome::WaitExpired) => 0,
        Ok(TailOutcome::Finished) => 2,
        Ok(TailOutcome::Cancelled) => 3,
        Err(err) => fail(error, err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_reader_next_many(
    stream: *mut pls_reader,
    timeout_ms: u64,
    max: usize,
    out: *mut *const pls_message_view,
    count: *mut usize,
    error: *mut *mut pls_error,
) -> i32 {
    pls_view_stream_next(stream, timeout_ms, max, usize::MAX, out, count, error)
}

#[unsafe(export_name = "pls_internal_view_stream_next")]
pub extern "C" fn pls_view_stream_next(
    stream: *mut pls_reader,
    timeout_ms: u64,
    max_count: usize,
    max_bytes: usize,
    out: *mut *const pls_message_view,
    count: *mut usize,
    error: *mut *mut pls_error,
) -> i32 {
    if !count.is_null() {
        unsafe { *count = 0 };
    }
    if out.is_null() || count.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("output is null"),
        );
    }
    let stream = match borrow_stream(stream, error) {
        Ok(stream) => stream,
        Err(code) => return code,
    };
    let result = (|| {
        let mut state = stream.state.lock().map_err(|_| {
            Error::new(ErrorKind::Internal).with_message("stream state is unavailable")
        })?;
        let wait = stream_wait(timeout_ms);
        let select = crate::api::select_view;
        if max_count == 0 || max_bytes == 0 {
            return Err(Error::new(ErrorKind::Usage).with_message("batch bounds must be positive"));
        }
        let batch = match &mut *state {
            StreamState::Local { pool, state } if max_count == 1 => {
                // Return one owner directly; the local reader may keep a copied prefix.
                let outcome = if max_bytes == usize::MAX {
                    state.next_wait(pool, wait, select)?
                } else {
                    state.next_wait_bounded(pool, wait, max_bytes, select)?
                };
                match outcome {
                    TailOutcome::Item(message) => {
                        publish(message, out)?;
                        unsafe {
                            *count = 1;
                        }
                        TailOutcome::Item(Vec::new())
                    }
                    TailOutcome::WaitExpired => TailOutcome::WaitExpired,
                    TailOutcome::Finished => TailOutcome::Finished,
                    TailOutcome::Cancelled => TailOutcome::Cancelled,
                }
            }
            StreamState::Local { pool, state } => {
                state.next_batch_wait(pool, wait, max_count, max_bytes, select)?
            }
            StreamState::Remote(reader) if max_count == 1 => {
                match reader.next(wait, max_bytes, select)? {
                    TailOutcome::Item(message) => {
                        publish(message, out)?;
                        unsafe {
                            *count = 1;
                        }
                        TailOutcome::Item(Vec::new())
                    }
                    TailOutcome::WaitExpired => TailOutcome::WaitExpired,
                    TailOutcome::Finished => TailOutcome::Finished,
                    TailOutcome::Cancelled => TailOutcome::Cancelled,
                }
            }
            StreamState::Remote(reader) => reader.next_many(wait, max_count, max_bytes)?,
        };
        Ok(batch)
    })();
    match result {
        Ok(TailOutcome::Item(messages)) => {
            for (index, message) in messages.into_iter().enumerate() {
                if let Err(err) = publish(message, unsafe { out.add(index) }) {
                    return fail(error, err);
                }
                unsafe {
                    *count = index + 1;
                }
            }
            1
        }
        Ok(TailOutcome::WaitExpired) => 0,
        Ok(TailOutcome::Finished) => 2,
        Ok(TailOutcome::Cancelled) => 3,
        Err(err) => fail(error, err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_batch_returns_the_valid_prefix_before_a_saved_error() {
        use crate::abi_views::{pls_message_release, pls_message_seq};
        use crate::core::pool::AppendOptions;

        let dir = tempfile::tempdir().unwrap();
        let mut core =
            Pool::create(dir.path().join("ready.plasmite"), PoolOptions::new(32768)).unwrap();
        core.append_stored(
            br#"{"meta":{"tags":[]},"data":{"value":1}}"#,
            AppendOptions::new(0, Durability::Fast),
        )
        .unwrap();
        core.append_stored(
            br#"{"meta":{"tags":[]},"data":[]}"#,
            AppendOptions::new(0, Durability::Fast),
        )
        .unwrap();
        let mut pool = pls_pool { pool: core.into() };
        let mut reader = ptr::null_mut();
        assert_eq!(
            pls_pool_fetch(&mut pool, ptr::null(), &mut reader, ptr::null_mut()),
            0
        );

        let mut batch = [ptr::null(); 4];
        let mut count = 0;
        let read = |batch: &mut [_], count: &mut _, error| {
            pls_internal_reader_try_next_views(
                reader,
                batch.len(),
                batch.as_mut_ptr(),
                count,
                error,
            )
        };
        assert_eq!(read(&mut batch, &mut count, ptr::null_mut()), 1);
        assert_eq!(count, 1);
        assert_eq!(unsafe { pls_message_seq(batch[0]) }, 1);
        unsafe { pls_message_release(batch[0]) };

        let mut error = ptr::null_mut();
        assert!(read(&mut batch, &mut count, &mut error) < 0);
        assert_eq!(count, 0);
        assert!(!error.is_null());
        crate::abi::pls_error_free(error);
        pls_reader_free(reader);
    }

    #[test]
    fn c_batch_rejects_invalid_input_and_returns_owned_messages() {
        let dir = tempfile::tempdir().unwrap();
        let core =
            Pool::create(dir.path().join("batch.plasmite"), PoolOptions::new(32768)).unwrap();
        let mut pool = pls_pool { pool: core.into() };
        let json = br#"{"sample":17}"#;
        let invalid = b"false";
        let mut messages = [
            ViewStreamText {
                data: json.as_ptr(),
                len: json.len(),
            },
            ViewStreamText {
                data: invalid.as_ptr(),
                len: invalid.len(),
            },
        ];
        let mut receipts = [pls_feed_receipt::default(), pls_feed_receipt::default()];
        let mut error = ptr::null_mut();
        assert_ne!(
            pls_pool_feed_many_json(
                &mut pool,
                messages.as_ptr(),
                messages.len(),
                ptr::null(),
                receipts.as_mut_ptr(),
                &mut error
            ),
            0
        );
        assert!(!error.is_null());
        crate::abi::pls_error_free(error);
        assert_eq!(receipts[0].seq, 0);

        messages[1] = ViewStreamText {
            data: json.as_ptr(),
            len: json.len(),
        };
        assert_eq!(
            pls_pool_feed_many_json(
                &mut pool,
                messages.as_ptr(),
                messages.len(),
                ptr::null(),
                receipts.as_mut_ptr(),
                ptr::null_mut()
            ),
            0
        );
        assert_eq!([receipts[0].seq, receipts[1].seq], [1, 2]);

        let mut reader = ptr::null_mut();
        assert_eq!(
            pls_pool_fetch(&mut pool, ptr::null(), &mut reader, ptr::null_mut()),
            0
        );
        let mut batch = [ptr::null(); 3];
        let mut count = 0;
        assert_eq!(
            pls_reader_next_many(
                reader,
                0,
                batch.len(),
                batch.as_mut_ptr(),
                &mut count,
                ptr::null_mut()
            ),
            1
        );
        pls_reader_free(reader);
        assert_eq!(count, 2);
        for (index, owner) in batch.into_iter().take(count).enumerate() {
            assert_eq!(
                unsafe { crate::abi_views::pls_message_seq(owner) },
                receipts[index].seq
            );
            unsafe { crate::abi_views::pls_message_release(owner) };
        }
    }
}
