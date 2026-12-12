//! Purpose: C ABI bridge for bindings (libplasmite).
//! Exports: C-callable client/pool/stream functions and buffer/error helpers.
//! Role: Version 2 C ABI for language bindings.
//!
//! ABI stability: additive-only within a major version — no field removals,
//! no struct reordering, no enum discriminant changes.  See `include/plasmite.h`
//! for the full stability contract, ownership rules, and linking notes.
//!
//! Invariants: JSON input and output with explicit ownership and free functions.
//! Invariants: Error kinds map 1:1 with core error kinds.
#![allow(clippy::result_large_err)]

use crate::abi_remote::{PoolHandle, ReadWake, RemoteFrames};
use crate::api::notify::{PoolSubscription, SharedPoolWaiters};
use crate::api::{
    Feed, LocalClient, PoolOptions, PoolRef, Read, RemotePool, Since, TailOutcome, TailState,
};
use crate::core::error::{Error, ErrorKind};
use crate::core::notify::CancelSignal;
use crate::core::pool::{Durability, Pool, PoolPathGuard};
#[cfg(test)]
use serde_json::Value;
use std::ffi::{CStr, CString, c_void};
use std::os::raw::c_char;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "abi_async.rs"]
mod async_io;

#[unsafe(no_mangle)]
pub extern "C" fn pls_abi_major() -> u32 {
    2
}

#[repr(C)]
pub struct pls_client {
    client: LocalClient,
}

#[repr(C)]
pub struct pls_pool {
    pub(crate) pool: PoolHandle,
}

#[repr(C)]
pub struct pls_reader {
    state: Mutex<StreamState>,
    cancel: Arc<CancelSignal>,
    subscription: OnceLock<PoolSubscription>,
}

static READ_WAITERS: OnceLock<SharedPoolWaiters> = OnceLock::new();

enum StreamState {
    Local { pool: Arc<Pool>, state: TailState },
    Remote(RemoteFrames),
}

impl StreamState {
    fn next<T>(
        &mut self,
        wait: Option<Duration>,
        select: impl Fn(crate::api::FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        match self {
            Self::Local { pool, state } => state.next_wait(pool, wait, select),
            Self::Remote(reader) => reader.next(wait, usize::MAX, select),
        }
    }
}

#[repr(C)]
pub struct pls_udp_client {
    client: crate::api::UdpClient,
}

#[repr(C)]
pub struct pls_udp_pool {
    pub(crate) pool: crate::api::UdpPool,
}

#[repr(C)]
pub struct pls_udp_follow(Arc<UdpEventRead>);

struct UdpEventRead {
    follow: tokio::sync::Mutex<crate::api::AsyncUdpRead>,
    cancel: CancelSignal,
}

#[repr(C)]
#[derive(Default)]
pub struct pls_buf {
    data: *mut u8,
    len: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct pls_feed_receipt {
    pub(crate) seq: u64,
    pub(crate) time: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct pls_udp_event {
    kind: u32,
    reason: u32,
    seq: u64,
    time: u64,
    first: u64,
    last: u64,
    start_seq: u64,
    next_seq: u64,
    end_seq: u64,
    has_end: u8,
    terminal: u8,
    reserved: u8,
    payload: pls_buf,
}

#[repr(C)]
pub struct pls_error {
    kind: i32,
    message: *mut c_char,
    path: *mut c_char,
    seq: u64,
    offset: u64,
    has_seq: u8,
    has_offset: u8,
    missing: u64,
    next_seq: u64,
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_client_new(
    pool_dir: *const c_char,
    out_client: *mut *mut pls_client,
    out_err: *mut *mut pls_error,
) -> i32 {
    if out_client.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_client is null"),
        );
    }
    let client = if pool_dir.is_null() {
        LocalClient::new()
    } else {
        let dir = unsafe { CStr::from_ptr(pool_dir) }
            .to_str()
            .map_err(|_| Error::new(ErrorKind::Usage).with_message("pool_dir is not valid UTF-8"));
        match dir {
            Ok(dir) => LocalClient::new().with_pool_dir(PathBuf::from(dir)),
            Err(err) => return fail(out_err, err),
        }
    };
    let handle = Box::new(pls_client { client });
    unsafe {
        *out_client = Box::into_raw(handle);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_client_free(client: *mut pls_client) {
    if client.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(client));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_create(
    client: *mut pls_client,
    pool_ref: *const c_char,
    size_bytes: u64,
    out_pool: *mut *mut pls_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    create_described_pool(
        client,
        pool_ref,
        size_bytes,
        Default::default(),
        out_pool,
        out_err,
    )
}

fn description_from_json(
    data: *const u8,
    len: usize,
) -> Result<crate::api::PoolDescription, Error> {
    if data.is_null() || len > isize::MAX as usize {
        return Err(Error::new(ErrorKind::Usage).with_message("invalid pool description buffer"));
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    serde_json::from_slice(bytes).map_err(|err| {
        Error::new(ErrorKind::Usage)
            .with_message("invalid pool description JSON")
            .with_source(err)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_create_described(
    client: *mut pls_client,
    pool_ref: *const c_char,
    size_bytes: u64,
    description: *const u8,
    description_len: usize,
    out_pool: *mut *mut pls_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    match description_from_json(description, description_len) {
        Ok(description) => {
            create_described_pool(client, pool_ref, size_bytes, description, out_pool, out_err)
        }
        Err(err) => fail(out_err, err),
    }
}

fn create_described_pool(
    client: *mut pls_client,
    pool_ref: *const c_char,
    size_bytes: u64,
    description: crate::api::PoolDescription,
    out_pool: *mut *mut pls_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    if out_pool.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_pool is null"),
        );
    }
    let client = match borrow_client(client, out_err) {
        Ok(client) => client,
        Err(code) => return code,
    };
    let pool_ref = match parse_pool_ref(pool_ref, out_err) {
        Ok(pool_ref) => pool_ref,
        Err(code) => return code,
    };
    let size = if size_bytes == 0 {
        crate::api::DEFAULT_POOL_SIZE
    } else {
        size_bytes
    };
    let options = PoolOptions::new(size).with_description(description);
    let result = match &pool_ref {
        PoolRef::Uri(uri) => crate::api::RemoteClient::for_pool_uri(uri)
            .and_then(|client| client.create_pool(&pool_ref, options))
            .map(PoolHandle::Remote),
        _ => client
            .client
            .create_pool(&pool_ref, options)
            .map(PoolHandle::from),
    };
    let pool = match result {
        Ok(pool) => pool,
        Err(err) => return fail(out_err, err),
    };
    let handle = Box::new(pls_pool { pool });
    unsafe {
        *out_pool = Box::into_raw(handle);
    }
    0
}

fn open_pool_handle(
    client: *mut pls_client,
    pool_ref: *const c_char,
    create: bool,
    source: Option<&str>,
    out_pool: *mut *mut pls_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    let default_client;
    let client = if client.is_null() {
        default_client = LocalClient::new();
        &default_client
    } else {
        match borrow_client(client, out_err) {
            Ok(client) => &client.client,
            Err(code) => return code,
        }
    };
    let pool_ref = match parse_pool_ref(pool_ref, out_err) {
        Ok(pool_ref) => pool_ref,
        Err(code) => return code,
    };
    if out_pool.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_pool is null"),
        );
    }
    let result = match &pool_ref {
        PoolRef::Uri(uri) => crate::api::RemoteClient::for_pool_uri(uri)
            .and_then(|client| match source {
                Some(source) => client.open_pool_with_source(&pool_ref, create, source),
                None => client.open_pool(&pool_ref, create),
            })
            .map(PoolHandle::Remote),
        _ => match source {
            Some(source) => client.open_pool_with_source(&pool_ref, create, source),
            None => client.open_pool(&pool_ref, create),
        }
        .map(PoolHandle::from),
    };
    let pool = match result {
        Ok(pool) => pool,
        Err(err) => return fail(out_err, err),
    };
    let handle = Box::new(pls_pool { pool });
    unsafe {
        *out_pool = Box::into_raw(handle);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_free(pool: *mut pls_pool) {
    if pool.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(pool));
    }
}

pub(crate) fn stream_wait(timeout_ms: u64) -> Option<Duration> {
    (timeout_ms != u64::MAX).then(|| Duration::from_millis(timeout_ms))
}

pub(crate) fn read_stream<T>(
    stream: &pls_reader,
    wait: Option<Duration>,
    select: impl Fn(crate::api::FrameRef, &[String]) -> Result<Option<T>, Error>,
) -> Result<TailOutcome<T>, Error> {
    let mut state = stream
        .state
        .lock()
        .map_err(|_| Error::new(ErrorKind::Internal).with_message("stream state is unavailable"))?;
    state.next(wait, select)
}

#[unsafe(export_name = "pls_internal_stream_next_wait")]
pub extern "C" fn pls_stream_next_wait(
    stream: *mut pls_reader,
    timeout_ms: u64,
    out_message: *mut pls_buf,
    out_err: *mut *mut pls_error,
) -> i32 {
    if out_message.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_message is null"),
        );
    }
    let stream = match borrow_stream(stream, out_err) {
        Ok(stream) => stream,
        Err(code) => return code,
    };
    match read_stream(
        stream,
        stream_wait(timeout_ms),
        crate::api::select_frame_json,
    ) {
        Ok(TailOutcome::Item(message)) => match write_json_buf(out_message, message) {
            Ok(()) => 1,
            Err(err) => fail(out_err, err),
        },
        Ok(TailOutcome::WaitExpired) => 0,
        Ok(TailOutcome::Finished) => 2,
        Ok(TailOutcome::Cancelled) => 3,
        Err(err) => fail(out_err, err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_reader_cancel(stream: *mut pls_reader) {
    if let Some(stream) = unsafe { stream.as_ref() } {
        stream.cancel.cancel();
    }
}

/// Open a UDP client for the explicit server endpoint, such as
/// `udp://127.0.0.1:9701`.
#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_client_new(
    endpoint: *const c_char,
    out_client: *mut *mut pls_udp_client,
    out_err: *mut *mut pls_error,
) -> i32 {
    if out_client.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_client is null"),
        );
    }
    let endpoint = match parse_utf8_cstr(endpoint, "endpoint") {
        Ok(endpoint) => endpoint,
        Err(err) => return fail(out_err, err),
    };
    let client = match crate::api::UdpClient::new(endpoint) {
        Ok(client) => client,
        Err(err) => return fail(out_err, err),
    };
    unsafe {
        *out_client = Box::into_raw(Box::new(pls_udp_client { client }));
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_client_free(client: *mut pls_udp_client) {
    if !client.is_null() {
        unsafe { drop(Box::from_raw(client)) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_client_open_pool(
    client: *mut pls_udp_client,
    pool_name: *const c_char,
    out_pool: *mut *mut pls_udp_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    pls_internal_udp_client_open_pool(client, pool_name, ptr::null(), out_pool, out_err)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_udp_client_open_pool(
    client: *mut pls_udp_client,
    pool_name: *const c_char,
    source: *const c_char,
    out_pool: *mut *mut pls_udp_pool,
    out_err: *mut *mut pls_error,
) -> i32 {
    if out_pool.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("out_pool is null"),
        );
    }
    if client.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("client is null"),
        );
    }
    let pool_name = match parse_utf8_cstr(pool_name, "pool_name") {
        Ok(pool_name) => pool_name,
        Err(err) => return fail(out_err, err),
    };
    let source = if source.is_null() {
        None
    } else {
        match parse_utf8_cstr(source, "source") {
            Ok(source) => Some(source),
            Err(err) => return fail(out_err, err),
        }
    };
    let pool = match unsafe { &*client }
        .client
        .open_pool_with_source(&PoolRef::name(pool_name), source)
    {
        Ok(pool) => pool,
        Err(err) => return fail(out_err, err),
    };
    unsafe {
        *out_pool = Box::into_raw(Box::new(pls_udp_pool { pool }));
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_pool_free(pool: *mut pls_udp_pool) {
    if !pool.is_null() {
        unsafe { drop(Box::from_raw(pool)) };
    }
}

impl UdpEventRead {
    async fn next_event(
        &self,
        timeout_ms: u64,
    ) -> Result<TailOutcome<crate::api::UdpViewEvent>, Error> {
        let mut follow = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Ok(TailOutcome::Cancelled),
            follow = self.follow.lock() => follow,
        };
        if timeout_ms == 0 {
            return Ok(match follow.poll_event()? {
                Some(event) => TailOutcome::Item(event),
                None if follow.is_finished() => TailOutcome::Finished,
                None => TailOutcome::WaitExpired,
            });
        }
        let deadline = stream_wait(timeout_ms)
            .map(|wait| {
                Instant::now().checked_add(wait).ok_or_else(|| {
                    Error::new(ErrorKind::Usage).with_message("UDP wait is too large")
                })
            })
            .transpose()?;
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Ok(TailOutcome::Cancelled),
            event = follow.next_event() => Ok(match event? {
                Some(event) => TailOutcome::Item(event),
                None => TailOutcome::Finished,
            }),
            _ = async {
                if let Some(deadline) = deadline {
                    tokio::time::sleep_until(deadline.into()).await;
                } else {
                    std::future::pending::<()>().await;
                }
            }
            => Ok(TailOutcome::WaitExpired),
        }
    }
}

fn run_udp<T: Send + 'static>(
    operation: impl std::future::Future<Output = Result<T, Error>> + Send + 'static,
) -> Result<T, Error> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    crate::api::stream_runtime()?.spawn(async move {
        let _ = send.send(operation.await);
    });
    receive.recv().map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("UDP reader task stopped")
            .with_source(err)
    })?
}

/// DATA returns an independent view owner; control events return a null owner.
#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_follow_next_view(
    follow: *mut pls_udp_follow,
    timeout_ms: u64,
    out_event: *mut pls_udp_event,
    out_owner: *mut *const crate::abi_views::pls_message_view,
    out_err: *mut *mut pls_error,
) -> i32 {
    if follow.is_null() || out_event.is_null() || out_owner.is_null() {
        return fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("invalid UDP view argument"),
        );
    }
    let follow = unsafe { &*follow }.0.clone();
    match run_udp(async move { follow.next_event(timeout_ms).await }) {
        Ok(TailOutcome::Item(event)) => match write_udp_event(out_event, out_owner, event) {
            Ok(()) => 1,
            Err(err) => fail(out_err, err),
        },
        Ok(TailOutcome::WaitExpired) => 0,
        Ok(TailOutcome::Finished) => 2,
        Ok(TailOutcome::Cancelled) => 3,
        Err(err) => fail(out_err, err),
    }
}

/// Signal an in-progress bounded wait to return with status 3.
#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_follow_cancel(follow: *mut pls_udp_follow) {
    if !follow.is_null() {
        unsafe { &*follow }.0.cancel.cancel();
    }
}

/// Close the subscription and free the handle after active calls return.
#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_follow_free(follow: *mut pls_udp_follow) {
    if follow.is_null() {
        return;
    }
    let follow = unsafe { Box::from_raw(follow) };
    follow.0.cancel.cancel();
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_event_free(event: *mut pls_udp_event) {
    if event.is_null() {
        return;
    }
    unsafe {
        let event = &mut *event;
        pls_buf_free(&mut event.payload);
        *event = pls_udp_event::default();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_reader_free(stream: *mut pls_reader) {
    if stream.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(stream));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_buf_free(buf: *mut pls_buf) {
    if buf.is_null() {
        return;
    }
    unsafe {
        let buf = &mut *buf;
        if !buf.data.is_null() && buf.len != 0 {
            drop(Vec::from_raw_parts(buf.data, buf.len, buf.len));
        }
        buf.data = ptr::null_mut();
        buf.len = 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_error_free(err: *mut pls_error) {
    if err.is_null() {
        return;
    }
    unsafe {
        let err = Box::from_raw(err);
        if !err.message.is_null() {
            drop(CString::from_raw(err.message));
        }
        if !err.path.is_null() {
            drop(CString::from_raw(err.path));
        }
    }
}

fn borrow_client<'a>(
    client: *mut pls_client,
    out_err: *mut *mut pls_error,
) -> Result<&'a mut pls_client, i32> {
    if client.is_null() {
        return Err(fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("client is null"),
        ));
    }
    unsafe { Ok(&mut *client) }
}

pub(crate) fn borrow_pool<'a>(
    pool: *mut pls_pool,
    out_err: *mut *mut pls_error,
) -> Result<&'a mut pls_pool, i32> {
    if pool.is_null() {
        return Err(fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("pool is null"),
        ));
    }
    unsafe { Ok(&mut *pool) }
}

pub(crate) fn borrow_stream<'a>(
    stream: *mut pls_reader,
    out_err: *mut *mut pls_error,
) -> Result<&'a pls_reader, i32> {
    if stream.is_null() {
        return Err(fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("stream is null"),
        ));
    }
    unsafe { Ok(&*stream) }
}

fn parse_pool_ref(input: *const c_char, out_err: *mut *mut pls_error) -> Result<PoolRef, i32> {
    if input.is_null() {
        return Err(fail(
            out_err,
            Error::new(ErrorKind::Usage).with_message("pool_ref is null"),
        ));
    }
    let raw = unsafe { CStr::from_ptr(input) }
        .to_str()
        .map_err(|_| Error::new(ErrorKind::Usage).with_message("pool_ref is not valid UTF-8"))
        .map_err(|err| fail(out_err, err))?;
    if raw.contains("://") {
        return Ok(PoolRef::uri(raw));
    }
    #[cfg(windows)]
    if !std::path::Path::new(raw).has_root()
        && matches!(
            std::path::Path::new(raw).components().next(),
            Some(std::path::Component::Prefix(_))
        )
    {
        return Err(fail(out_err, Error::new(ErrorKind::Usage).with_message("drive-relative pool paths are not supported; use an absolute or explicit relative path")));
    }
    if raw.chars().any(std::path::is_separator) {
        Ok(PoolRef::path(raw))
    } else {
        Ok(PoolRef::name(raw))
    }
}

/// The caller must keep the array initialized, readable and unchanged for 'a.
/// A null pointer represents an empty array only when the count is zero.
pub(crate) unsafe fn input_slice<'a, T>(data: *const T, len: usize) -> Result<&'a [T], Error> {
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null()
        || !data.is_aligned()
        || size_of::<T>().saturating_mul(len) > isize::MAX as usize
    {
        return Err(Error::new(ErrorKind::Usage).with_message("invalid native input span"));
    }
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

// Callers retain these C input bytes through the ABI operation.
pub(crate) unsafe fn feed_input_bytes<'a>(
    bytes: *const u8,
    len: usize,
    name: &str,
) -> Result<&'a [u8], Error> {
    if bytes.is_null() {
        return Err(Error::new(ErrorKind::Usage).with_message(format!("{name} is null")));
    }
    unsafe { input_slice(bytes, len) }
}

fn parse_utf8_cstr(input: *const c_char, name: &str) -> Result<String, Error> {
    if input.is_null() {
        return Err(Error::new(ErrorKind::Usage).with_message(format!("{name} is null")));
    }
    unsafe { CStr::from_ptr(input) }
        .to_str()
        .map(str::to_owned)
        .map_err(|err| {
            Error::new(ErrorKind::Usage)
                .with_message(format!("{name} is not valid UTF-8"))
                .with_source(err)
        })
}

fn write_udp_event(
    out_event: *mut pls_udp_event,
    out_owner: *mut *const crate::abi_views::pls_message_view,
    event: crate::api::UdpViewEvent,
) -> Result<(), Error> {
    let mut out = pls_udp_event::default();
    let mut owner = ptr::null();
    match event {
        crate::api::UdpStreamEvent::Frame(view) => {
            out.kind = 1;
            out.seq = view.seq;
            out.time = view.time;
            crate::abi_views::publish(view, &mut owner)?;
        }
        crate::api::UdpStreamEvent::Skip {
            first,
            last,
            reason,
        } => {
            out.kind = 2;
            out.first = first;
            out.last = last;
            out.reason = match reason {
                crate::api::UdpSkipReason::Unknown => 0,
                crate::api::UdpSkipReason::Oversized => 1,
                crate::api::UdpSkipReason::Retention => 2,
                crate::api::UdpSkipReason::Pressure => 3,
            };
        }
        crate::api::UdpStreamEvent::Progress {
            start_seq,
            next_seq,
            end_seq,
            terminal,
        } => {
            out.kind = 3;
            out.start_seq = start_seq;
            out.next_seq = next_seq;
            if let Some(end_seq) = end_seq {
                out.end_seq = end_seq;
                out.has_end = 1;
            }
            out.terminal = u8::from(terminal);
        }
    }
    unsafe {
        *out_event = out;
        *out_owner = owner;
    }

    Ok(())
}

pub(crate) fn write_json_buf(out_message: *mut pls_buf, json_bytes: Vec<u8>) -> Result<(), Error> {
    if out_message.is_null() {
        return Err(Error::new(ErrorKind::Usage).with_message("out_message is null"));
    }
    unsafe { out_message.write(owned_bytes(json_bytes)) };
    Ok(())
}

fn owned_bytes(bytes: Vec<u8>) -> pls_buf {
    let data = bytes.into_boxed_slice();
    let len = data.len();
    pls_buf {
        data: Box::into_raw(data).cast::<u8>(),
        len,
    }
}

pub(crate) fn fail(out_err: *mut *mut pls_error, err: Error) -> i32 {
    if out_err.is_null() {
        return -1;
    }
    let error = Box::new(pls_error {
        kind: error_kind_code(err.kind()),
        message: to_c_string(err.message().unwrap_or("")),
        path: err
            .path()
            .map(|path| to_c_string(path.to_string_lossy().as_ref()))
            .unwrap_or(ptr::null_mut()),
        seq: err.seq().unwrap_or(0),
        offset: err.offset().unwrap_or(0),
        has_seq: if err.seq().is_some() { 1 } else { 0 },
        has_offset: if err.offset().is_some() { 1 } else { 0 },
        missing: err.missing().unwrap_or(0),
        next_seq: err.next_seq().unwrap_or(0),
    });
    unsafe {
        *out_err = Box::into_raw(error);
    }
    -1
}

fn to_c_string(input: &str) -> *mut c_char {
    CString::new(input)
        .unwrap_or_else(|_| {
            CString::new(input.replace('\0', "\\0")).expect("all NUL bytes escaped")
        })
        .into_raw()
}

fn error_kind_code(kind: ErrorKind) -> i32 {
    match kind {
        ErrorKind::Internal => 1,
        ErrorKind::Usage => 2,
        ErrorKind::NotFound => 3,
        ErrorKind::AlreadyExists => 4,
        ErrorKind::Busy => 5,
        ErrorKind::Permission => 6,
        ErrorKind::Corrupt => 7,
        ErrorKind::Io => 8,
        ErrorKind::RetentionGap => 9,
    }
}

#[repr(C)]
pub struct pls_read_options {
    struct_size: u32,
    start_kind: u32,
    start_value: u64,
    tags: *const batches::ViewStreamText,
    tags_len: usize,
}

#[repr(C)]
pub struct pls_feed_options {
    pub(super) struct_size: u32,
    pub(super) durability: u32,
    pub(super) tags: *const batches::ViewStreamText,
    pub(super) tags_len: usize,
}

#[repr(C)]
pub struct pls_open_options {
    struct_size: u32,
    create: u32,
    source: *const c_char,
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_open(
    client: *mut pls_client,
    pool_ref: *const c_char,
    options: *const pls_open_options,
    out: *mut *mut pls_pool,
    error: *mut *mut pls_error,
) -> i32 {
    if options.is_null() {
        return open_pool_handle(client, pool_ref, false, None, out, error);
    }
    let size = unsafe { ptr::addr_of!((*options).struct_size).read() } as usize;
    if size < std::mem::size_of::<pls_open_options>() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("open options are too small"),
        );
    }
    let options = unsafe { &*options };
    if options.create > 1 {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("create must be zero or one"),
        );
    }
    let source = if options.source.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(options.source) }.to_str() {
            Ok(source) => Some(source),
            Err(_) => {
                return fail(
                    error,
                    Error::new(ErrorKind::Usage).with_message("source must be UTF-8"),
                );
            }
        }
    };
    open_pool_handle(client, pool_ref, options.create == 1, source, out, error)
}

#[repr(C)]
#[derive(Default)]
pub struct pls_pool_info {
    path: pls_buf,
    file_size: u64,
    oldest_seq: u64,
    newest_seq: u64,
    about: pls_buf,
    example_json: pls_buf,
    warning: pls_buf,
}

impl pls_pool_info {
    fn from_info(info: crate::api::PoolInfo) -> Result<Self, Error> {
        let example_json = info
            .description
            .example
            .map(|example| serde_json::to_vec(&example))
            .transpose()
            .map_err(|err| {
                Error::new(ErrorKind::Internal)
                    .with_message("failed to serialize pool example")
                    .with_source(err)
            })?;
        Ok(Self {
            path: owned_bytes(info.path.to_string_lossy().into_owned().into_bytes()),
            file_size: info.file_size,
            oldest_seq: info.bounds.oldest_seq.unwrap_or(0),
            newest_seq: info.bounds.newest_seq.unwrap_or(0),
            about: info
                .description
                .about
                .map_or_else(pls_buf::default, |text| owned_bytes(text.into_bytes())),
            example_json: example_json.map_or_else(pls_buf::default, owned_bytes),
            warning: info
                .warning
                .map_or_else(pls_buf::default, |text| owned_bytes(text.into_bytes())),
        })
    }
}

impl Drop for pls_pool_info {
    fn drop(&mut self) {
        pls_buf_free(&mut self.path);
        pls_buf_free(&mut self.about);
        pls_buf_free(&mut self.example_json);
        pls_buf_free(&mut self.warning);
    }
}

#[repr(C)]
pub struct pls_pool_list {
    entries: *const pls_pool_info,
    len: usize,
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_info(
    pool: *mut pls_pool,
    out: *mut pls_pool_info,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_info is null"),
        );
    }
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    match pool.pool.info().and_then(pls_pool_info::from_info) {
        Ok(info) => {
            unsafe { out.write(info) };
            0
        }
        Err(err) => fail(error, err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_info_free(info: *mut pls_pool_info) {
    if let Some(info) = unsafe { info.as_mut() } {
        *info = pls_pool_info::default();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_list(
    client: *mut pls_client,
    out: *mut pls_pool_list,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_list is null"),
        );
    }
    let client = match borrow_client(client, error) {
        Ok(client) => client,
        Err(code) => return code,
    };
    let entries = client.client.list_pools().and_then(|pools| {
        pools
            .into_iter()
            .map(pls_pool_info::from_info)
            .collect::<Result<Vec<_>, _>>()
    });
    match entries {
        Ok(entries) => {
            let len = entries.len();
            let entries = if len == 0 {
                ptr::null()
            } else {
                Box::into_raw(entries.into_boxed_slice()).cast::<pls_pool_info>()
            };
            unsafe { out.write(pls_pool_list { entries, len }) };
            0
        }
        Err(err) => fail(error, err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_list_free(list: *mut pls_pool_list) {
    if let Some(list) = unsafe { list.as_mut() } {
        if !list.entries.is_null() {
            let entries = ptr::slice_from_raw_parts_mut(list.entries.cast_mut(), list.len);
            unsafe { drop(Box::from_raw(entries)) };
        }
        list.entries = ptr::null();
        list.len = 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_info_json(
    pool: *mut pls_pool,
    out: *mut pls_buf,
    error: *mut *mut pls_error,
) -> i32 {
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    let result = pool
        .pool
        .info()
        .and_then(|info| write_wire(out, &pool_info_wire(&info)));
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_set_description(
    pool: *mut pls_pool,
    description: *const u8,
    description_len: usize,
    error: *mut *mut pls_error,
) -> i32 {
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    description_from_json(description, description_len)
        .and_then(|description| pool.pool.set_description(description))
        .map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_list_json(
    client: *mut pls_client,
    out: *mut pls_buf,
    error: *mut *mut pls_error,
) -> i32 {
    let client = match borrow_client(client, error) {
        Ok(client) => client,
        Err(code) => return code,
    };
    let result = client
        .client
        .list_pools()
        .and_then(|pools| write_wire(out, &pools.iter().map(pool_info_wire).collect::<Vec<_>>()));
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_delete(
    client: *mut pls_client,
    pool_ref: *const c_char,
    error: *mut *mut pls_error,
) -> i32 {
    let client = match borrow_client(client, error) {
        Ok(client) => client,
        Err(code) => return code,
    };
    let pool_ref = match parse_pool_ref(pool_ref, error) {
        Ok(pool_ref) => pool_ref,
        Err(code) => return code,
    };
    let result = match &pool_ref {
        PoolRef::Uri(uri) => crate::api::RemoteClient::for_pool_uri(uri)
            .and_then(|client| client.delete_pool(&pool_ref)),
        _ => client.client.delete_pool(&pool_ref),
    };
    result.map_or_else(|err| fail(error, err), |()| 0)
}

fn pool_info_wire(info: &crate::api::PoolInfo) -> crate::interface_wire::PoolInfoWire {
    crate::interface_wire::pool_info_wire!(info.path.display(), info)
}

fn write_wire(out: *mut pls_buf, value: &impl serde::Serialize) -> Result<(), Error> {
    let bytes = serde_json::to_vec(value).map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("failed to serialize response")
            .with_source(err)
    })?;
    write_json_buf(out, bytes)
}

#[unsafe(export_name = "pls_internal_pool_feed_json")]
pub extern "C" fn pls_pool_feed_json_message(
    pool: *mut pls_pool,
    bytes: *const u8,
    len: usize,
    options: *const pls_feed_options,
    out: *mut pls_buf,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_message is null"),
        );
    }
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    let result = (|| {
        let bytes = unsafe { feed_input_bytes(bytes, len, "json_bytes") }?;
        let (durability, tags) = feed_arguments(options)?;
        let message = pool
            .pool
            .feed_prepared_json(bytes, &tags.unwrap_or_default(), durability)?;
        write_json_buf(out, message.to_json()?)
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_feed_json(
    pool: *mut pls_pool,
    bytes: *const u8,
    len: usize,
    options: *const pls_feed_options,
    out: *mut pls_feed_receipt,
    error: *mut *mut pls_error,
) -> i32 {
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    let result = (|| {
        let json = unsafe { feed_input_bytes(bytes, len, "json_bytes") }?;
        let (durability, tags) = feed_arguments(options)?;
        let tags = tags.unwrap_or_default();
        let crate::api::FeedReceipt { seq, time } = match &mut pool.pool {
            PoolHandle::Local(pool) => {
                let body =
                    crate::view::text::checked_json_feed_body(json, &tags, pool.source.as_deref())?;
                pool.append_prepared_text(&body, durability)?
            }
            PoolHandle::Remote(pool) => {
                let view =
                    crate::view::MessageView::from_text_json(json, &tags, pool.source.as_deref())?;
                pool.feed_view_receipt(&view, durability)?
            }
        };
        if !out.is_null() {
            unsafe { out.write(pls_feed_receipt { seq, time }) };
        }
        Ok(())
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

pub(crate) fn parse_feed(options: *const pls_feed_options) -> Result<Feed, Error> {
    let (durability, tags) = feed_arguments(options)?;
    let feed = Feed::new().durability(durability);
    Ok(match tags {
        Some(tags) => feed.tags(tags),
        None => feed,
    })
}

pub(crate) fn feed_arguments<'a>(
    options: *const pls_feed_options,
) -> Result<(Durability, Option<Vec<&'a str>>), Error> {
    if options.is_null() {
        return Ok((Durability::Fast, None));
    }
    let size = unsafe { ptr::addr_of!((*options).struct_size).read() } as usize;
    if size < std::mem::size_of::<pls_feed_options>() {
        return Err(Error::new(ErrorKind::Usage).with_message("feed options are too small"));
    }
    let options = unsafe { &*options };
    let durability = match options.durability {
        0 => Durability::Fast,
        1 => Durability::Flush,
        _ => {
            return Err(
                Error::new(ErrorKind::Usage).with_message("durability must be fast or flush")
            );
        }
    };
    let tags = if options.tags_len == 0 {
        None
    } else {
        Some(unsafe { batches::tag_spans(options.tags, options.tags_len) }?)
    };
    Ok((durability, tags))
}

fn parse_read(options: *const pls_read_options) -> Result<Read, Error> {
    if options.is_null() {
        return Ok(Read::new());
    }
    let size = unsafe { ptr::addr_of!((*options).struct_size).read() } as usize;
    if size < std::mem::size_of::<pls_read_options>() {
        return Err(Error::new(ErrorKind::Usage).with_message("read options are too small"));
    }
    let options = unsafe { &*options };
    let read = match options.start_kind {
        0 => Read::new(),
        1 => Read::since(Since::Oldest),
        2 => Read::since(Since::Seq(options.start_value)),
        3 => Read::since(Since::At(options.start_value)),
        4 => Read::since(Since::Ago(Duration::from_nanos(options.start_value))),
        5 => Read::last(options.start_value),
        6 => Read::after(options.start_value),
        _ => return Err(Error::new(ErrorKind::Usage).with_message("invalid read start kind")),
    };
    Ok(read.tags(unsafe { batches::tag_spans(options.tags, options.tags_len) }?))
}

fn local_read_state(
    pool: Pool,
    options: Read,
    live: bool,
    cancel: &Arc<CancelSignal>,
) -> Result<StreamState, Error> {
    let state = pool.read_state(options.with_cancel_signal(cancel.clone()), live)?;
    Ok(StreamState::Local {
        pool: Arc::new(pool),
        state,
    })
}

fn remote_read_state(
    pool: &RemotePool,
    options: Read,
    live: bool,
    cancel: &Arc<CancelSignal>,
) -> Result<StreamState, Error> {
    let options = options.with_cancel_signal(cancel.clone());
    let reader = if live {
        pool.follow(options)?
    } else {
        pool.fetch(options)?
    };
    RemoteFrames::start(reader, cancel.clone()).map(StreamState::Remote)
}

fn open_text(
    pool: *mut pls_pool,
    options: *const pls_read_options,
    live: bool,
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
) -> i32 {
    open_text_with(out, error, |cancel| {
        let pool = borrow_pool(pool, error)?;
        let options = parse_read(options).map_err(|err| fail(error, err))?;
        let state = match &pool.pool {
            PoolHandle::Local(source) => source
                .reopen()
                .and_then(|pool| local_read_state(pool, options, live, cancel)),
            PoolHandle::Remote(pool) => remote_read_state(pool, options, live, cancel),
        };
        state.map_err(|err| fail(error, err))
    })
}

fn open_text_with(
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
    start: impl FnOnce(&Arc<CancelSignal>) -> Result<StreamState, i32>,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_stream is null"),
        );
    }
    let cancel = Arc::new(CancelSignal::default());
    let state = match start(&cancel) {
        Ok(state) => state,
        Err(code) => return code,
    };
    let stream = Box::new(pls_reader {
        state: Mutex::new(state),
        cancel,
        subscription: OnceLock::new(),
    });
    unsafe {
        *out = Box::into_raw(stream);
    }
    0
}

enum DetachedReadSource {
    Local(PoolPathGuard),
    Remote(RemotePool),
}

#[repr(C)]
pub struct pls_detached_read_source {
    context: *mut c_void,
    open: unsafe extern "C" fn(
        *mut c_void,
        *const pls_read_options,
        bool,
        *mut *mut pls_reader,
        *mut *mut pls_error,
    ) -> i32,
    release: unsafe extern "C" fn(*mut c_void),
}

// Capture only the original file identity or remote reference. The caller can
// release its pool handle lock before the file open, time seek or HTTPS request.
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_capture_read_source(
    pool: *mut pls_pool,
    out: *mut pls_detached_read_source,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(error, Error::new(ErrorKind::Usage));
    }
    let pool = match borrow_pool(pool, error) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    let source = match &pool.pool {
        PoolHandle::Local(pool) => pool.clone_path_guard().map(DetachedReadSource::Local),
        PoolHandle::Remote(pool) => Ok(DetachedReadSource::Remote(pool.clone())),
    };
    match source {
        Ok(source) => {
            unsafe {
                out.write(pls_detached_read_source {
                    context: Box::into_raw(Box::new(source)).cast(),
                    open: open_detached_read,
                    release: release_detached_read,
                });
            }
            0
        }
        Err(err) => fail(error, err),
    }
}

unsafe extern "C" fn open_detached_read(
    context: *mut c_void,
    options: *const pls_read_options,
    live: bool,
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
) -> i32 {
    let source = unsafe { &*context.cast::<DetachedReadSource>() };
    open_text_with(out, error, |cancel| {
        let options = parse_read(options).map_err(|err| fail(error, err))?;
        let state = match source {
            DetachedReadSource::Local(path) => path
                .reopen()
                .and_then(|pool| local_read_state(pool, options, live, cancel)),
            DetachedReadSource::Remote(pool) => remote_read_state(pool, options, live, cancel),
        };
        state.map_err(|err| fail(error, err))
    })
}

unsafe extern "C" fn release_detached_read(context: *mut c_void) {
    drop(unsafe { Box::from_raw(context.cast::<DetachedReadSource>()) });
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_local_async_read(
    handle: *mut pls_pool,
    options: *const pls_read_options,
    live: bool,
    wake: extern "C" fn(u64, bool),
    token: u64,
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("out_stream is null"),
        );
    }
    let handle = match borrow_pool(handle, error) {
        Ok(handle) => handle,
        Err(code) => return code,
    };
    let result = (|| {
        let PoolHandle::Local(source) = &handle.pool else {
            return Err(Error::new(ErrorKind::Usage).with_message("expected a local pool"));
        };
        let read = parse_read(options)?;
        let (pool, subscription) = if live {
            let (pool, sub) = READ_WAITERS
                .get_or_init(SharedPoolWaiters::default)
                .subscribe(
                    source,
                    || source.reopen().map(Arc::new),
                    move |removed| wake(token, removed),
                )?;
            (pool, Some(sub))
        } else {
            (Arc::new(source.reopen()?), None)
        };
        let cancel = Arc::new(CancelSignal::default());
        let state = pool.shared_read_state(read.cancel(cancel.flag()), live)?;
        Ok(Box::new(pls_reader {
            state: Mutex::new(StreamState::Local { pool, state }),
            cancel,
            subscription: subscription.map(OnceLock::from).unwrap_or_default(),
        }))
    })();
    match result {
        Ok(stream) => {
            unsafe { *out = Box::into_raw(stream) };
            0
        }
        Err(err) => fail(error, err),
    }
}

/// Register one readiness hint for this reader's lifetime. Callers must
/// still try a nonblocking read before waiting for the next hint.
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_reader_watch(
    stream: *const pls_reader,
    wake: ReadWake,
    token: u64,
) -> bool {
    let Some(stream) = (unsafe { stream.as_ref() }) else {
        return false;
    };
    let Ok(state) = stream.state.lock() else {
        return false;
    };
    match &*state {
        StreamState::Local { pool, .. } => {
            if stream.subscription.get().is_some() {
                return false;
            }
            READ_WAITERS
                .get_or_init(SharedPoolWaiters::default)
                .subscribe(
                    pool,
                    || Ok(pool.clone()),
                    move |removed| wake(token, removed),
                )
                .is_ok_and(|(_, subscription)| stream.subscription.set(subscription).is_ok())
        }
        StreamState::Remote(reader) => reader.watch(wake, token),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_is_remote(pool: *const pls_pool) -> bool {
    unsafe { pool.as_ref() }.is_some_and(|pool| matches!(pool.pool, PoolHandle::Remote(_)))
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_follow(
    pool: *mut pls_pool,
    options: *const pls_read_options,
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
) -> i32 {
    open_text(pool, options, true, out, error)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_pool_fetch(
    pool: *mut pls_pool,
    options: *const pls_read_options,
    out: *mut *mut pls_reader,
    error: *mut *mut pls_error,
) -> i32 {
    open_text(pool, options, false, out, error)
}

// A successful UDP feed only confirms local socket admission.
#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_pool_feed_json(
    pool: *mut pls_udp_pool,
    bytes: *const u8,
    len: usize,
    options: *const pls_feed_options,
    error: *mut *mut pls_error,
) -> i32 {
    let result = (|| {
        let pool = unsafe { pool.as_ref() }
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("UDP pool is null"))?;
        let bytes = unsafe { feed_input_bytes(bytes, len, "json_bytes") }?;
        let (durability, tags) = feed_arguments(options)?;
        let view =
            crate::view::MessageView::from_text_json(bytes, &tags.unwrap_or_default(), None)?;
        pool.pool.feed_view(&view, durability, true)
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_udp_pool_feed_device(
    pool: *mut pls_udp_pool,
    bytes: *const u8,
    len: usize,
    error: *mut *mut pls_error,
) -> i32 {
    let result = (|| {
        let pool = unsafe { pool.as_ref() }
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("UDP pool is null"))?;
        let body = unsafe { feed_input_bytes(bytes, len, "device body") }?;
        if body.first() != Some(&0) {
            crate::api::internal::decode_device_feed(body, None, &[])?;
        }
        pool.pool.send_payload(body)
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_udp_pool_feed_view(
    pool: *mut pls_udp_pool,
    owner: *const crate::abi_views::pls_message_view,
    apply_source: bool,
    error: *mut *mut pls_error,
) -> i32 {
    let result = (|| {
        let pool = unsafe { pool.as_ref() }
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("UDP pool is null"))?;
        let view = unsafe { crate::abi_views::owner_view(owner) }
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("UDP message is null"))?;
        pool.pool.feed_view(view, Durability::Fast, apply_source)
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_pool_follow(
    pool: *mut pls_udp_pool,
    options: *const pls_read_options,
    out: *mut *mut pls_udp_follow,
    error: *mut *mut pls_error,
) -> i32 {
    udp_pool_read(pool, options, true, out, error)
}

#[unsafe(no_mangle)]
pub extern "C" fn pls_udp_pool_fetch(
    pool: *mut pls_udp_pool,
    options: *const pls_read_options,
    out: *mut *mut pls_udp_follow,
    error: *mut *mut pls_error,
) -> i32 {
    udp_pool_read(pool, options, false, out, error)
}

fn udp_pool_read(
    pool: *mut pls_udp_pool,
    options: *const pls_read_options,
    live: bool,
    out: *mut *mut pls_udp_follow,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(
            error,
            Error::new(ErrorKind::Usage).with_message("invalid UDP reader arguments"),
        );
    }
    let result = (|| {
        let handle = unsafe { pool.as_ref() }
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("UDP pool is null"))?;
        let read = parse_read(options)?;
        let pool = handle.pool.clone();
        let follow =
            run_udp(async move { crate::api::AsyncUdpRead::open(&pool, read, live).await })?;
        unsafe {
            *out = Box::into_raw(Box::new(pls_udp_follow(Arc::new(UdpEventRead {
                follow: tokio::sync::Mutex::new(follow),
                cancel: CancelSignal::default(),
            }))));
        }
        Ok(())
    })();
    result.map_or_else(|err| fail(error, err), |()| 0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn c_pool_list_includes_legacy_warning_and_readable_pool() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.plasmite");
        std::fs::write(
            &archive,
            include_bytes!("../tests/fixtures/pool-v1.3.0.plasmite"),
        )
        .unwrap();
        drop(
            crate::api::Pool::create(
                directory.path().join("live.plasmite"),
                crate::api::PoolOptions::new(32768),
            )
            .unwrap(),
        );

        let path = std::ffi::CString::new(directory.path().to_str().unwrap()).unwrap();
        let mut client = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        assert_eq!(
            super::pls_client_new(path.as_ptr(), &mut client, &mut error),
            0
        );
        let mut list = super::pls_pool_list {
            entries: std::ptr::null(),
            len: 0,
        };
        assert_eq!(super::pls_pool_list(client, &mut list, &mut error), 0);
        assert_eq!(list.len, 2);
        let entries = unsafe { std::slice::from_raw_parts(list.entries, list.len) };
        let legacy = entries.iter().find(|entry| entry.warning.len != 0).unwrap();
        let warning =
            unsafe { std::slice::from_raw_parts(legacy.warning.data, legacy.warning.len) };
        assert!(
            std::str::from_utf8(warning)
                .unwrap()
                .contains("Read it with Plasmite 1.3")
        );
        assert_eq!((legacy.oldest_seq, legacy.newest_seq), (0, 0));
        assert!(entries.iter().any(|entry| entry.warning.len == 0));
        super::pls_pool_list_free(&mut list);
        super::pls_client_free(client);
    }

    use super::*;
    use std::ffi::{CStr, CString};

    #[test]
    fn native_input_checks_array_bounds_before_borrowing() {
        let value = 1u64;
        unsafe {
            assert!(input_slice::<u64>(std::ptr::null(), 0).unwrap().is_empty());
            assert!(input_slice::<u64>(std::ptr::null(), 1).is_err());
            assert!(input_slice(&value, isize::MAX as usize / 8 + 1).is_err());
            assert_eq!(input_slice(&value, 1).unwrap(), &[1]);
        }
    }

    #[test]
    fn c_error_escapes_nul_in_message() {
        let mut error = ptr::null_mut();
        let result = fail(
            &mut error,
            Error::new(ErrorKind::Usage).with_message("before\0after"),
        );
        assert_eq!(result, -1);
        assert!(!error.is_null());
        let (kind, message) = unsafe {
            let error = &*error;
            assert!(!error.message.is_null());
            (error.kind, CStr::from_ptr(error.message).to_owned())
        };
        pls_error_free(error);

        assert_eq!(kind, 2);
        assert_eq!(message.as_bytes(), br"before\0after");
    }

    fn parse_buf(buf: &pls_buf) -> Value {
        let slice = unsafe { std::slice::from_raw_parts(buf.data, buf.len) };
        serde_json::from_slice(slice).expect("valid json")
    }

    #[test]
    fn abi_live_text_read_keeps_its_json_snapshot() {
        use crate::abi_views::{
            pls_message_release, pls_message_to_json, pls_reader_next, pls_view_json_native_safe,
        };

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sensor.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let pool = Box::into_raw(Box::new(pls_pool {
            pool: Pool::open(&path).unwrap().into(),
        }));
        let mut reader = ptr::null_mut();
        let mut err = ptr::null_mut();
        assert_eq!(pls_pool_follow(pool, ptr::null(), &mut reader, &mut err), 0);
        pls_pool_free(pool);
        writer
            .feed(
                crate::api::FeedInput::Json(br#"{"temperature":21.5}"#),
                Default::default(),
            )
            .unwrap();

        let mut owner = ptr::null();
        assert_eq!(pls_reader_next(reader, 1000, &mut owner, &mut err), 1);
        assert!(unsafe { pls_view_json_native_safe(owner) });
        pls_reader_free(reader);
        let mut json = pls_buf::default();
        assert_eq!(
            unsafe { pls_message_to_json(owner, &mut json, &mut err) },
            0
        );
        assert_eq!(parse_buf(&json)["data"]["temperature"], 21.5);
        pls_buf_free(&mut json);
        unsafe { pls_message_release(owner) };
    }

    #[test]
    fn abi_readers_own_their_pool_and_wait_until_cancelled() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("wait.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let pool = Box::into_raw(Box::new(pls_pool {
            pool: Pool::open(&path).unwrap().into(),
        }));
        let mut json = ptr::null_mut();
        let mut owned = ptr::null_mut();
        let mut err = ptr::null_mut();
        assert_eq!(pls_pool_follow(pool, ptr::null(), &mut json, &mut err), 0);
        assert_eq!(pls_pool_follow(pool, ptr::null(), &mut owned, &mut err), 0);
        pls_pool_free(pool);
        let mut buf = pls_buf::default();
        assert_eq!(pls_stream_next_wait(json, 0, &mut buf, &mut err), 0);
        use crate::abi_views::{pls_message_release, pls_message_seq, pls_reader_next};
        let mut message = ptr::null();
        assert_eq!(pls_reader_next(owned, 1, &mut message, &mut err), 0);
        writer
            .feed(&serde_json::json!({"ready":true}), Default::default())
            .unwrap();
        assert_eq!(pls_stream_next_wait(json, u64::MAX, &mut buf, &mut err), 1);
        assert_eq!(parse_buf(&buf)["seq"], 1);
        pls_buf_free(&mut buf);
        assert_eq!(pls_reader_next(owned, u64::MAX, &mut message, &mut err), 1);
        assert_eq!(unsafe { pls_message_seq(message) }, 1);
        unsafe { pls_message_release(message) };
        message = ptr::null();
        let address = json as usize;
        let reader = std::thread::spawn(move || {
            let mut buf = pls_buf::default();
            let mut err = ptr::null_mut();
            let status =
                pls_stream_next_wait(address as *mut pls_reader, u64::MAX, &mut buf, &mut err);
            assert!(err.is_null());
            status
        });
        pls_reader_cancel(json);
        assert_eq!(reader.join().unwrap(), 3);
        pls_reader_cancel(owned);
        assert_eq!(pls_reader_next(owned, u64::MAX, &mut message, &mut err), 3);
        pls_reader_free(json);
        pls_reader_free(owned);
    }

    #[test]
    fn abi_smoke_udp_delivers_late_and_duplicate_frames() {
        use crate::udp_wire as wire;
        use std::net::UdpSocket;
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let endpoint = CString::new(format!("udp://{}", peer.local_addr().unwrap())).unwrap();
        let base = 1u64 << 53;
        let timestamp = 1_700_000_000_000_000_001u64;
        let worker = std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            let (len, address) = peer.recv_from(&mut buffer).unwrap();
            let (op, id, _) = wire::parse(&buffer[..len]).unwrap();
            assert_eq!(op, wire::SUBSCRIBE);
            peer.send_to(
                &wire::control(
                    wire::CHALLENGE,
                    id,
                    &serde_json::json!({
                        "cookie": {"expires_ms":10_000, "mac":"test-cookie"}
                    }),
                )
                .unwrap(),
                address,
            )
            .unwrap();
            peer.recv_from(&mut buffer).unwrap();
            let send = |packet: Vec<u8>| {
                peer.send_to(&packet, address).unwrap();
            };
            let data = |seq| {
                let json = format!(
                    r#"{{"seq":{seq},"time":"2023-11-14T22:13:20.000000001Z","meta":{{"tags":["tag"]}},"data":{{"value":17}}}}"#
                );
                wire::data(id, json.as_bytes()).unwrap()
            };
            send(data(base + 10));
            let progress = |terminal| {
                wire::control(
                    wire::PROGRESS,
                    id,
                    &wire::Progress {
                        start_seq: base + 10,
                        next_seq: base + 13,
                        end_seq: Some(base + 12),
                        lease_ms: wire::LEASE_MS,
                        terminal,
                    },
                )
                .unwrap()
            };
            send(progress(false));
            send(
                wire::control(
                    wire::SKIP,
                    id,
                    &wire::Skip {
                        first: base + 11,
                        last: base + 11,
                        reason: wire::Reason::Pressure,
                    },
                )
                .unwrap(),
            );
            for seq in [base + 12, base + 11, base + 12] {
                send(data(seq));
            }
            send(progress(true));
        });
        let mut client = ptr::null_mut();
        let mut pool = ptr::null_mut();
        let mut follow = ptr::null_mut();
        let mut error = ptr::null_mut();
        let name = CString::new("sensors").unwrap();
        assert_eq!(
            pls_udp_client_new(endpoint.as_ptr(), &mut client, &mut error),
            0
        );
        assert_eq!(
            pls_udp_client_open_pool(client, name.as_ptr(), &mut pool, &mut error),
            0
        );
        assert_eq!(
            pls_udp_pool_fetch(pool, ptr::null(), &mut follow, &mut error),
            0
        );
        let mut sequences = Vec::new();
        let mut skips = Vec::new();
        let mut retained = Vec::new();
        loop {
            let mut event = pls_udp_event::default();
            let mut owner = ptr::null();
            let status = pls_udp_follow_next_view(follow, 1000, &mut event, &mut owner, &mut error);
            if status == 2 {
                break;
            }
            assert_eq!(status, 1);
            match event.kind {
                1 => {
                    sequences.push(event.seq);
                    assert_eq!(event.time, timestamp);
                    assert!(event.payload.data.is_null());
                    assert_eq!(event.payload.len, 0);
                    assert_eq!(
                        unsafe { crate::abi_views::pls_message_seq(owner) },
                        event.seq
                    );
                    retained.push(owner);
                }
                2 => {
                    assert!(owner.is_null());
                    skips.push((event.first, event.last, event.reason));
                }
                3 => {
                    assert!(owner.is_null());
                    assert_eq!(event.next_seq, base + 13);
                }
                _ => panic!("unexpected UDP event"),
            }
            pls_udp_event_free(&mut event);
        }
        assert!(error.is_null());
        assert_eq!(sequences, [base + 10, base + 12, base + 11, base + 12]);
        assert_eq!(skips, [(base + 11, base + 11, 3)]);
        pls_udp_follow_free(follow);
        pls_udp_pool_free(pool);
        pls_udp_client_free(client);
        worker.join().unwrap();
        for owner in retained {
            let mut message = pls_buf::default();
            let result =
                unsafe { crate::abi_views::pls_message_to_json(owner, &mut message, &mut error) };
            assert_eq!(result, 0);
            let decoded = parse_buf(&message);
            assert_eq!(decoded["seq"], unsafe {
                crate::abi_views::pls_message_seq(owner)
            });
            assert_eq!(decoded["data"]["value"], 17);
            assert_eq!(decoded["meta"]["tags"], serde_json::json!(["tag"]));
            pls_buf_free(&mut message);
            assert_eq!(
                unsafe { crate::abi_views::pls_message_time(owner) },
                timestamp
            );
            unsafe {
                crate::abi_views::pls_message_release(owner);
            }
        }
    }

    fn take_error(err: *mut pls_error) -> (i32, String, Option<String>, Option<u64>, Option<u64>) {
        assert!(!err.is_null(), "expected error");
        let owned = unsafe { &*err };
        let message = unsafe { CStr::from_ptr(owned.message) }
            .to_str()
            .unwrap_or("")
            .to_string();
        let path = if owned.path.is_null() {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(owned.path) }
                    .to_str()
                    .unwrap_or("")
                    .to_string(),
            )
        };
        let seq = if owned.has_seq != 0 {
            Some(owned.seq)
        } else {
            None
        };
        let offset = if owned.has_offset != 0 {
            Some(owned.offset)
        } else {
            None
        };
        let kind = owned.kind;
        pls_error_free(err);
        (kind, message, path, seq, offset)
    }

    #[test]
    fn numeric_receipts_preserve_output_and_sequence_on_rejected_input() {
        let dir = tempfile::tempdir().unwrap();
        let mut owner = pls_pool {
            pool: Pool::create(dir.path().join("identities"), PoolOptions::new(64 * 1024))
                .unwrap()
                .into(),
        };
        let pool = &mut owner as *mut pls_pool;
        let mut error = ptr::null_mut();
        let mut identity = pls_feed_receipt {
            seq: 999,
            time: 888,
        };
        let json = br#"{"x":1}"#;
        let options = |durability| pls_feed_options {
            struct_size: std::mem::size_of::<pls_feed_options>() as u32,
            durability,
            tags: ptr::null(),
            tags_len: 0,
        };
        for (input, durability) in [(b"bad".as_slice(), 0), (json.as_slice(), 42)] {
            assert_ne!(
                pls_pool_feed_json(
                    pool,
                    input.as_ptr(),
                    input.len(),
                    &options(durability),
                    &mut identity,
                    &mut error
                ),
                0
            );
            assert_eq!((identity.seq, identity.time), (999, 888));
            pls_error_free(error);
            error = ptr::null_mut();
        }
        let token = "9".repeat(512);
        let input = format!(r#"{{"a/b":[{token}]}}"#);
        assert_ne!(
            pls_pool_feed_json(
                pool,
                input.as_ptr(),
                input.len(),
                ptr::null(),
                &mut identity,
                &mut error,
            ),
            0
        );
        let (kind, message, ..) = take_error(error);
        assert_eq!(kind, 2);
        assert!(message.contains(&token), "{message}");
        assert!(message.contains("/data/a~1b/0"), "{message}");
        assert_eq!((identity.seq, identity.time), (999, 888));
        error = ptr::null_mut();
        assert_eq!(
            pls_pool_feed_json(
                pool,
                json.as_ptr(),
                json.len(),
                &options(1),
                &mut identity,
                &mut error
            ),
            0
        );
        assert_eq!(identity.seq, 1);
        let PoolHandle::Local(storage) = &owner.pool else {
            unreachable!()
        };
        let frame = storage.get(1).unwrap();
        assert_eq!(identity.time, frame.time);
        assert!(identity.time > (1_u64 << 53));
        assert_eq!(
            pls_pool_feed_json(
                pool,
                json.as_ptr(),
                json.len(),
                &options(0),
                ptr::null_mut(),
                &mut error
            ),
            0
        );
    }

    #[test]
    fn abi_json_feed_returns_stored_value_and_accepts_unaligned_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut owner = pls_pool {
            pool: Pool::create(dir.path().join("feed"), PoolOptions::new(65536))
                .unwrap()
                .into(),
        };
        let pool = &mut owner as *mut pls_pool;
        let mut error = ptr::null_mut();
        let mut out = pls_buf {
            data: ptr::null_mut(),
            len: 0,
        };
        let json = br#"{"n":9223372036854775807}"#;
        assert_eq!(
            pls_pool_feed_json_message(
                pool,
                json.as_ptr(),
                json.len(),
                ptr::null(),
                &mut out,
                &mut error
            ),
            0
        );
        let receipt = parse_buf(&out);
        pls_buf_free(&mut out);

        let PoolHandle::Local(storage) = &owner.pool else {
            unreachable!()
        };
        let frame = storage.get(1).unwrap();
        let stored: serde_json::Value =
            serde_json::from_slice(&crate::api::message_json_from_frame(&frame).unwrap()).unwrap();
        assert_eq!(receipt, stored);

        let mut prefixed = vec![0u32; (json.len() + 1).div_ceil(4)];
        let unaligned = unsafe { prefixed.as_mut_ptr().cast::<u8>().add(1) };
        unsafe {
            ptr::copy_nonoverlapping(json.as_ptr(), unaligned, json.len());
        }
        let mut identity = pls_feed_receipt { seq: 0, time: 0 };
        assert_eq!(
            pls_pool_feed_json(
                pool,
                unaligned,
                json.len(),
                ptr::null(),
                &mut identity,
                &mut error
            ),
            0
        );
        assert_eq!(identity.seq, 2);
        assert!(error.is_null());
    }

    #[test]
    fn abi_smoke_append_and_get() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pool_dir = temp.path().join("pools");
        std::fs::create_dir_all(&pool_dir).expect("mkdir");

        let pool_dir_c = CString::new(pool_dir.to_string_lossy().as_ref()).expect("cstr");
        let mut client: *mut pls_client = std::ptr::null_mut();
        let mut err: *mut pls_error = std::ptr::null_mut();
        let rc = pls_client_new(pool_dir_c.as_ptr(), &mut client, &mut err);
        assert_eq!(rc, 0, "client_new failed");
        assert!(!client.is_null());

        let pool_name = CString::new("abi-pool").expect("cstr");
        let mut pool: *mut pls_pool = std::ptr::null_mut();
        let rc = pls_pool_create(client, pool_name.as_ptr(), 1024 * 1024, &mut pool, &mut err);
        assert_eq!(rc, 0, "pool_create failed");
        assert!(!pool.is_null());

        let payload = CString::new(r#"{"x":1}"#).expect("payload");
        let tags = [batches::ViewStreamText {
            data: b"tag".as_ptr(),
            len: 3,
        }];
        let mut out = pls_buf {
            data: std::ptr::null_mut(),
            len: 0,
        };
        let rc = pls_pool_feed_json_message(
            pool,
            payload.as_bytes().as_ptr(),
            payload.as_bytes().len(),
            &pls_feed_options {
                struct_size: std::mem::size_of::<pls_feed_options>() as u32,
                durability: 0,
                tags: tags.as_ptr(),
                tags_len: tags.len(),
            },
            &mut out,
            &mut err,
        );
        assert_eq!(rc, 0, "append failed");
        let message = parse_buf(&out);
        pls_buf_free(&mut out);
        assert_eq!(message.get("data").unwrap()["x"], 1);

        let mut out = pls_buf {
            data: std::ptr::null_mut(),
            len: 0,
        };
        let mut stream = ptr::null_mut();
        assert_eq!(pls_pool_fetch(pool, ptr::null(), &mut stream, &mut err), 0);
        assert_eq!(pls_stream_next_wait(stream, 0, &mut out, &mut err), 1);
        pls_reader_free(stream);
        let message = parse_buf(&out);
        pls_buf_free(&mut out);
        assert_eq!(message.get("seq").and_then(|v| v.as_u64()), Some(1));

        pls_pool_free(pool);
        pls_client_free(client);
        if !err.is_null() {
            pls_error_free(err);
        }
    }

    #[test]
    fn abi_errors_report_usage_on_null_pointers() {
        let mut err: *mut pls_error = std::ptr::null_mut();
        let rc = pls_client_new(std::ptr::null(), std::ptr::null_mut(), &mut err);
        assert_eq!(rc, -1);
        let (kind, message, _path, _seq, _offset) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::Usage));
        assert_eq!(message, "out_client is null");
    }

    #[test]
    fn abi_pool_reference_path_matrix() {
        let mut err = std::ptr::null_mut();
        for raw in [
            "./bare.plasmite",
            "./space 東京.plasmite",
            "/tmp/pool.plasmite",
        ] {
            let input = CString::new(raw).unwrap();
            assert_eq!(
                parse_pool_ref(input.as_ptr(), &mut err).unwrap(),
                PoolRef::path(raw)
            );
        }
        let raw = "bare.plasmite";
        let input = CString::new(raw).unwrap();
        assert_eq!(
            parse_pool_ref(input.as_ptr(), &mut err).unwrap(),
            PoolRef::name(raw)
        );
        #[cfg(unix)]
        {
            let input = CString::new(r"literal\name").unwrap();
            assert_eq!(
                parse_pool_ref(input.as_ptr(), &mut err).unwrap(),
                PoolRef::name(r"literal\name")
            );
        }
        #[cfg(windows)]
        {
            for raw in [
                r"C:\data\space 東京.plasmite",
                r"\\server\share\pool.plasmite",
                r".\bare.plasmite",
                r"relative\pool.plasmite",
            ] {
                let input = CString::new(raw).unwrap();
                assert_eq!(
                    parse_pool_ref(input.as_ptr(), &mut err).unwrap(),
                    PoolRef::path(raw)
                );
            }
            let input = CString::new(r"C:relative\pool.plasmite").unwrap();
            assert!(parse_pool_ref(input.as_ptr(), &mut err).is_err());
            take_error(err);
        }
    }

    #[test]
    fn abi_errors_report_invalid_pool_ref() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pool_dir = temp.path().join("pools");
        std::fs::create_dir_all(&pool_dir).expect("mkdir");
        let pool_dir_c = CString::new(pool_dir.to_string_lossy().as_ref()).expect("cstr");

        let mut client: *mut pls_client = std::ptr::null_mut();
        let mut err: *mut pls_error = std::ptr::null_mut();
        let rc = pls_client_new(pool_dir_c.as_ptr(), &mut client, &mut err);
        assert_eq!(rc, 0, "client_new failed");

        let mut pool: *mut pls_pool = std::ptr::null_mut();
        let rc = pls_pool_open(client, std::ptr::null(), ptr::null(), &mut pool, &mut err);
        assert_eq!(rc, -1);
        let (kind, message, _path, _seq, _offset) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::Usage));
        assert_eq!(message, "pool_ref is null");

        let remote = CString::new("http://example.com/pool").expect("cstr");
        let rc = pls_pool_open(client, remote.as_ptr(), ptr::null(), &mut pool, &mut err);
        assert_eq!(rc, -1);
        let (kind, message, _path, _seq, _offset) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::Usage));
        assert_eq!(message, "remote HTTP is allowed only for the local machine");

        pls_client_free(client);
    }

    #[test]
    fn abi_errors_include_path_for_missing_pool() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pool_dir = temp.path().join("pools");
        std::fs::create_dir_all(&pool_dir).expect("mkdir");
        let pool_dir_c = CString::new(pool_dir.to_string_lossy().as_ref()).expect("cstr");

        let mut client: *mut pls_client = std::ptr::null_mut();
        let mut err: *mut pls_error = std::ptr::null_mut();
        let rc = pls_client_new(pool_dir_c.as_ptr(), &mut client, &mut err);
        assert_eq!(rc, 0, "client_new failed");

        let pool_name = CString::new("missing").expect("cstr");
        let mut pool: *mut pls_pool = std::ptr::null_mut();
        let rc = pls_pool_open(client, pool_name.as_ptr(), ptr::null(), &mut pool, &mut err);
        assert_eq!(rc, -1);
        let (kind, _message, path, _seq, _offset) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::NotFound));
        let path = path.expect("path");
        assert!(path.ends_with("missing.plasmite"));

        pls_client_free(client);
    }

    #[test]
    fn abi_errors_report_invalid_json() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pool_dir = temp.path().join("pools");
        std::fs::create_dir_all(&pool_dir).expect("mkdir");
        let pool_dir_c = CString::new(pool_dir.to_string_lossy().as_ref()).expect("cstr");

        let mut client: *mut pls_client = std::ptr::null_mut();
        let mut err: *mut pls_error = std::ptr::null_mut();
        let rc = pls_client_new(pool_dir_c.as_ptr(), &mut client, &mut err);
        assert_eq!(rc, 0, "client_new failed");

        let pool_name = CString::new("json").expect("cstr");
        let mut pool: *mut pls_pool = std::ptr::null_mut();
        let rc = pls_pool_create(client, pool_name.as_ptr(), 1024 * 1024, &mut pool, &mut err);
        assert_eq!(rc, 0, "pool_create failed");

        let mut out = pls_buf {
            data: std::ptr::null_mut(),
            len: 0,
        };
        let rc = pls_pool_feed_json_message(
            pool,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut out,
            &mut err,
        );
        assert_eq!(rc, -1);
        let (kind, message, _path, _seq, _offset) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::Usage));
        assert_eq!(message, "json_bytes is null");

        let invalid = br#"{"reading":{"id":-9223372036854775809}}"#;
        err = ptr::null_mut();
        let mut receipt = pls_feed_receipt { seq: 0, time: 0 };
        assert_eq!(
            pls_pool_feed_json(
                pool,
                invalid.as_ptr(),
                invalid.len(),
                ptr::null(),
                &mut receipt,
                &mut err,
            ),
            -1
        );
        let (kind, message, _, _, _) = take_error(err);
        assert_eq!(kind, error_kind_code(ErrorKind::Usage));
        assert!(message.contains("integer -9223372036854775809 at /data/reading/id"));
        assert_eq!(receipt.seq, 0);

        err = ptr::null_mut();
        let valid = br#"{"reading":{"min":-9223372036854775808,"max":9223372036854775807}}"#;
        assert_eq!(
            pls_pool_feed_json(
                pool,
                valid.as_ptr(),
                valid.len(),
                ptr::null(),
                &mut receipt,
                &mut err,
            ),
            0
        );
        assert_eq!(receipt.seq, 1);
        pls_pool_free(pool);
        pls_client_free(client);
    }
}

#[path = "abi_batches.rs"]
pub(crate) mod batches;
