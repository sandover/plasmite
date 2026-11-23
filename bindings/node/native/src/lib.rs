/*
Purpose: Provide a Node N-API binding over the libplasmite C ABI.
Key Exports: Client, Pool, Stream, Durability, ErrorKind.
Role: Official Node/TypeScript binding that mirrors the v0 API contract.
Invariants: Calls into C ABI only; JSON bytes in/out; explicit Close methods.
Invariants: Errors carry stable kinds and context as own JavaScript properties.
Notes: The addon links against libplasmite and does not re-implement internals.
*/

use libc::{c_char, c_int};
use napi::bindgen_prelude::{AsyncTask, BigInt, Buffer, Either, Status};
use napi::{Env, Error, JsBuffer, NapiValue, Result, Task};
use napi_derive::napi;
use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::Arc;
mod completion;
mod input;
mod views;
mod waits;
pub use views::native_view_from_bytes;

#[repr(C)]
struct plsm_client_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_pool_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_stream_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_lite3_stream_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_udp_client_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_udp_pool_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_udp_follow_t {
    _private: [u8; 0],
}

#[repr(C)]
struct plsm_buf_t {
    data: *mut u8,
    len: usize,
}

#[repr(C)]
#[derive(Default)]
struct plsm_feed_receipt_t {
    seq: u64,
    time: u64,
}

#[repr(C)]
struct plsm_udp_event_t {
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
    payload: plsm_buf_t,
}

#[repr(C)]
struct plsm_lite3_frame_t {
    seq: u64,
    time: u64,
    flags: u32,
    payload: plsm_buf_t,
}

#[repr(C)]
struct plsm_error_t {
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

#[repr(C)]
struct plsm_read_options_t {
    struct_size: u32,
    start_kind: u32,
    start_value: u64,
    tags: *const TextSpan,
    tags_len: usize,
}

#[repr(C)]
struct plsm_feed_options_t {
    struct_size: u32,
    durability: u32,
    tags: *const TextSpan,
    tags_len: usize,
}

#[repr(C)]
struct TextSpan {
    data: *const u8,
    len: usize,
}

fn text_spans(tags: &[String]) -> Vec<TextSpan> {
    tags.iter()
        .map(|tag| TextSpan {
            data: tag.as_ptr(),
            len: tag.len(),
        })
        .collect()
}

#[napi_derive::module_exports]
fn check_plasmite_abi(_exports: napi::JsObject) -> napi::Result<()> {
    let major = unsafe { plsm_abi_major() };
    if major != 2 {
        return Err(napi::Error::from_reason(format!(
            "Plasmite ABI major mismatch: expected 2, found {major}"
        )));
    }
    Ok(())
}

#[cfg_attr(windows, link(name = "plasmite2", kind = "raw-dylib"))]
unsafe extern "C" {
    fn plsm_abi_major() -> u32;
    #[link_name = "plsm_internal_view_stream_next"]
    fn plsm_view_stream_next(
        stream: *mut plsm_stream_t,
        timeout: u64,
        max_count: usize,
        max_bytes: usize,
        out: *mut *const views::Owner,
        count: *mut usize,
        error: *mut *mut plsm_error_t,
    ) -> i32;
    fn plsm_udp_follow_next_view(
        follow: *mut plsm_udp_follow_t,
        timeout: u64,
        event: *mut plsm_udp_event_t,
        owner: *mut *const views::Owner,
        error: *mut *mut plsm_error_t,
    ) -> i32;

    fn plsm_client_new(
        pool_dir: *const c_char,
        out_client: *mut *mut plsm_client_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_client_free(client: *mut plsm_client_t);

    fn plsm_pool_create(
        client: *mut plsm_client_t,
        pool_ref: *const c_char,
        size_bytes: u64,
        out_pool: *mut *mut plsm_pool_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_create_described(
        client: *mut plsm_client_t,
        pool_ref: *const c_char,
        size_bytes: u64,
        description: *const u8,
        description_len: usize,
        out_pool: *mut *mut plsm_pool_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_feed(
        pool: *mut plsm_pool_t,
        kind: u32,
        input: *const std::ffi::c_void,
        len: usize,
        options: *const plsm_feed_options_t,
        out: *mut *const views::Owner,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_set_description(
        pool: *mut plsm_pool_t,
        description: *const u8,
        description_len: usize,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_open_with_source(
        client: *mut plsm_client_t,
        pool_ref: *const c_char,
        create: u32,
        source: *const c_char,
        out_pool: *mut *mut plsm_pool_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_list(
        client: *mut plsm_client_t,
        out: *mut plsm_buf_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_info(
        pool: *mut plsm_pool_t,
        out: *mut plsm_buf_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_delete(
        client: *mut plsm_client_t,
        pool_ref: *const c_char,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_pool_feed_json"]
    fn plsm_pool_feed_json(
        pool: *mut plsm_pool_t,
        json: *const u8,
        len: usize,
        options: *const plsm_feed_options_t,
        out: *mut plsm_buf_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_follow(
        pool: *mut plsm_pool_t,
        options: *const plsm_read_options_t,
        out: *mut *mut plsm_stream_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_fetch(
        pool: *mut plsm_pool_t,
        options: *const plsm_read_options_t,
        out: *mut *mut plsm_stream_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_pool_follow_lite3"]
    fn plsm_pool_follow_lite3(
        pool: *mut plsm_pool_t,
        options: *const plsm_read_options_t,
        out: *mut *mut plsm_lite3_stream_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_pool_fetch_lite3"]
    fn plsm_pool_fetch_lite3(
        pool: *mut plsm_pool_t,
        options: *const plsm_read_options_t,
        out: *mut *mut plsm_lite3_stream_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_pool_free(pool: *mut plsm_pool_t);

    #[link_name = "plsm_internal_pool_feed_lite3"]
    fn plsm_pool_feed_lite3(
        pool: *mut plsm_pool_t,
        payload: *const u8,
        len: usize,
        options: *const plsm_feed_options_t,
        out: *mut plsm_buf_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_pool_feed_json_receipt"]
    fn plsm_pool_feed_json_receipt(
        pool: *mut plsm_pool_t,
        bytes: *const u8,
        len: usize,
        options: *const plsm_feed_options_t,
        out: *mut plsm_feed_receipt_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_pool_feed_lite3_receipt"]
    fn plsm_pool_feed_lite3_receipt(
        pool: *mut plsm_pool_t,
        bytes: *const u8,
        len: usize,
        options: *const plsm_feed_options_t,
        out: *mut plsm_feed_receipt_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;

    #[link_name = "plsm_internal_stream_next_wait"]
    fn plsm_stream_next_wait(
        stream: *mut plsm_stream_t,
        timeout_ms: u64,
        out: *mut plsm_buf_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_lite3_stream_next_wait"]
    fn plsm_lite3_stream_next_wait(
        stream: *mut plsm_lite3_stream_t,
        timeout_ms: u64,
        out: *mut plsm_lite3_frame_t,
        err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_stream_cancel(stream: *mut plsm_stream_t);
    #[link_name = "plsm_internal_lite3_stream_cancel"]
    fn plsm_lite3_stream_cancel(stream: *mut plsm_lite3_stream_t);
    fn plsm_stream_free(stream: *mut plsm_stream_t);
    #[link_name = "plsm_internal_lite3_stream_free"]
    fn plsm_lite3_stream_free(stream: *mut plsm_lite3_stream_t);

    fn plsm_buf_free(buf: *mut plsm_buf_t);
    fn plsm_error_free(err: *mut plsm_error_t);

    fn plsm_udp_client_new(
        endpoint: *const c_char,
        out_client: *mut *mut plsm_udp_client_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_udp_client_free(client: *mut plsm_udp_client_t);
    fn plsm_udp_client_open_pool(
        client: *mut plsm_udp_client_t,
        pool_name: *const c_char,
        out_pool: *mut *mut plsm_udp_pool_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_udp_pool_free(pool: *mut plsm_udp_pool_t);
    #[link_name = "plsm_internal_udp_pool_feed_lite3"]
    fn plsm_udp_pool_feed_lite3(
        pool: *mut plsm_udp_pool_t,
        payload: *const u8,
        payload_len: usize,
        options: *const plsm_feed_options_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_udp_pool_read"]
    fn plsm_udp_pool_read(
        pool: *mut plsm_udp_pool_t,
        options: *const plsm_read_options_t,
        live: u32,
        views: u32,
        out: *mut *mut plsm_udp_follow_t,
        error: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_udp_pool_feed_json"]
    fn plsm_udp_pool_feed_json(
        pool: *mut plsm_udp_pool_t,
        bytes: *const u8,
        len: usize,
        options: *const plsm_feed_options_t,
        error: *mut *mut plsm_error_t,
    ) -> c_int;
    #[link_name = "plsm_internal_udp_follow_next"]
    fn plsm_udp_follow_next(
        follow: *mut plsm_udp_follow_t,
        timeout_ms: u64,
        out_event: *mut plsm_udp_event_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
    fn plsm_udp_follow_cancel(follow: *mut plsm_udp_follow_t);
    fn plsm_udp_follow_close(follow: *mut plsm_udp_follow_t);
    fn plsm_udp_event_free(event: *mut plsm_udp_event_t);
    #[link_name = "plsm_internal_udp_event_message"]
    fn plsm_udp_event_message(
        event: *const plsm_udp_event_t,
        out_message: *mut plsm_buf_t,
        out_err: *mut *mut plsm_error_t,
    ) -> c_int;
}

#[napi]
#[derive(Debug, PartialEq, Eq)]
pub enum Durability {
    Fast = 0,
    Flush = 1,
}

#[napi]
#[derive(Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Internal = 1,
    Usage = 2,
    NotFound = 3,
    AlreadyExists = 4,
    Busy = 5,
    Permission = 6,
    Corrupt = 7,
    Io = 8,
    RetentionGap = 9,
}

#[napi]
pub struct Client {
    handle: Option<Arc<ClientHandle>>,
}

struct ClientHandle(*mut plsm_client_t);
// The C client borrows an immutable directory and retains no call inputs.
unsafe impl Send for ClientHandle {}
unsafe impl Sync for ClientHandle {}

impl Drop for ClientHandle {
    fn drop(&mut self) {
        unsafe { plsm_client_free(self.0) };
    }
}

impl Client {
    fn pointer(&self) -> *mut plsm_client_t {
        self.handle
            .as_ref()
            .map_or(ptr::null_mut(), |handle| handle.0)
    }
}

#[napi]
impl Client {
    #[napi(constructor)]
    pub fn new(env: Env, pool_dir: String) -> Result<Self> {
        let pool_dir = CString::new(pool_dir)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_dir contains NUL"))?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let rc = unsafe { plsm_client_new(pool_dir.as_ptr(), &mut out, &mut err) };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(Self {
            handle: Some(Arc::new(ClientHandle(out))),
        })
    }

    #[napi]
    pub fn create_pool(
        &self,
        env: Env,
        pool_ref: String,
        size_bytes: Either<u32, BigInt>,
        description: Option<Buffer>,
    ) -> Result<Pool> {
        let pool_ref = CString::new(pool_ref)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_ref contains NUL"))?;
        let size_bytes = to_u64(size_bytes, "size_bytes")?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let rc = unsafe {
            match description {
                Some(description) => plsm_pool_create_described(
                    self.pointer(),
                    pool_ref.as_ptr(),
                    size_bytes,
                    description.as_ptr(),
                    description.len(),
                    &mut out,
                    &mut err,
                ),
                None => plsm_pool_create(
                    self.pointer(),
                    pool_ref.as_ptr(),
                    size_bytes,
                    &mut out,
                    &mut err,
                ),
            }
        };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(Pool {
            handle: Some(Arc::new(PoolHandle {
                ptr: out,
                operation: std::sync::Mutex::new(()),
            })),
        })
    }

    #[napi]
    pub fn open_pool(
        &self,
        env: Env,
        pool_ref: String,
        create: Option<bool>,
        source: Option<String>,
    ) -> Result<AsyncTask<OpenPoolTask>> {
        let handle = self
            .handle
            .as_ref()
            .cloned()
            .ok_or_else(|| pool_error(env, "Usage", "client is closed"))?;
        let pool_ref = CString::new(pool_ref)
            .map_err(|_| pool_error(env, "Usage", "pool reference contains NUL"))?;
        let source = source
            .map(CString::new)
            .transpose()
            .map_err(|_| pool_error(env, "Usage", "source contains NUL"))?;
        Ok(AsyncTask::new(OpenPoolTask {
            handle,
            pool_ref,
            source,
            create: create.unwrap_or(false),
        }))
    }

    #[napi]
    pub fn list_pools_json(&self, env: Env) -> Result<Buffer> {
        let mut out = plsm_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        if unsafe { plsm_pool_list(self.pointer(), &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(copy_json_buf(out))
    }

    #[napi]
    pub fn delete_pool(&self, env: Env, pool_ref: String) -> Result<()> {
        let pool_ref = CString::new(pool_ref)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_ref contains NUL"))?;
        let mut err = ptr::null_mut();
        if unsafe { plsm_pool_delete(self.pointer(), pool_ref.as_ptr(), &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(())
    }

    #[napi]
    pub fn close(&mut self) {
        self.handle = None;
    }
}

pub struct OpenPoolTask {
    handle: Arc<ClientHandle>,
    pool_ref: CString,
    source: Option<CString>,
    create: bool,
}

impl Task for OpenPoolTask {
    type Output = std::result::Result<Pool, FeedFailure>;
    type JsValue = Pool;

    fn compute(&mut self) -> Result<Self::Output> {
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let status = unsafe {
            plsm_pool_open_with_source(
                self.handle.0,
                self.pool_ref.as_ptr(),
                u32::from(self.create),
                self.source
                    .as_ref()
                    .map_or(ptr::null(), |source| source.as_ptr()),
                &mut out,
                &mut err,
            )
        };
        Ok(if status == 0 {
            Ok(Pool {
                handle: Some(Arc::new(PoolHandle {
                    ptr: out,
                    operation: std::sync::Mutex::new(()),
                })),
            })
        } else {
            Err(FeedFailure(err as usize))
        })
    }

    fn resolve(&mut self, env: Env, output: Self::Output) -> Result<Pool> {
        match output {
            Ok(pool) => Ok(pool),
            Err(error) => Err(error.into_error(env)?),
        }
    }
}

#[napi]
pub struct Pool {
    handle: Option<Arc<PoolHandle>>,
}
struct PoolHandle {
    ptr: *mut plsm_pool_t,
    operation: std::sync::Mutex<()>,
}
// The mutex serializes every C pool call; the last Arc follows in-flight jobs.
unsafe impl Send for PoolHandle {}
unsafe impl Sync for PoolHandle {}
impl Drop for PoolHandle {
    fn drop(&mut self) {
        unsafe { plsm_pool_free(self.ptr) }
    }
}
fn pool_error(env: Env, kind: &str, message: &str) -> Error {
    let result = (|| -> Result<Error> {
        let mut error = env.create_error(Error::from_reason(message))?;
        error.set_named_property("kind", kind)?;
        Ok(Error::from(error.into_unknown()))
    })();
    result.unwrap_or_else(|error| error)
}

impl Pool {
    fn operation(&self, env: Env) -> Result<std::sync::MutexGuard<'_, ()>> {
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?;
        match handle.operation.try_lock() {
            Ok(guard) => Ok(guard),
            Err(_) => Err(pool_error(
                env,
                "Busy",
                "pool has an active asynchronous operation",
            )),
        }
    }
}

#[napi(object)]
pub struct FeedReceipt {
    pub seq: BigInt,
    pub time: BigInt,
}

impl From<plsm_feed_receipt_t> for FeedReceipt {
    fn from(identity: plsm_feed_receipt_t) -> Self {
        Self {
            seq: BigInt::from(identity.seq),
            time: BigInt::from(identity.time),
        }
    }
}

#[napi(object)]
pub struct Lite3Frame {
    pub seq: BigInt,
    pub time: BigInt,
    pub flags: u32,
    pub payload: JsBuffer,
}

#[napi]
impl Pool {
    #[napi]
    pub fn prepare_append(
        &self,
        env: Env,
        durability: Durability,
    ) -> Result<input::NativeAppendTarget> {
        let handle = self
            .handle
            .as_ref()
            .cloned()
            .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?;
        Ok(input::NativeAppendTarget::new(handle, durability as u32))
    }

    #[napi]
    pub fn info_json(&self, env: Env) -> Result<Buffer> {
        let _operation = self.operation(env)?;
        let mut out = plsm_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        let pool = self.handle.as_ref().expect("open pool").ptr;
        if unsafe { plsm_pool_info(pool, &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(copy_json_buf(out))
    }

    #[napi]
    pub fn set_description(&self, env: Env, description: Buffer) -> Result<()> {
        let _operation = self.operation(env)?;
        let pool = self.handle.as_ref().expect("open pool").ptr;
        let mut error = ptr::null_mut();
        if unsafe {
            plsm_pool_set_description(pool, description.as_ptr(), description.len(), &mut error)
        } != 0
        {
            return Err(take_error(env, error)?);
        }
        Ok(())
    }

    #[napi]
    pub fn feed_json(
        &self,
        env: Env,
        payload: Buffer,
        tags: Vec<String>,
        durability: Durability,
    ) -> Result<AsyncTask<MessageFeedTask>> {
        Ok(AsyncTask::new(MessageFeedTask(EncodedFeed {
            handle: self
                .handle
                .as_ref()
                .cloned()
                .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?,
            payload: payload.to_vec(),
            tags: tags,
            durability,
            lite3: false,
        })))
    }

    #[napi]
    pub fn open_read(
        &self,
        env: Env,
        finite: bool,
        kind: u32,
        value: BigInt,
        tags: Vec<String>,
        view: Option<bool>,
    ) -> Result<Stream> {
        let _operation = self.operation(env)?;
        let c_tags = text_spans(&tags);
        let options = plsm_read_options_t {
            struct_size: std::mem::size_of::<plsm_read_options_t>() as u32,
            start_kind: kind,
            start_value: to_u64(Either::B(value), "read start")?,
            tags: c_tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let view = view.unwrap_or(false);
        let open = if finite {
            plsm_pool_fetch
        } else {
            plsm_pool_follow
        };
        let pool = self.handle.as_ref().expect("open pool").ptr;
        if unsafe { open(pool, &options, &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        let pointer = if view {
            StreamPointer::View(out)
        } else {
            StreamPointer::Json(out)
        };
        Ok(Stream {
            state: stream_state(pointer),
        })
    }

    #[napi]
    pub fn open_lite3_read(
        &self,
        env: Env,
        finite: bool,
        kind: u32,
        value: BigInt,
        tags: Vec<String>,
    ) -> Result<Lite3Stream> {
        let _operation = self.operation(env)?;
        let spans = text_spans(&tags);
        let options = plsm_read_options_t {
            struct_size: std::mem::size_of::<plsm_read_options_t>() as u32,
            start_kind: kind,
            start_value: to_u64(Either::B(value), "read start")?,
            tags: spans.as_ptr(),
            tags_len: spans.len(),
        };
        let mut out = ptr::null_mut();
        let mut error = ptr::null_mut();
        let open = if finite {
            plsm_pool_fetch_lite3
        } else {
            plsm_pool_follow_lite3
        };
        let pool = self.handle.as_ref().expect("open pool").ptr;
        if unsafe { open(pool, &options, &mut out, &mut error) } != 0 {
            return Err(take_error(env, error)?);
        }
        Ok(Lite3Stream {
            state: stream_state(StreamPointer::Lite3(out)),
        })
    }

    #[napi]
    pub fn feed_lite3(
        &self,
        env: Env,
        payload: Buffer,
        durability: Durability,
    ) -> Result<AsyncTask<MessageFeedTask>> {
        Ok(AsyncTask::new(MessageFeedTask(EncodedFeed {
            handle: self
                .handle
                .as_ref()
                .cloned()
                .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?,
            payload: payload.to_vec(),
            tags: Vec::new(),
            durability,
            lite3: true,
        })))
    }

    #[napi]
    pub fn feed_json_receipt(
        &self,
        env: Env,
        payload: Buffer,
        tags: Vec<String>,
        durability: Durability,
    ) -> Result<AsyncTask<ReceiptFeedTask>> {
        Ok(AsyncTask::new(ReceiptFeedTask(EncodedFeed {
            handle: self
                .handle
                .as_ref()
                .cloned()
                .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?,
            payload: payload.to_vec(),
            tags: tags,
            durability,
            lite3: false,
        })))
    }

    #[napi]
    pub fn feed_lite3_receipt(
        &self,
        env: Env,
        payload: Buffer,
        durability: Durability,
    ) -> Result<AsyncTask<ReceiptFeedTask>> {
        Ok(AsyncTask::new(ReceiptFeedTask(EncodedFeed {
            handle: self
                .handle
                .as_ref()
                .cloned()
                .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?,
            payload: payload.to_vec(),
            tags: Vec::new(),
            durability,
            lite3: true,
        })))
    }

    #[napi]
    pub fn get_view(&self, env: Env, seq: Either<u32, BigInt>) -> Result<AsyncTask<GetViewTask>> {
        Ok(AsyncTask::new(GetViewTask {
            handle: self
                .handle
                .as_ref()
                .cloned()
                .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?,
            seq: to_u64(seq, "seq")?,
        }))
    }
    #[napi]
    pub fn close(&mut self) {
        self.handle.take();
    }
}

struct EncodedFeed {
    handle: Arc<PoolHandle>,
    payload: Vec<u8>,
    tags: Vec<String>,
    durability: Durability,
    lite3: bool,
}

pub struct FeedFailure(usize);
impl Drop for FeedFailure {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { plsm_error_free(self.0 as *mut plsm_error_t) };
        }
    }
}
impl FeedFailure {
    fn into_error(mut self, env: Env) -> Result<Error> {
        let ptr = std::mem::replace(&mut self.0, 0) as *mut plsm_error_t;
        take_error(env, ptr)
    }
}

type FeedCall<T> = unsafe extern "C" fn(
    *mut plsm_pool_t,
    *const u8,
    usize,
    *const plsm_feed_options_t,
    *mut T,
    *mut *mut plsm_error_t,
) -> c_int;

impl EncodedFeed {
    fn run<T>(
        &self,
        mut out: T,
        json: FeedCall<T>,
        lite3: FeedCall<T>,
    ) -> Result<std::result::Result<T, FeedFailure>> {
        let _operation = self
            .handle
            .operation
            .lock()
            .map_err(|_| Error::from_reason("pool operation lock poisoned"))?;
        let tags = text_spans(&self.tags);
        let options = plsm_feed_options_t {
            struct_size: std::mem::size_of::<plsm_feed_options_t>() as u32,
            durability: self.durability as u32,
            tags: tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut error = ptr::null_mut();
        let feed = if self.lite3 { lite3 } else { json };
        let status = unsafe {
            feed(
                self.handle.ptr,
                self.payload.as_ptr(),
                self.payload.len(),
                &options,
                &mut out,
                &mut error,
            )
        };
        Ok(if status == 0 {
            Ok(out)
        } else {
            Err(FeedFailure(error as usize))
        })
    }
}

pub struct MessageFeedTask(EncodedFeed);
impl Task for MessageFeedTask {
    type Output = std::result::Result<Buffer, FeedFailure>;
    type JsValue = Buffer;
    fn compute(&mut self) -> Result<Self::Output> {
        let out = plsm_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        Ok(self
            .0
            .run(out, plsm_pool_feed_json, plsm_pool_feed_lite3)?
            .map(copy_json_buf))
    }
    fn resolve(&mut self, env: Env, out: Self::Output) -> Result<Buffer> {
        match out {
            Ok(out) => Ok(out),
            Err(error) => Err(error.into_error(env)?),
        }
    }
}

pub struct ReceiptFeedTask(EncodedFeed);
impl Task for ReceiptFeedTask {
    type Output = std::result::Result<FeedReceipt, FeedFailure>;
    type JsValue = FeedReceipt;
    fn compute(&mut self) -> Result<Self::Output> {
        Ok(self
            .0
            .run(
                plsm_feed_receipt_t::default(),
                plsm_pool_feed_json_receipt,
                plsm_pool_feed_lite3_receipt,
            )?
            .map(Into::into))
    }
    fn resolve(&mut self, env: Env, out: Self::Output) -> Result<FeedReceipt> {
        match out {
            Ok(out) => Ok(out),
            Err(error) => Err(error.into_error(env)?),
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.close();
    }
}

// C serializes reader state and accepts concurrent cancellation. Each task owns
// an Arc, so closing a JS wrapper cancels work without freeing an active handle.
#[derive(Clone, Copy)]
enum StreamPointer {
    Json(*mut plsm_stream_t),
    Lite3(*mut plsm_lite3_stream_t),
    Udp(*mut plsm_udp_follow_t),
    UdpView(*mut plsm_udp_follow_t),
    View(*mut plsm_stream_t),
}

struct StreamHandle {
    pointer: StreamPointer,
    reading: std::sync::atomic::AtomicBool,
    cancelled: std::sync::atomic::AtomicBool,
    finished: std::sync::atomic::AtomicBool,
    interrupted: std::sync::atomic::AtomicBool,
}

// SAFETY: C streams and UDP follows permit one reader plus concurrent cancel. ReadLease
// enforces the reader rule; the final Arc frees the handle after active work.
unsafe impl Send for StreamHandle {}
unsafe impl Sync for StreamHandle {}

impl StreamHandle {
    fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
        unsafe {
            match self.pointer {
                StreamPointer::Json(ptr) | StreamPointer::View(ptr) => plsm_stream_cancel(ptr),
                StreamPointer::Lite3(ptr) => plsm_lite3_stream_cancel(ptr),
                StreamPointer::Udp(ptr) | StreamPointer::UdpView(ptr) => {
                    plsm_udp_follow_cancel(ptr)
                }
            }
        }
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        unsafe {
            match self.pointer {
                StreamPointer::Json(ptr) | StreamPointer::View(ptr) => plsm_stream_free(ptr),
                StreamPointer::Lite3(ptr) => plsm_lite3_stream_free(ptr),
                StreamPointer::Udp(ptr) | StreamPointer::UdpView(ptr) => plsm_udp_follow_close(ptr),
            }
        }
    }
}

// Node async_hooks can run user code while a Promise/channel is created.
// Keep wrapper mutation behind short locks and hold none across Node-API calls.
struct StreamState {
    handle: Option<Arc<StreamHandle>>,
    channel: Option<Arc<completion::Channel>>,
    worker: Option<waits::Worker>,
}
fn stream_state(pointer: StreamPointer) -> std::sync::Mutex<StreamState> {
    std::sync::Mutex::new(StreamState {
        handle: Some(Arc::new(StreamHandle {
            pointer,
            reading: std::sync::atomic::AtomicBool::new(false),
            cancelled: std::sync::atomic::AtomicBool::new(false),
            finished: std::sync::atomic::AtomicBool::new(false),
            interrupted: std::sync::atomic::AtomicBool::new(false),
        })),
        channel: None,
        worker: None,
    })
}
fn stream_read(state: &std::sync::Mutex<StreamState>) -> Result<ReadLease> {
    ReadLease::new(&state.lock().unwrap().handle)
}
fn close_stream(state: &std::sync::Mutex<StreamState>) {
    let (handle, channel, worker) = {
        let mut state = state.lock().unwrap();
        (
            state.handle.take(),
            state.channel.take(),
            state.worker.take(),
        )
    };
    if let Some(handle) = handle {
        handle.cancel();
    }
    drop(worker);
    drop(channel);
}

struct ReadLease {
    handle: Arc<StreamHandle>,
    active: bool,
}
impl ReadLease {
    fn new(handle: &Option<Arc<StreamHandle>>) -> Result<Self> {
        let handle = handle
            .as_ref()
            .ok_or_else(|| Error::new(Status::GenericFailure, "stream is closed"))?;
        if handle
            .reading
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return Err(Error::new(
                Status::GenericFailure,
                "stream already has an active reader",
            ));
        }
        handle
            .interrupted
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(Self {
            handle: handle.clone(),
            active: true,
        })
    }
}
impl ReadLease {
    fn release(&mut self) {
        if self.active {
            self.handle
                .reading
                .store(false, std::sync::atomic::Ordering::Release);
            self.active = false;
        }
    }
}
impl Drop for ReadLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[napi]
pub struct Stream {
    state: std::sync::Mutex<StreamState>,
}

#[napi]
impl Stream {
    #[napi]
    pub fn next_json(&self, env: Env) -> Result<Option<Buffer>> {
        let read = stream_read(&self.state)?;
        let StreamPointer::Json(ptr) = read.handle.pointer else {
            unreachable!()
        };
        let mut out = plsm_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        match unsafe { plsm_stream_next_wait(ptr, u64::MAX, &mut out, &mut err) } {
            1 => Ok(Some(copy_json_buf(out))),
            2 | 3 => Ok(None),
            _ => Err(take_error(env, err)?),
        }
    }

    #[napi(ts_return_type = "Promise<StreamWait>")]
    pub fn next_json_wait(
        &self,
        env: Env,
        timeout_ms: Either<u32, BigInt>,
    ) -> Result<napi::JsObject> {
        schedule_stream_read(
            env,
            stream_read(&self.state)?,
            to_u64(timeout_ms, "timeout_ms")?,
            &self.state,
        )
    }

    #[napi]
    pub fn cancel(&self) {
        if let Some(handle) = self.state.lock().unwrap().handle.clone() {
            handle.cancel();
        }
    }

    #[napi]
    pub fn close(&self) {
        close_stream(&self.state);
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.close();
    }
}

#[napi]
pub struct Lite3Stream {
    state: std::sync::Mutex<StreamState>,
}

#[napi]
impl Lite3Stream {
    #[napi]
    pub fn next(&self, env: Env) -> Result<Option<Lite3Frame>> {
        let read = stream_read(&self.state)?;
        let StreamPointer::Lite3(ptr) = read.handle.pointer else {
            unreachable!()
        };
        let mut out = empty_lite3_frame();
        let mut err = ptr::null_mut();
        match unsafe { plsm_lite3_stream_next_wait(ptr, u64::MAX, &mut out, &mut err) } {
            1 => take_frame(env, out).map(Some),
            2 | 3 => Ok(None),
            _ => Err(take_error(env, err)?),
        }
    }

    #[napi(ts_return_type = "Promise<StreamWait>")]
    pub fn next_wait(&self, env: Env, timeout_ms: Either<u32, BigInt>) -> Result<napi::JsObject> {
        schedule_stream_read(
            env,
            stream_read(&self.state)?,
            to_u64(timeout_ms, "timeout_ms")?,
            &self.state,
        )
    }

    #[napi]
    pub fn cancel(&self) {
        if let Some(handle) = self.state.lock().unwrap().handle.clone() {
            handle.cancel();
        }
    }

    #[napi]
    pub fn close(&self) {
        close_stream(&self.state);
    }
}
impl Drop for Lite3Stream {
    fn drop(&mut self) {
        self.close();
    }
}

fn empty_lite3_frame() -> plsm_lite3_frame_t {
    plsm_lite3_frame_t {
        seq: 0,
        time: 0,
        flags: 0,
        payload: plsm_buf_t {
            data: ptr::null_mut(),
            len: 0,
        },
    }
}

#[napi(object, object_from_js = false)]
pub struct StreamWait {
    pub status: u32,
    pub message: Option<Buffer>,
    pub frame: Option<Lite3Frame>,
    pub event: Option<UdpEvent>,
    pub view: Option<views::NativeView>,
}

pub struct StreamReadTask {
    read: ReadLease,
    timeout_ms: u64,
}

enum StreamPayload {
    Json(Vec<u8>),
    Lite3(NativeBuf),
    Udp(Box<UdpOutput>),
    View(views::Owned),
}

pub struct StreamReadOutput {
    status: i32,
    bytes: Option<StreamPayload>,
    seq: u64,
    timestamp_ns: u64,
    flags: u32,
    error: usize,
}
impl Drop for StreamReadOutput {
    fn drop(&mut self) {
        if self.error != 0 {
            unsafe { plsm_error_free(self.error as *mut plsm_error_t) };
        }
    }
}

// The absolute budget starts before queueing. Idle rotations retain the same
// lease; only completion on the environment thread permits the next read.
fn schedule_stream_read(
    env: Env,
    read: ReadLease,
    timeout_ms: u64,
    state: &std::sync::Mutex<StreamState>,
) -> Result<napi::JsObject> {
    let deadline =
        std::time::Instant::now().checked_add(std::time::Duration::from_millis(timeout_ms));
    let worker = if timeout_ms == 0 {
        None
    } else {
        Some({
            let mut state = state.lock().unwrap();
            if let Some(worker) = &state.worker {
                worker.clone()
            } else {
                let worker = waits::Worker::new()
                    .map_err(|error| Error::new(Status::GenericFailure, error.to_string()))?;
                if state.handle.is_some() {
                    state.worker = Some(worker.clone());
                }
                worker
            }
        })
    };
    let existing = state.lock().unwrap().channel.clone();
    let channel = if let Some(channel) = existing {
        channel
    } else {
        let handle = Arc::downgrade(&read.handle);
        let channel = completion::Channel::new(env, move || {
            if let Some(handle) = handle.upgrade() {
                handle.cancel();
            }
        })?;
        let mut state = state.lock().unwrap();
        if state.handle.is_some() {
            state.channel = Some(Arc::clone(&channel));
        }
        channel
    };
    let (deferred, promise) = channel.promise(env)?;
    let probe = timeout_ms == 0
        || !matches!(
            read.handle.pointer,
            StreamPointer::Udp(_) | StreamPointer::UdpView(_)
        );
    let mut state = Some((deferred, StreamReadTask { read, timeout_ms }));
    waits::submit(
        worker,
        probe,
        Box::new(move |slice_ms| {
            let (_, task) = state.as_mut().expect("pending read");
            let cancelled = task
                .read
                .handle
                .cancelled
                .load(std::sync::atomic::Ordering::Acquire);
            let interrupted = task
                .read
                .handle
                .interrupted
                .load(std::sync::atomic::Ordering::Acquire);
            let remaining =
                deadline.map(|limit| limit.saturating_duration_since(std::time::Instant::now()));
            let expired = timeout_ms != 0 && remaining.is_some_and(|duration| duration.is_zero());
            let output = if cancelled || interrupted || expired {
                Ok(StreamReadOutput {
                    status: if cancelled { 3 } else { 0 },
                    bytes: None,
                    seq: 0,
                    timestamp_ns: 0,
                    flags: 0,
                    error: 0,
                })
            } else {
                task.timeout_ms = remaining.map_or(slice_ms, |duration| {
                    if timeout_ms == 0 {
                        0
                    } else {
                        (duration.as_millis() as u64).max(1).min(slice_ms)
                    }
                });
                task.compute()
            };
            if matches!(&output, Ok(output) if output.status == 0)
                && timeout_ms != 0
                && deadline.is_none_or(|limit| std::time::Instant::now() < limit)
                && !task
                    .read
                    .handle
                    .interrupted
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                return false;
            }
            let (deferred, mut task) = state.take().expect("one completion");
            deferred.resolve(move |env| task.resolve(env, output?));
            true
        }),
    );
    Ok(promise)
}

impl Task for StreamReadTask {
    type Output = StreamReadOutput;
    type JsValue = StreamWait;

    fn compute(&mut self) -> Result<Self::Output> {
        if let StreamPointer::Udp(ptr) | StreamPointer::UdpView(ptr) = self.read.handle.pointer {
            return read_udp(
                ptr,
                self.timeout_ms,
                matches!(self.read.handle.pointer, StreamPointer::UdpView(_)),
            );
        }
        if let StreamPointer::View(ptr) = self.read.handle.pointer {
            let mut owner = ptr::null();
            let mut count = 0;
            let mut error = ptr::null_mut();
            let status = unsafe {
                plsm_view_stream_next(
                    ptr,
                    self.timeout_ms,
                    1,
                    usize::MAX,
                    &mut owner,
                    &mut count,
                    &mut error,
                )
            };
            return Ok(StreamReadOutput {
                status,
                bytes: (count == 1).then(|| StreamPayload::View(views::Owned::new(owner))),
                seq: 0,
                timestamp_ns: 0,
                flags: 0,
                error: error as usize,
            });
        }
        let mut frame = empty_lite3_frame();
        let mut err = ptr::null_mut();
        let status = unsafe {
            match self.read.handle.pointer {
                StreamPointer::Json(ptr) => {
                    plsm_stream_next_wait(ptr, self.timeout_ms, &mut frame.payload, &mut err)
                }
                StreamPointer::Lite3(ptr) => {
                    plsm_lite3_stream_next_wait(ptr, self.timeout_ms, &mut frame, &mut err)
                }
                StreamPointer::Udp(_) | StreamPointer::UdpView(_) | StreamPointer::View(_) => {
                    unreachable!()
                }
            }
        };
        let bytes = if status == 1 {
            Some(match self.read.handle.pointer {
                StreamPointer::Json(_) => {
                    StreamPayload::Json(NativeBuf(frame.payload).copy_bytes())
                }
                StreamPointer::Lite3(_) => StreamPayload::Lite3(NativeBuf(frame.payload)),
                StreamPointer::Udp(_) | StreamPointer::UdpView(_) | StreamPointer::View(_) => {
                    unreachable!()
                }
            })
        } else {
            unsafe { plsm_buf_free(&mut frame.payload) };
            None
        };
        let output = StreamReadOutput {
            status,
            bytes,
            seq: frame.seq,
            timestamp_ns: frame.time,
            flags: frame.flags,
            error: err as usize,
        };
        Ok(output)
    }

    fn resolve(&mut self, env: Env, mut output: Self::Output) -> Result<Self::JsValue> {
        // The JS promise may immediately start the next read.
        self.read.release();
        if output.status == 2 || output.status == 3 {
            self.read
                .handle
                .finished
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if output.status < 0 {
            let error = std::mem::replace(&mut output.error, 0);
            return Err(take_error(env, error as *mut plsm_error_t)?);
        }
        let mut result = StreamWait {
            status: output.status as u32,
            message: None,
            frame: None,
            event: None,
            view: None,
        };
        if output.status == 1 {
            match output.bytes.take().expect("item owns payload") {
                StreamPayload::Json(bytes) => result.message = Some(Buffer::from(bytes)),
                StreamPayload::View(owner) => {
                    result.view = Some(views::NativeView::new(env, owner)?)
                }
                StreamPayload::Udp(mut value) => {
                    if let Some(payload) = value.payload.take() {
                        value.event.payload = Some(Buffer::from(payload.copy_bytes()));
                    }
                    if let Some(message) = value.message.take() {
                        value.event.message = Some(Buffer::from(message.copy_bytes()));
                    }
                    result.event = Some(value.event);
                }
                StreamPayload::Lite3(bytes) => {
                    result.frame = Some(Lite3Frame {
                        seq: BigInt::from(output.seq),
                        time: BigInt::from(output.timestamp_ns),
                        flags: output.flags,
                        payload: bytes.into_node(env)?,
                    });
                }
            }
        }
        Ok(result)
    }
}

#[napi]
pub struct UdpClient {
    ptr: *mut plsm_udp_client_t,
}

#[napi]
impl UdpClient {
    #[napi(constructor)]
    pub fn new(env: Env, endpoint: String) -> Result<Self> {
        let endpoint = CString::new(endpoint)
            .map_err(|_| Error::new(Status::InvalidArg, "endpoint contains NUL"))?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let rc = unsafe { plsm_udp_client_new(endpoint.as_ptr(), &mut out, &mut err) };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(Self { ptr: out })
    }

    #[napi(js_name = "openPool")]
    pub fn open_pool(&self, env: Env, pool_name: String) -> Result<UdpPool> {
        let pool_name = CString::new(pool_name)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_name contains NUL"))?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let rc =
            unsafe { plsm_udp_client_open_pool(self.ptr, pool_name.as_ptr(), &mut out, &mut err) };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(UdpPool {
            handle: Some(Arc::new(UdpPoolHandle { ptr: out })),
        })
    }

    #[napi]
    pub fn close(&mut self) {
        if !self.ptr.is_null() {
            unsafe { plsm_udp_client_free(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

impl Drop for UdpClient {
    fn drop(&mut self) {
        self.close();
    }
}

#[napi]
pub struct UdpPool {
    handle: Option<Arc<UdpPoolHandle>>,
}

struct UdpPoolHandle {
    ptr: *mut plsm_udp_pool_t,
}

// SAFETY: The C wrapper owns an immutable Rust UdpPool. Its send and follow
// methods only use shared references, and the Arc keeps the C allocation alive
// through worker tasks even if JavaScript closes or drops its pool wrapper.
unsafe impl Send for UdpPoolHandle {}
unsafe impl Sync for UdpPoolHandle {}

impl Drop for UdpPoolHandle {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { plsm_udp_pool_free(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

impl UdpPool {
    fn pool_ptr(&self) -> Result<*mut plsm_udp_pool_t> {
        self.handle
            .as_ref()
            .map(|handle| handle.ptr)
            .ok_or_else(|| Error::new(Status::GenericFailure, "UDP pool is closed"))
    }
}

#[napi]
impl UdpPool {
    #[napi]
    pub fn feed_lite3(&self, env: Env, payload: Buffer) -> Result<()> {
        let pool = self.pool_ptr()?;
        let mut err = ptr::null_mut();
        let rc = unsafe {
            plsm_udp_pool_feed_lite3(pool, payload.as_ptr(), payload.len(), ptr::null(), &mut err)
        };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(())
    }

    #[napi]
    pub fn feed_json(
        &self,
        env: Env,
        payload: Buffer,
        tags: Vec<String>,
        durability: Durability,
    ) -> Result<()> {
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| pool_error(env, "Usage", "UDP pool is closed"))?;
        let c_tags = text_spans(&tags);
        let options = plsm_feed_options_t {
            struct_size: std::mem::size_of::<plsm_feed_options_t>() as u32,
            durability: durability as u32,
            tags: c_tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut err = ptr::null_mut();
        if unsafe {
            plsm_udp_pool_feed_json(
                handle.ptr,
                payload.as_ptr(),
                payload.len(),
                &options,
                &mut err,
            )
        } != 0
        {
            return Err(take_error(env, err)?);
        }
        Ok(())
    }

    #[napi(ts_return_type = "Promise<UdpFollow>")]
    pub fn follow(
        &self,
        start_kind: u32,
        start_value: Either<u32, BigInt>,
        live: bool,
        owned: bool,
        tags: Vec<String>,
    ) -> Result<AsyncTask<UdpFollowTask>> {
        let start_value = to_u64(start_value, "start_value")?;
        Ok(AsyncTask::new(UdpFollowTask {
            owned,
            pool: self
                .handle
                .as_ref()
                .ok_or_else(|| Error::new(Status::GenericFailure, "UDP pool is closed"))?
                .clone(),
            start_kind,
            start_value,
            live,
            tags,
        }))
    }

    #[napi]
    pub fn close(&mut self) {
        self.handle.take();
    }
}

pub struct UdpFollowTask {
    owned: bool,
    pool: Arc<UdpPoolHandle>,
    start_kind: u32,
    start_value: u64,
    live: bool,
    tags: Vec<String>,
}

pub struct UdpFollowOpenResult {
    status: c_int,
    follow: usize,
    error: usize,
}

impl Drop for UdpFollowOpenResult {
    fn drop(&mut self) {
        // Own worker results until resolve transfers them to a JavaScript handle.
        // An abandoned task must release its subscription and error allocation.
        if self.follow != 0 {
            unsafe { plsm_udp_follow_close(self.follow as *mut plsm_udp_follow_t) };
        }
        if self.error != 0 {
            unsafe { plsm_error_free(self.error as *mut plsm_error_t) };
        }
    }
}

impl Task for UdpFollowTask {
    type Output = UdpFollowOpenResult;
    type JsValue = UdpFollow;

    fn compute(&mut self) -> Result<Self::Output> {
        let mut follow = ptr::null_mut();
        let mut err = ptr::null_mut();
        let c_tags = text_spans(&self.tags);
        let options = plsm_read_options_t {
            struct_size: std::mem::size_of::<plsm_read_options_t>() as u32,
            start_kind: self.start_kind,
            start_value: self.start_value,
            tags: c_tags.as_ptr(),
            tags_len: self.tags.len(),
        };
        let status = unsafe {
            plsm_udp_pool_read(
                self.pool.ptr,
                &options,
                u32::from(self.live),
                u32::from(self.owned),
                &mut follow,
                &mut err,
            )
        };
        Ok(UdpFollowOpenResult {
            status,
            follow: follow as usize,
            error: err as usize,
        })
    }

    fn resolve(&mut self, env: Env, mut output: Self::Output) -> Result<Self::JsValue> {
        if output.status != 0 {
            let error = std::mem::replace(&mut output.error, 0);
            return Err(take_error(env, error as *mut plsm_error_t)?);
        }
        let follow = std::mem::replace(&mut output.follow, 0);
        Ok(UdpFollow {
            state: stream_state(if self.owned {
                StreamPointer::UdpView(follow as *mut plsm_udp_follow_t)
            } else {
                StreamPointer::Udp(follow as *mut plsm_udp_follow_t)
            }),
        })
    }
}

impl Drop for UdpPool {
    fn drop(&mut self) {
        self.close();
    }
}

#[napi(object)]
pub struct UdpEvent {
    pub kind: String,
    pub seq: Option<BigInt>,
    pub time: Option<BigInt>,
    pub payload: Option<Buffer>,
    pub message: Option<Buffer>,
    pub first: Option<BigInt>,
    pub last: Option<BigInt>,
    pub reason: Option<String>,
    #[napi(js_name = "startSeq")]
    pub start_seq: Option<BigInt>,
    #[napi(js_name = "nextSeq")]
    pub next_seq: Option<BigInt>,
    #[napi(js_name = "endSeq")]
    pub end_seq: Option<BigInt>,
    pub terminal: Option<bool>,
}

#[napi(object)]
pub struct UdpWait {
    /// 0=timeout, 1=event, 2=finished, 3=cancelled.
    pub status: u32,
    pub event: Option<UdpEvent>,
}

#[napi]
pub struct UdpFollow {
    state: std::sync::Mutex<StreamState>,
}

#[napi]
impl UdpFollow {
    #[napi(js_name = "nextEvent")]
    pub fn next_event(&self, env: Env, timeout_ms: Either<u32, BigInt>) -> Result<StreamWait> {
        if self.is_finished() {
            return Ok(StreamWait {
                status: 2,
                event: None,
                view: None,
                message: None,
                frame: None,
            });
        }
        let mut task = StreamReadTask {
            read: stream_read(&self.state)?,
            timeout_ms: to_u64(timeout_ms, "timeout_ms")?,
        };
        let output = task.compute()?;
        task.resolve(env, output)
    }

    #[napi(js_name = "nextEventWait", ts_return_type = "Promise<StreamWait>")]
    pub fn next_event_wait(
        &self,
        env: Env,
        timeout_ms: Either<u32, BigInt>,
    ) -> Result<napi::JsObject> {
        schedule_stream_read(
            env,
            stream_read(&self.state)?,
            to_u64(timeout_ms, "timeout_ms")?,
            &self.state,
        )
    }

    #[napi]
    pub fn interrupt_read(&self) {
        if let Some(handle) = self.state.lock().unwrap().handle.clone() {
            handle
                .interrupted
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    #[napi(getter, js_name = "isFinished")]
    pub fn is_finished(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .handle
            .as_ref()
            .is_none_or(|handle| handle.finished.load(std::sync::atomic::Ordering::Acquire))
    }

    #[napi]
    pub fn cancel(&self) {
        if let Some(handle) = self.state.lock().unwrap().handle.clone() {
            handle.cancel();
        }
    }
    #[napi]
    pub fn close(&self) {
        close_stream(&self.state);
    }
}
impl Drop for UdpFollow {
    fn drop(&mut self) {
        self.close();
    }
}

struct UdpOutput {
    event: UdpEvent,
    payload: Option<NativeBuf>,
    message: Option<NativeBuf>,
}

fn read_udp(ptr: *mut plsm_udp_follow_t, timeout: u64, owned: bool) -> Result<StreamReadOutput> {
    let mut event: plsm_udp_event_t = unsafe { std::mem::zeroed() };
    let mut error = ptr::null_mut();
    let mut owner = ptr::null();
    let mut status = unsafe {
        if owned {
            plsm_udp_follow_next_view(ptr, timeout, &mut event, &mut owner, &mut error)
        } else {
            plsm_udp_follow_next(ptr, timeout, &mut event, &mut error)
        }
    };
    let mut message = plsm_buf_t {
        data: ptr::null_mut(),
        len: 0,
    };
    if !owned
        && status == 1
        && event.kind == 1
        && unsafe { plsm_udp_event_message(&event, &mut message, &mut error) } != 0
    {
        status = -1;
    }
    let bytes = if status == 1 && !owner.is_null() {
        // Owned DATA uses the same representation as a local owned message.
        Some(StreamPayload::View(views::Owned::new(owner)))
    } else if status == 1 {
        match udp_metadata(&event) {
            Ok(parsed) => Some(StreamPayload::Udp(Box::new(UdpOutput {
                event: parsed,
                payload: (!owned && event.kind == 1).then_some(NativeBuf(event.payload)),
                message: (!owned && event.kind == 1).then_some(NativeBuf(message)),
            }))),
            Err(error) => {
                unsafe {
                    plsm_udp_event_free(&mut event);
                    plsm_buf_free(&mut message);
                }
                return Err(error);
            }
        }
    } else {
        unsafe {
            plsm_udp_event_free(&mut event);
            plsm_buf_free(&mut message);
        }
        None
    };
    Ok(StreamReadOutput {
        status,
        bytes,
        seq: 0,
        timestamp_ns: 0,
        flags: 0,
        error: error as usize,
    })
}

fn udp_metadata(event: &plsm_udp_event_t) -> Result<UdpEvent> {
    let mut parsed = UdpEvent {
        kind: String::new(),
        seq: None,
        time: None,
        payload: None,
        message: None,
        first: None,
        last: None,
        reason: None,
        start_seq: None,
        next_seq: None,
        end_seq: None,
        terminal: None,
    };
    match event.kind {
        1 => {
            parsed.kind = "frame".to_string();
            parsed.seq = Some(BigInt::from(event.seq));
            parsed.time = Some(BigInt::from(event.time));
        }
        2 => {
            parsed.kind = "skip".to_string();
            parsed.first = Some(BigInt::from(event.first));
            parsed.last = Some(BigInt::from(event.last));
            parsed.reason = Some(
                match event.reason {
                    1 => "oversized",
                    2 => "retention",
                    3 => "pressure",
                    _ => "unknown",
                }
                .to_string(),
            );
        }
        3 => {
            parsed.kind = "progress".to_string();
            parsed.start_seq = Some(BigInt::from(event.start_seq));
            parsed.next_seq = Some(BigInt::from(event.next_seq));
            parsed.end_seq = (event.has_end != 0).then(|| BigInt::from(event.end_seq));
            parsed.terminal = Some(event.terminal != 0);
        }
        _ => return Err(Error::new(Status::GenericFailure, "unknown UDP event kind")),
    }
    Ok(parsed)
}

// The native library owns this allocation. Moving the guard transfers its sole
// ownership; dropping it always calls that library's allocator-matched free.
struct NativeBuf(plsm_buf_t);

// SAFETY: This is an exclusively owned byte allocation, with no JS references.
// A worker may move it to the environment thread; only the final owner frees it.
unsafe impl Send for NativeBuf {}

impl Drop for NativeBuf {
    fn drop(&mut self) {
        unsafe { plsm_buf_free(&mut self.0) };
    }
}

unsafe extern "C" fn finalize_native_buf(
    _env: napi::sys::napi_env,
    _data: *mut libc::c_void,
    hint: *mut libc::c_void,
) {
    drop(unsafe { Box::from_raw(hint.cast::<NativeBuf>()) });
}

impl NativeBuf {
    fn copy_bytes(self) -> Vec<u8> {
        if self.0.len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(self.0.data, self.0.len) }.to_vec()
        }
    }

    fn into_node(self, env: Env) -> Result<JsBuffer> {
        if self.0.len == 0 {
            return Ok(env.create_buffer(0)?.into_raw());
        }
        let owner = Box::into_raw(Box::new(self));
        let mut value = ptr::null_mut();
        let status = unsafe {
            napi::sys::napi_create_external_buffer(
                env.raw(),
                (*owner).0.len,
                (*owner).0.data.cast(),
                Some(finalize_native_buf),
                owner.cast(),
                &mut value,
            )
        };
        if status == napi::sys::Status::napi_ok {
            // Return the existing JS handle without creating a temporary napi_ref.
            return Ok(unsafe { JsBuffer::from_raw_unchecked(env.raw(), value) });
        }
        let owner = unsafe { Box::from_raw(owner) };
        if status == napi::sys::Status::napi_no_external_buffers_allowed {
            let bytes = unsafe { std::slice::from_raw_parts(owner.0.data, owner.0.len) };
            return Ok(env.create_buffer_copy(bytes)?.into_raw());
        }
        Err(Error::new(
            Status::from(status),
            "failed to transfer native buffer",
        ))
    }
}

// Compact serialized JSON before JS retains it. Release measurements show no
// speed gain from transferring these buffers and higher retained memory for
// small JSON. Raw Lite3 frames already own a compact snapshot.
fn copy_json_buf(buf: plsm_buf_t) -> Buffer {
    Buffer::from(NativeBuf(buf).copy_bytes())
}

fn take_frame(env: Env, frame: plsm_lite3_frame_t) -> Result<Lite3Frame> {
    Ok(Lite3Frame {
        seq: BigInt::from(frame.seq),
        time: BigInt::from(frame.time),
        flags: frame.flags,
        payload: NativeBuf(frame.payload).into_node(env)?,
    })
}

fn take_error(env: Env, err: *mut plsm_error_t) -> Result<Error> {
    if err.is_null() {
        return Ok(Error::new(
            Status::GenericFailure,
            "plasmite: unknown error",
        ));
    }
    let owned = unsafe { &*err };
    let mut message = unsafe { cstring_to_string(owned.message) };
    let path = unsafe { cstring_to_string(owned.path) };
    let kind = error_kind_label(owned.kind);
    let seq = (owned.has_seq != 0).then_some(owned.seq);
    let offset = (owned.has_offset != 0).then_some(owned.offset);
    let (missing, next_seq) = (owned.missing, owned.next_seq);
    unsafe { plsm_error_free(err) };
    if message.is_empty() {
        message = default_error_message(kind).to_string();
    }
    // Human formatting does not define the machine error fields.
    let mut details = vec![format!("kind={kind}"), format!("message={message}")];
    if !path.is_empty() {
        details.push(format!("path={path}"));
    }
    if let Some(seq) = seq {
        details.push(format!("seq={seq}"));
    }
    if let Some(offset) = offset {
        details.push(format!("offset={offset}"));
    }
    let mut object = env.create_error(Error::new(
        Status::GenericFailure,
        format!("plasmite error: {}", details.join("; ")),
    ))?;
    object.set_named_property("kind", kind)?;
    if !path.is_empty() {
        object.set_named_property("path", path)?;
    }
    if let Some(seq) = seq {
        object.set_named_property("seq", BigInt::from(seq))?;
    }
    if let Some(offset) = offset {
        object.set_named_property("offset", BigInt::from(offset))?;
    }
    if missing != 0 {
        object.set_named_property("missing", BigInt::from(missing))?;
        object.set_named_property("nextSeq", BigInt::from(next_seq))?;
    }
    Ok(Error::from(object.into_unknown()))
}

fn default_error_message(kind: &str) -> &'static str {
    match kind {
        "Internal" => "internal error",
        "Usage" => "usage error",
        "NotFound" => "not found",
        "AlreadyExists" => "already exists",
        "Busy" => "busy",
        "Permission" => "permission denied",
        "Corrupt" => "corrupt",
        "Io" => "io error",
        "RetentionGap" => "retention gap",
        _ => "error",
    }
}

fn error_kind_label(kind: i32) -> &'static str {
    match kind {
        1 => "Internal",
        2 => "Usage",
        3 => "NotFound",
        4 => "AlreadyExists",
        5 => "Busy",
        6 => "Permission",
        7 => "Corrupt",
        8 => "Io",
        9 => "RetentionGap",
        _ => "Internal",
    }
}

unsafe fn cstring_to_string(ptr: *mut c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string()
}

fn to_u64(value: Either<u32, BigInt>, name: &str) -> Result<u64> {
    match value {
        Either::A(number) => Ok(number as u64),
        Either::B(bigint) => {
            let (is_negative, value, lossless) = bigint.get_u64();
            if !is_negative && lossless {
                Ok(value)
            } else {
                Err(Error::new(
                    Status::InvalidArg,
                    format!("{name} must be non-negative"),
                ))
            }
        }
    }
}

pub struct GetViewTask {
    handle: Arc<PoolHandle>,
    seq: u64,
}
pub struct GetViewOutput {
    owner: Option<views::Owned>,
    error: usize,
}
impl Drop for GetViewOutput {
    fn drop(&mut self) {
        if self.error != 0 {
            unsafe { plsm_error_free(self.error as *mut plsm_error_t) }
        }
    }
}
impl Task for GetViewTask {
    type Output = GetViewOutput;
    type JsValue = views::NativeView;
    fn compute(&mut self) -> Result<Self::Output> {
        let _operation = self
            .handle
            .operation
            .lock()
            .map_err(|_| Error::from_reason("pool operation lock poisoned"))?;
        let mut owner = ptr::null();
        let mut error = ptr::null_mut();
        let read = plsm_read_options_t {
            struct_size: std::mem::size_of::<plsm_read_options_t>() as u32,
            start_kind: 2,
            start_value: self.seq,
            tags: ptr::null(),
            tags_len: 0,
        };
        let mut stream = ptr::null_mut();
        let rc = unsafe { plsm_pool_fetch(self.handle.ptr, &read, &mut stream, &mut error) };
        let rc = if rc == 0 {
            let mut count = 0;
            let status = unsafe {
                plsm_view_stream_next(stream, 0, 1, usize::MAX, &mut owner, &mut count, &mut error)
            };
            unsafe { plsm_stream_free(stream) };
            if status == 1 {
                0
            } else {
                -1
            }
        } else {
            rc
        };
        Ok(GetViewOutput {
            owner: if rc == 0 {
                Some(views::Owned::new(owner))
            } else {
                None
            },
            error: error as usize,
        })
    }
    fn resolve(&mut self, env: Env, output: Self::Output) -> Result<Self::JsValue> {
        if output.owner.is_none() && output.error == 0 {
            return Err(pool_error(env, "NotFound", "message not found"));
        }
        resolve_owned_view(env, output)
    }
}

fn resolve_owned_view(env: Env, mut output: GetViewOutput) -> Result<views::NativeView> {
    if output.error != 0 {
        let err = std::mem::replace(&mut output.error, 0);
        return Err(take_error(env, err as *mut plsm_error_t)?);
    }
    views::NativeView::new(
        env,
        output
            .owner
            .take()
            .ok_or_else(|| Error::from_reason("native operation returned no owner"))?,
    )
}
