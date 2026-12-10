//! Start remote operations and report results without blocking a binding thread.
use super::*;
use crate::abi_views::{pls_message_view, publish};
use crate::api::{AsyncHttpRead, AsyncUdpRead, FeedInput, stream_runtime};
use crate::view::MessageView;
use std::ffi::c_void;
use std::future::Future;
use tokio::sync::{Mutex as AsyncMutex, oneshot};

type Report = extern "C" fn(u64, i32, *const c_void, *mut pls_error);

pub struct Job {
    _stop: oneshot::Sender<()>,
}

pub struct NetworkRead(Arc<AsyncMutex<Reader>>);

impl NetworkRead {
    fn new(reader: Reader) -> Self {
        Self(Arc::new(AsyncMutex::new(reader)))
    }
}

enum Reader {
    Http(AsyncHttpRead),
    Udp(AsyncUdpRead),
}

enum Item {
    Reader(NetworkRead),
    Message(MessageView),
    Batch(NetworkBatch),
    Receipt(crate::api::FeedReceipt),
    UdpEvent(crate::api::UdpViewEvent),
    WaitExpired,
    Cancelled,
}

#[repr(C)]
struct UdpEventResult {
    event: pls_udp_event,
    owner: *const pls_message_view,
}

pub struct NetworkBatch(Vec<Option<MessageView>>);

fn start(
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
    run: impl Future<Output = Result<Option<Item>, Error>> + Send + 'static,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_job is null"),
        );
    }
    let runtime = match stream_runtime() {
        Ok(runtime) => runtime,
        Err(err) => return fail(error, err),
    };
    let (stop, stopped) = oneshot::channel();
    runtime.spawn(async move {
        let result = tokio::select! {
            biased;
            _ = stopped => None,
            result = run => Some(result),
        };
        let Some(result) = result else {
            report(token, 3, ptr::null(), ptr::null_mut());
            return;
        };
        match result {
            Ok(Some(Item::Reader(reader))) => {
                let reader = Box::new(reader);
                report(token, 4, Box::into_raw(reader).cast(), ptr::null_mut());
            }
            Ok(Some(Item::Message(message))) => {
                let mut owner = ptr::null::<pls_message_view>();
                match publish(message, &mut owner) {
                    Ok(()) => report(token, 1, owner.cast(), ptr::null_mut()),
                    Err(err) => report_error(token, report, err),
                }
            }
            Ok(Some(Item::Batch(batch))) => {
                report(
                    token,
                    5,
                    Box::into_raw(Box::new(batch)).cast(),
                    ptr::null_mut(),
                );
            }
            Ok(Some(Item::Receipt(receipt))) => {
                let value = pls_feed_receipt {
                    seq: receipt.seq,
                    time: receipt.time,
                };
                // The binding copies this pair during the callback.
                report(token, 6, (&raw const value).cast(), ptr::null_mut());
            }
            Ok(Some(Item::UdpEvent(event))) => {
                let mut result = UdpEventResult {
                    event: pls_udp_event::default(),
                    owner: ptr::null(),
                };
                match write_udp_event(&mut result.event, &mut result.owner, event) {
                    Ok(()) => report(token, 7, (&raw const result).cast(), ptr::null_mut()),
                    Err(err) => report_error(token, report, err),
                }
            }
            Ok(Some(Item::WaitExpired)) => report(token, 0, ptr::null(), ptr::null_mut()),
            Ok(Some(Item::Cancelled)) => report(token, 3, ptr::null(), ptr::null_mut()),
            Ok(None) => report(token, 2, ptr::null(), ptr::null_mut()),
            Err(err) => report_error(token, report, err),
        }
    });
    unsafe { *out = Box::into_raw(Box::new(Job { _stop: stop })) };
    0
}

/// The callback copies the UDP result before returning and owns its message.
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_udp_event(
    follow: *const pls_udp_follow,
    timeout_ms: u64,
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
) -> i32 {
    let Some(follow) = (unsafe { follow.as_ref() }) else {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("UDP follow is closed"),
        );
    };
    let follow = follow.0.clone();
    start(token, report, out, error, async move {
        Ok(match follow.next_event(timeout_ms).await? {
            TailOutcome::Item(event) => Some(Item::UdpEvent(event)),
            TailOutcome::Finished => None,
            TailOutcome::WaitExpired => Some(Item::WaitExpired),
            TailOutcome::Cancelled => Some(Item::Cancelled),
        })
    })
}

fn report_error(token: u64, report: Report, err: Error) {
    let mut error = ptr::null_mut();
    fail(&mut error, err);
    report(token, -1, ptr::null(), error);
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_job_free(job: *mut Job) {
    if !job.is_null() {
        unsafe { drop(Box::from_raw(job)) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_network_close(reader: *mut NetworkRead) {
    if !reader.is_null() {
        unsafe { drop(Box::from_raw(reader)) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_network_read(
    http: *const pls_pool,
    udp: *const pls_udp_pool,
    options: *const pls_read_options,
    live: bool,
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
) -> i32 {
    let read = match parse_read(options) {
        Ok(read) => read,
        Err(err) => return fail(error, err),
    };
    if let Some(udp) = unsafe { udp.as_ref() } {
        let pool = udp.pool.clone();
        return start(token, report, out, error, async move {
            AsyncUdpRead::open(&pool, read, live)
                .await
                .map(|reader| Some(Item::Reader(NetworkRead::new(Reader::Udp(reader)))))
        });
    }
    let Some(PoolHandle::Remote(pool)) = unsafe { http.as_ref() }.map(|pool| &pool.pool) else {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("expected a remote pool"),
        );
    };
    let pool = pool.clone();
    start(token, report, out, error, async move {
        AsyncHttpRead::open(&pool, read, live)
            .await
            .map(|reader| Some(Item::Reader(NetworkRead::new(Reader::Http(reader)))))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_network_next(
    reader: *const NetworkRead,
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
) -> i32 {
    let Some(reader) = (unsafe { reader.as_ref() }) else {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("reader is closed"),
        );
    };
    let reader = reader.0.clone();
    start(token, report, out, error, async move {
        let result = match &mut *reader.lock().await {
            Reader::Http(reader) => reader.next().await,
            Reader::Udp(reader) => reader.next().await,
        };
        result.map(|message| message.map(Item::Message))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_network_next_many(
    reader: *const NetworkRead,
    max: usize,
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
) -> i32 {
    let Some(reader) = (unsafe { reader.as_ref() }) else {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("reader is closed"),
        );
    };
    if max == 0 {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("batch size must be positive"),
        );
    }
    let reader = reader.0.clone();
    start(token, report, out, error, async move {
        let Reader::Http(reader) = &mut *reader.lock().await else {
            return Err(Error::new(ErrorKind::Usage).with_message("UDP does not support batches"));
        };
        let messages = reader.next_many(max).await?;
        if messages.is_empty() {
            Ok(None)
        } else {
            Ok(Some(Item::Batch(NetworkBatch(
                messages.into_iter().map(Some).collect(),
            ))))
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_batch_take(
    batch: *mut NetworkBatch,
    index: usize,
) -> *const pls_message_view {
    let mut owner = ptr::null();
    if let Some(message) = unsafe { batch.as_mut() }
        .and_then(|batch| batch.0.get_mut(index))
        .and_then(Option::take)
    {
        publish(message, &mut owner).expect("valid output pointer");
    }
    owner
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_batch_free(batch: *mut NetworkBatch) {
    if !batch.is_null() {
        unsafe { drop(Box::from_raw(batch)) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_async_http_feed(
    pool: *const pls_pool,
    kind: u32,
    input: *const u8,
    len: usize,
    owner: *const pls_message_view,
    options: *const pls_feed_options,
    token: u64,
    report: Report,
    out: *mut *mut Job,
    error: *mut *mut pls_error,
) -> i32 {
    let Some(PoolHandle::Remote(pool)) = unsafe { pool.as_ref() }.map(|pool| &pool.pool) else {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("expected a remote pool"),
        );
    };
    let pool = pool.clone();
    let prepared = (|| {
        let feed = parse_feed(options)?;
        match kind {
            1 if owner.is_null() => {
                let bytes = unsafe { feed_input_bytes(input, len, "message") }?;
                feed.prepare(FeedInput::Json(bytes), pool.source.as_deref())
            }
            2 | 3 if input.is_null() && len == 0 => {
                let view = unsafe { crate::abi_views::owner_view(owner) }.ok_or_else(|| {
                    Error::new(ErrorKind::Usage).with_message("missing message view")
                })?;
                Ok((view.clone(), feed.encoded_durability()?))
            }
            _ => Err(Error::new(ErrorKind::Usage).with_message("invalid feed input kind")),
        }
    })();
    let (view, durability) = match prepared {
        Ok(prepared) => prepared,
        Err(err) => return fail(error, err),
    };
    start(token, report, out, error, async move {
        pool.feed_view_async(view, durability, kind == 3)
            .await
            .map(|receipt| Some(Item::Receipt(receipt)))
    })
}
