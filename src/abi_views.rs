//! C ownership and borrowed access for immutable JSON snapshots.
#![allow(clippy::result_large_err)]
use crate::abi::{borrow_pool, fail, pls_buf, pls_error, pls_pool, write_json_buf};
use crate::api::TailOutcome;
use crate::core::error::{Error, ErrorKind};
use crate::view::{MessageView, ValueRef};
use std::sync::Arc;

#[allow(non_camel_case_types)]
pub struct pls_message_view {
    view: MessageView,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct pls_value_ref {
    owner: *const pls_message_view,
    offset: usize,
}
#[repr(C)]
#[derive(Default)]
pub struct pls_view_value {
    kind: u32,
    integer: i64,
    real: f64,
    bytes: *const u8,
    len: usize,
}
#[repr(C)]
pub struct pls_view_entry {
    key: *const u8,
    key_len: usize,
    value: pls_value_ref,
}
fn usage() -> Error {
    Error::new(ErrorKind::Usage).with_message("invalid view argument")
}
fn finish(r: Result<(), Error>, err: *mut *mut pls_error) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => fail(err, e),
    }
}
pub(crate) unsafe fn owner_view<'a>(owner: *const pls_message_view) -> Option<&'a MessageView> {
    unsafe { owner.as_ref() }.map(|owner| &owner.view)
}

pub(crate) unsafe fn value<'a>(v: pls_value_ref) -> Result<ValueRef<'a>, Error> {
    let owner = unsafe { v.owner.as_ref() }.ok_or_else(usage)?;
    // The C contract requires refs obtained from this live owner, unchanged.
    Ok(unsafe { owner.view.value_at(v.offset) })
}
fn reference(owner: *const pls_message_view, v: ValueRef<'_>) -> pls_value_ref {
    pls_value_ref {
        owner,
        offset: v.offset(),
    }
}
pub(crate) fn publish(view: MessageView, out: *mut *const pls_message_view) -> Result<(), Error> {
    if out.is_null() {
        return Err(usage());
    }
    unsafe {
        *out = Arc::into_raw(Arc::new(pls_message_view { view }));
    }
    Ok(())
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_view_from_snapshot(
    bytes: *const u8,
    len: usize,
    seq: u64,
    time: u64,
    out: *mut *const pls_message_view,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let bytes = unsafe { crate::abi::feed_input_bytes(bytes, len, "snapshot") }?;
            publish(MessageView::from_snapshot(bytes.to_vec(), seq, time)?, out)
        })(),
        err,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_internal_view_snapshot(
    owner: *const pls_message_view,
    len: *mut usize,
) -> *const u8 {
    let (Some(view), Some(len)) = (unsafe { owner_view(owner) }, unsafe { len.as_mut() }) else {
        return std::ptr::null();
    };
    let bytes = view.snapshot_bytes();
    *len = bytes.len();
    bytes.as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_retain(owner: *const pls_message_view) {
    if !owner.is_null() {
        unsafe {
            Arc::increment_strong_count(owner);
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_release(owner: *const pls_message_view) {
    if !owner.is_null() {
        unsafe {
            Arc::decrement_strong_count(owner);
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_data(owner: *const pls_message_view) -> pls_value_ref {
    match unsafe { owner.as_ref() } {
        Some(o) => reference(owner, o.view.data()),
        None => pls_value_ref::default(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_seq(owner: *const pls_message_view) -> u64 {
    unsafe { (*owner).view.seq }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_time(owner: *const pls_message_view) -> u64 {
    unsafe { (*owner).view.time }
}
/// Backing payload capacity; no owner/index metadata or double-counted shares.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_view_retained_bytes(owner: *const pls_message_view) -> usize {
    unsafe { owner.as_ref() }.map_or(0, |owner| owner.view.retained_bytes())
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_get(
    v: pls_value_ref,
    key: *const u8,
    len: usize,
    out: *mut pls_value_ref,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null() || key.is_null() {
                return Err(usage());
            }
            let key = std::str::from_utf8(unsafe { std::slice::from_raw_parts(key, len) })
                .map_err(|_| usage())?;
            let node = unsafe { value(v) }?.get(key)?;
            unsafe {
                *out = node.map(|n| reference(v.owner, n)).unwrap_or_default();
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_index(
    v: pls_value_ref,
    index: u32,
    out: *mut pls_value_ref,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null() {
                return Err(usage());
            }
            let node = unsafe { value(v) }?.index(index)?;
            unsafe {
                *out = node.map(|n| reference(v.owner, n)).unwrap_or_default();
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_read(
    v: pls_value_ref,
    out: *mut pls_view_value,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null() {
                return Err(usage());
            }
            if v.owner.is_null() {
                unsafe {
                    *out = pls_view_value::default();
                }
                return Ok(());
            }
            let node = unsafe { value(v) }?;
            let span = node.span();
            let len = match span {
                Some(s) => s.len(),
                None => {
                    if matches!(node.kind(), 6 | 7) {
                        node.len()?
                    } else {
                        0
                    }
                }
            };
            unsafe {
                *out = pls_view_value {
                    kind: match node.kind() {
                        4 => 6,
                        5 => 5,
                        kind => u32::from(kind) + 1,
                    },
                    integer: node.integer().unwrap_or_default(),
                    real: node.real().unwrap_or_default(),
                    bytes: span.map_or(std::ptr::null(), |s| s.as_ptr()),
                    len,
                };
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_entries(
    v: pls_value_ref,
    slots: *mut pls_view_entry,
    capacity: usize,
    out_count: *mut usize,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out_count.is_null() {
                return Err(usage());
            }
            let node = unsafe { value(v) }?;
            let count = node.len()?;
            unsafe {
                *out_count = count;
            }
            if capacity < count {
                return Err(Error::new(ErrorKind::Usage).with_message("entry buffer too small"));
            }
            if count > 0 && slots.is_null() {
                return Err(usage());
            }
            for (i, (key, child)) in node.entries()?.into_iter().enumerate() {
                unsafe {
                    *slots.add(i) = pls_view_entry {
                        key: key.map_or(std::ptr::null(), |s| s.as_ptr()),
                        key_len: key.map_or(0, str::len),
                        value: reference(v.owner, child),
                    };
                }
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_to_json(
    v: pls_value_ref,
    out: *mut pls_buf,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| write_json_buf(out, unsafe { value(v) }?.to_json()?))(),
        err,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_view_root(owner: *const pls_message_view) -> pls_value_ref {
    match unsafe { owner.as_ref() } {
        Some(o) => reference(owner, o.view.root()),
        None => pls_value_ref::default(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_view_json_native_safe(owner: *const pls_message_view) -> bool {
    unsafe { owner_view(owner) }.is_some_and(MessageView::json_native_safe)
}

/// Charge native runtimes for the text body and the parser's retained buffers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_internal_view_external_bytes(owner: *const pls_message_view) -> usize {
    unsafe { owner_view(owner) }.map_or(0, |view| {
        let encoded = view.retained_bytes();
        if let Some(body) = view.text_body() {
            // yyjson retains a string buffer and reserves 16-byte value
            // slots at roughly one slot per six bytes of minified input.
            encoded.saturating_add(body.len().saturating_mul(4))
        } else {
            encoded
        }
    })
}

/// Borrow the complete application JSON only where a native parser preserves it.
/// The address remains valid while the caller retains the message owner.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_internal_message_native_json(
    owner: *const pls_message_view,
    v8_safe: bool,
    len: *mut usize,
) -> *const u8 {
    if len.is_null() {
        return std::ptr::null();
    }
    unsafe { *len = 0 };
    let Some(view) = (unsafe { owner_view(owner) }) else {
        return std::ptr::null();
    };
    // V8 also wins on short objects: parsing once avoids a native property
    // definition per field. Keep large strings on the checked-tree path.
    let data = view.native_json_data(v8_safe).or_else(|| {
        if v8_safe && view.json_native_safe() {
            view.stored_json_data().filter(|data| data.len() <= 256)
        } else {
            None
        }
    });
    let Some(data) = data else {
        return std::ptr::null();
    };
    unsafe { *len = data.len() };
    data.as_ptr()
}

/// Borrow the checked metadata JSON while the caller retains the snapshot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_internal_message_metadata_json(
    owner: *const pls_message_view,
    len: *mut usize,
) -> *const u8 {
    let Some(len) = (unsafe { len.as_mut() }) else {
        return std::ptr::null();
    };
    let metadata = (unsafe { owner_view(owner) }).and_then(MessageView::stored_json_metadata);
    *len = metadata.map_or(0, <[u8]>::len);
    metadata.map_or(std::ptr::null(), <[u8]>::as_ptr)
}

#[repr(C)]
#[derive(Default)]
pub struct pls_go_snapshot {
    body: *const u8,
    len: usize,
    data: usize,
    meta: usize,
    meta_start: usize,
    meta_len: usize,
    data_start: usize,
    data_len: usize,
    seq: u64,
    timestamp: u64,
}

/// Borrow the checked snapshot and its metadata while Go copies the body.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_go_text_snapshot(owner: *const pls_message_view) -> pls_go_snapshot {
    let Some(view) = (unsafe { owner_view(owner) }) else {
        return pls_go_snapshot::default();
    };
    let Some(body) = view.text_body() else {
        return pls_go_snapshot::default();
    };
    let (meta_start, meta_len) = view.stored_json_metadata().map_or((0, 0), |meta| {
        (meta.as_ptr() as usize - body.as_ptr() as usize, meta.len())
    });
    let (data_start, data_len) = view.stored_json_data().map_or((0, 0), |data| {
        (data.as_ptr() as usize - body.as_ptr() as usize, data.len())
    });
    pls_go_snapshot {
        body: body.as_ptr(),
        len: body.len(),
        data: view.data().offset(),
        meta: view
            .root()
            .get("meta")
            .ok()
            .flatten()
            .map_or(0, |meta| meta.offset()),
        meta_start,
        meta_len,
        data_start,
        data_len,
        seq: view.seq,
        timestamp: view.time,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_go_data_json(
    bytes: *const u8,
    len: usize,
    out: *mut pls_buf,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if bytes.is_null() || len > isize::MAX as usize {
                return Err(usage());
            }
            let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
            let corrupt = || Error::new(ErrorKind::Corrupt).with_message("invalid snapshot data");
            let parsed = crate::core::json::ParsedJson::parse_view(bytes).map_err(|_| corrupt())?;
            let value = parsed.value();
            value.check_text_data()?;
            let mut output = Vec::with_capacity(len);
            value.write_json(&mut output).map_err(|_| corrupt())?;
            write_json_buf(out, output)
        })(),
        err,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_go_text_view(
    body: *const u8,
    len: usize,
    seq: u64,
    time: u64,
    out: *mut *const pls_message_view,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if body.is_null() {
                return Err(usage());
            }
            let body = unsafe { std::slice::from_raw_parts(body, len) };
            publish(
                MessageView::from_text_body(
                    body.to_vec(),
                    seq,
                    time,
                    crate::core::cursor::CANONICAL_TEXT,
                )?,
                out,
            )
        })(),
        err,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_internal_views_share_storage(
    source: *const pls_message_view,
    destination: *const pls_message_view,
) -> bool {
    match unsafe { (owner_view(source), owner_view(destination)) } {
        (Some(source), Some(destination)) => source.shares_storage(destination),
        _ => false,
    }
}

/// Paths parsed once for repeated coarse selection from immutable snapshots.
pub struct PlsmSelector {
    pub(crate) paths: Vec<Vec<String>>,
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_selector_new(
    paths: *const *const std::os::raw::c_char,
    count: usize,
    out: *mut *mut PlsmSelector,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null() {
                return Err(usage());
            }
            let paths = unsafe { crate::abi_fields::paths(paths, count) }?;
            let paths = paths
                .into_iter()
                .map(crate::abi_fields::pointer_tokens)
                .collect::<Result<Vec<_>, _>>()?;
            unsafe {
                *out = Box::into_raw(Box::new(PlsmSelector { paths }));
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_selector_free(selector: *mut PlsmSelector) {
    if !selector.is_null() {
        drop(unsafe { Box::from_raw(selector) });
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_view_select(
    owner: *const pls_message_view,
    selector: *const PlsmSelector,
    slots: *mut pls_value_ref,
    capacity: usize,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let owner_ref = unsafe { owner.as_ref() }.ok_or_else(usage)?;
            let selector = unsafe { selector.as_ref() }.ok_or_else(usage)?;
            if capacity < selector.paths.len() || (!selector.paths.is_empty() && slots.is_null()) {
                return Err(usage());
            }
            for (i, path) in selector.paths.iter().enumerate() {
                let mut node = Some(owner_ref.view.data());
                for key in path {
                    node = match node {
                        None => None,
                        Some(v) => match v.kind() {
                            6 => v.get(key)?,
                            7 => {
                                if key.is_empty()
                                    || (key.len() > 1 && key.starts_with('0'))
                                    || !key.bytes().all(|b| b.is_ascii_digit())
                                {
                                    return Err(usage());
                                }
                                match key.parse::<u32>() {
                                    Ok(index) => v.index(index)?,
                                    Err(_) => None,
                                }
                            }
                            _ => None,
                        },
                    };
                }
                unsafe {
                    *slots.add(i) = node.map(|v| reference(owner, v)).unwrap_or_default();
                }
            }
            Ok(())
        })(),
        err,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_reader_next(
    stream: *mut crate::abi::pls_reader,
    timeout_ms: u64,
    out: *mut *const pls_message_view,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(error, usage());
    }
    let stream = match crate::abi::borrow_stream(stream, error) {
        Ok(stream) => stream,
        Err(code) => return code,
    };
    match crate::abi::read_stream(
        stream,
        crate::abi::stream_wait(timeout_ms),
        crate::api::select_view,
    ) {
        Ok(TailOutcome::Item(message)) => match publish(message, out) {
            Ok(()) => 1,
            Err(err) => fail(error, err),
        },
        Ok(TailOutcome::WaitExpired) => 0,
        Ok(TailOutcome::Finished) => 2,
        Ok(TailOutcome::Cancelled) => 3,
        Err(err) => fail(error, err),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_tags(owner: *const pls_message_view) -> pls_value_ref {
    let Some(message) = (unsafe { owner.as_ref() }) else {
        return pls_value_ref::default();
    };
    message
        .view
        .root()
        .get("meta")
        .ok()
        .flatten()
        .and_then(|meta| meta.get("tags").ok().flatten())
        .map_or_else(pls_value_ref::default, |tags| reference(owner, tags))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_sender(
    owner: *const pls_message_view,
    len: *mut usize,
) -> *const u8 {
    if len.is_null() {
        return std::ptr::null();
    }
    let sender = unsafe { owner.as_ref() }.and_then(|owner| owner.view.sender());
    unsafe {
        *len = sender.map_or(0, str::len);
    }
    sender.map_or(std::ptr::null(), str::as_ptr)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_source(
    owner: *const pls_message_view,
    len: *mut usize,
) -> *const u8 {
    if len.is_null() {
        return std::ptr::null();
    }
    let source = unsafe { owner.as_ref() }.and_then(|owner| owner.view.source());
    unsafe {
        *len = source.map_or(0, str::len);
    }
    source.map_or(std::ptr::null(), str::as_ptr)
}

/// Parse once, commit the checked encoding, and retain it as an owned view.
#[unsafe(export_name = "pls_internal_pool_feed_json_view")]
pub extern "C" fn pls_pool_feed_json_view(
    pool: *mut pls_pool,
    bytes: *const u8,
    len: usize,
    options: *const crate::abi::pls_feed_options,
    out: *mut *const pls_message_view,
    err: *mut *mut pls_error,
) -> i32 {
    if bytes.is_null() || out.is_null() {
        return fail(err, usage());
    }
    let pool = match borrow_pool(pool, err) {
        Ok(p) => p,
        Err(e) => return e,
    };
    finish(
        (|| {
            let (durability, tags) = crate::abi::feed_arguments(options)?;
            let data = unsafe { std::slice::from_raw_parts(bytes, len) };
            publish(
                pool.pool
                    .feed_prepared_json(data, &tags.unwrap_or_default(), durability)?,
                out,
            )
        })(),
        err,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_value_to_json_stored(
    v: pls_value_ref,
    out: *mut pls_buf,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| write_json_buf(out, unsafe { value(v) }?.to_json_stored()?))(),
        err,
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_message_to_json(
    owner: *const pls_message_view,
    out: *mut pls_buf,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let owner = unsafe { owner.as_ref() }.ok_or_else(usage)?;
            write_json_buf(out, owner.view.to_json()?)
        })(),
        err,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_native_safety_uses_the_view_result() {
        for (number, expected) in [(7_i64, true), (i64::MAX, false)] {
            let owner = pls_message_view {
                view: MessageView::encode(&serde_json::json!({"number": number}), &[]).unwrap(),
            };
            assert_eq!(unsafe { pls_view_json_native_safe(&owner) }, expected);
        }
    }
    #[test]
    fn retained_owner_and_prepared_selector_keep_borrowed_results() {
        assert!(!unsafe { pls_view_json_native_safe(std::ptr::null()) });
        let mut bytes = br#"{"meta":{"tags":[]},"data":{"nested":{"x":7},"s":"hello"}}"#.to_vec();
        let mut owner = std::ptr::null();
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_internal_view_from_snapshot(
                bytes.as_ptr(),
                bytes.len(),
                17,
                99,
                &mut owner,
                &mut err
            ),
            0
        );
        bytes.fill(0);
        unsafe {
            pls_message_retain(owner);
            pls_message_release(owner);
        }
        let paths = [c"/nested/x".as_ptr(), c"/s".as_ptr(), c"/missing".as_ptr()];
        let mut selector = std::ptr::null_mut();
        assert_eq!(
            pls_selector_new(paths.as_ptr(), 3, &mut selector, &mut err),
            0
        );
        let mut slots = [pls_value_ref::default(); 3];
        for _ in 0..3 {
            assert_eq!(
                pls_view_select(owner, selector, slots.as_mut_ptr(), 3, &mut err),
                0
            );
            let mut out = pls_view_value::default();
            assert_eq!(pls_value_read(slots[0], &mut out, &mut err), 0);
            assert_eq!((out.kind, out.integer), (3, 7));
            assert_eq!(pls_value_read(slots[1], &mut out, &mut err), 0);
            assert_eq!(out.kind, 5);
            assert_eq!(
                unsafe { std::slice::from_raw_parts(out.bytes, out.len) },
                b"hello"
            );
            assert_eq!(pls_value_read(slots[2], &mut out, &mut err), 0);
            assert_eq!(out.kind, 0);
        }
        assert_eq!(unsafe { pls_message_seq(owner) }, 17);
        unsafe {
            pls_selector_free(selector);
            pls_message_release(owner);
        }
    }
}

/// Forward a checked owner and optionally publish the resulting view.
#[unsafe(export_name = "pls_internal_pool_feed_view")]
pub extern "C" fn pls_pool_feed_view(
    pool: *mut pls_pool,
    source: *const pls_message_view,
    options: *const crate::abi::pls_feed_options,
    out: *mut *const pls_message_view,
    receipt: *mut crate::abi::pls_feed_receipt,
    err: *mut *mut pls_error,
) -> i32 {
    if source.is_null() || out.is_null() == receipt.is_null() {
        return fail(err, usage());
    }
    let pool = match borrow_pool(pool, err) {
        Ok(p) => p,
        Err(e) => return e,
    };
    finish(
        (|| {
            let feed = crate::abi::parse_feed(options)?;
            let view = pool.pool.feed_view(&unsafe { &*source }.view, feed)?;
            if !out.is_null() {
                return publish(view, out);
            }
            unsafe {
                receipt.write(crate::abi::pls_feed_receipt {
                    seq: view.seq,
                    time: view.time,
                });
            }
            Ok(())
        })(),
        err,
    )
}

#[cfg(test)]
mod forwarding_tests {
    use super::*;
    #[test]
    fn detached_go_forward_input_checks_numbers_and_native_bytes_before_owning() {
        for body in [
            br#"{"meta":{"tags":[]},"data":{"n":9223372036854775808}}"#.as_slice(),
            br#"{"meta":{"tags":[],"types":{"/data/blob":"bytes/base64"}},"data":{"blob":"AB=="}}"#,
        ] {
            let mut owner = std::ptr::null();
            let mut err = std::ptr::null_mut();
            assert_ne!(
                pls_go_text_view(body.as_ptr(), body.len(), 7, 9, &mut owner, &mut err),
                0
            );
            assert!(owner.is_null());
            assert!(!err.is_null());
            crate::abi::pls_error_free(err);
        }
    }

    #[test]
    fn forwarding_shares_payload_with_fresh_identity_after_pool_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::ffi::CString::new(dir.path().to_str().unwrap()).unwrap();
        let mut client = std::ptr::null_mut();
        let mut pool = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        assert_eq!(
            crate::abi::pls_client_new(path.as_ptr(), &mut client, &mut err),
            0
        );
        assert_eq!(
            crate::abi::pls_pool_create(client, c"test".as_ptr(), 1024 * 1024, &mut pool, &mut err),
            0
        );
        let mut source = std::ptr::null();
        let mut forwarded = std::ptr::null();
        let view = MessageView::from_text_json(br#"{"x":7}"#, &[], None).unwrap();
        publish(
            view.with_identity(99, 123, crate::core::cursor::CANONICAL_TEXT),
            &mut source,
        )
        .unwrap();
        assert_eq!(
            pls_pool_feed_view(
                pool,
                source,
                std::ptr::null(),
                &mut forwarded,
                std::ptr::null_mut(),
                &mut err
            ),
            0
        );
        assert!(unsafe { pls_internal_views_share_storage(source, forwarded) });
        assert_eq!(unsafe { pls_message_seq(forwarded) }, 1);
        assert_ne!(unsafe { pls_message_time(forwarded) }, 123);
        crate::abi::pls_pool_free(pool);
        crate::abi::pls_client_free(client);
        unsafe {
            pls_message_release(source);
        }
        let data = unsafe { pls_message_data(forwarded) };
        let mut selected = pls_value_ref::default();
        assert_eq!(
            pls_value_get(data, b"x".as_ptr(), 1, &mut selected, &mut err),
            0
        );
        let mut out = pls_view_value::default();
        assert_eq!(pls_value_read(selected, &mut out, &mut err), 0);
        assert_eq!(out.integer, 7);
        unsafe {
            pls_message_release(forwarded);
        }
    }
}

/// One bounded iterator state and one owner reference; no entry array is retained.
pub struct PlsmViewCursor {
    owner: Arc<pls_message_view>,
    cursor: crate::view::NodeCursor,
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_value_iter(
    v: pls_value_ref,
    out: *mut *mut PlsmViewCursor,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null() {
                return Err(usage());
            }
            let node = unsafe { value(v) }?;
            let cursor = crate::view::NodeCursor::new(unsafe { &(*v.owner).view }, node.offset())?;
            unsafe {
                Arc::increment_strong_count(v.owner);
                *out = Box::into_raw(Box::new(PlsmViewCursor {
                    owner: Arc::from_raw(v.owner),
                    cursor,
                }));
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_cursor_next(
    cursor: *mut PlsmViewCursor,
    slots: *mut pls_view_entry,
    capacity: usize,
    written: *mut usize,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let cursor = unsafe { cursor.as_mut() }.ok_or_else(usage)?;
            if written.is_null() || (capacity > 0 && slots.is_null()) {
                return Err(usage());
            }
            unsafe {
                *written = 0;
            }
            for i in 0..capacity {
                let Some((key, offset)) = cursor.cursor.next(&cursor.owner.view)? else {
                    break;
                };
                unsafe {
                    *slots.add(i) = pls_view_entry {
                        key: key.map_or(std::ptr::null(), |s| s.as_ptr()),
                        key_len: key.map_or(0, str::len),
                        value: pls_value_ref {
                            owner: Arc::as_ptr(&cursor.owner),
                            offset,
                        },
                    };
                    *written = i + 1;
                }
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_cursor_free(cursor: *mut PlsmViewCursor) {
    if !cursor.is_null() {
        drop(unsafe { Box::from_raw(cursor) });
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;
    #[test]
    fn cursor_reads_bounded_chunks_and_retains_its_owner() {
        let samples: Vec<_> = (0..1000).collect();
        let encoded =
            serde_json::to_vec(&serde_json::json!({"meta":{"tags":[]},"data":{"samples":samples}}))
                .unwrap();
        let mut owner = std::ptr::null();
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_internal_view_from_snapshot(
                encoded.as_ptr(),
                encoded.len(),
                1,
                2,
                &mut owner,
                &mut err
            ),
            0
        );
        let mut array = pls_value_ref::default();
        assert_eq!(
            pls_value_get(
                unsafe { pls_message_data(owner) },
                b"samples".as_ptr(),
                7,
                &mut array,
                &mut err
            ),
            0
        );
        let mut cursor = std::ptr::null_mut();
        assert_eq!(pls_value_iter(array, &mut cursor, &mut err), 0);
        unsafe {
            pls_message_release(owner);
        }
        let mut slots: [pls_view_entry; 7] = std::array::from_fn(|_| pls_view_entry {
            key: std::ptr::null(),
            key_len: 0,
            value: pls_value_ref::default(),
        });
        let mut sum = 0;
        let mut count = 0;
        loop {
            let mut written = 0;
            assert_eq!(
                pls_cursor_next(cursor, slots.as_mut_ptr(), 7, &mut written, &mut err),
                0
            );
            assert!(written <= 7);
            if written == 0 {
                break;
            }
            for slot in &slots[..written] {
                assert!(slot.key.is_null());
                let mut scalar = pls_view_value::default();
                assert_eq!(pls_value_read(slot.value, &mut scalar, &mut err), 0);
                sum += scalar.integer;
                count += 1;
            }
        }
        assert_eq!(count, 1000);
        assert_eq!(sum, 499500);
        unsafe {
            pls_cursor_free(cursor);
        }
    }
}
