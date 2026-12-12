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
use napi::{Env, Error, Result, Task};
use napi_derive::napi;
use std::ffi::{CStr, CString, c_void};
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::{Arc, OnceLock};
mod completion;
mod input;
mod udp_wait;
mod views;
mod waits;
pub use views::native_view_from_bytes;

#[repr(C)]
struct pls_client_t {
    _private: [u8; 0],
}

#[repr(C)]
struct pls_pool_t {
    _private: [u8; 0],
}

#[repr(C)]
struct pls_reader_t {
    _private: [u8; 0],
}

#[repr(C)]
struct DetachedReadSource {
    context: *mut c_void,
    open: unsafe extern "C" fn(
        *mut c_void,
        *const pls_read_options_t,
        bool,
        *mut *mut pls_reader_t,
        *mut *mut pls_error_t,
    ) -> c_int,
    release: unsafe extern "C" fn(*mut c_void),
}

// The native source owns a file identity guard or a cloned remote reference.
unsafe impl Send for DetachedReadSource {}

impl Drop for DetachedReadSource {
    fn drop(&mut self) {
        unsafe { (self.release)(self.context) }
    }
}

#[repr(C)]
struct pls_udp_client_t {
    _private: [u8; 0],
}

#[repr(C)]
struct pls_udp_pool_t {
    _private: [u8; 0],
}

#[repr(C)]
struct pls_udp_follow_t {
    _private: [u8; 0],
}

#[repr(C)]
struct pls_buf_t {
    data: *mut u8,
    len: usize,
}

#[repr(C)]
#[derive(Clone, Default)]
struct pls_feed_receipt_t {
    seq: u64,
    time: u64,
}

#[repr(C)]
struct pls_udp_event_t {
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
    payload: pls_buf_t,
}

#[repr(C)]
struct pls_error_t {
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
struct pls_open_options_t {
    struct_size: u32,
    create: u32,
    source: *const c_char,
}

#[repr(C)]
struct pls_read_options_t {
    struct_size: u32,
    start_kind: u32,
    start_value: u64,
    tags: *const TextSpan,
    tags_len: usize,
}

#[repr(C)]
struct pls_feed_options_t {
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
    let major = unsafe { pls_abi_major() };
    if major != 2 {
        return Err(napi::Error::from_reason(format!(
            "Plasmite ABI major mismatch: expected 2, found {major}"
        )));
    }
    Ok(())
}

type ReadyViews = unsafe extern "C" fn(
    *mut pls_reader_t,
    usize,
    *mut *const views::Owner,
    *mut usize,
    *mut *mut pls_error_t,
) -> i32;

fn ready_views() -> Option<ReadyViews> {
    static READY_VIEWS: OnceLock<Option<ReadyViews>> = OnceLock::new();
    *READY_VIEWS.get_or_init(|| {
        let symbol = ready_views_symbol();
        // The loader found this named C function in the linked library.
        (!symbol.is_null())
            .then(|| unsafe { std::mem::transmute::<*const c_void, ReadyViews>(symbol) })
    })
}

#[cfg(unix)]
fn ready_views_symbol() -> *const c_void {
    // Use the owner of the linked ABI symbol, rather than searching other 2.x
    // libraries that the process may also have loaded.
    unsafe {
        let mut library = std::mem::zeroed::<libc::Dl_info>();
        if libc::dladdr(pls_abi_major as *const () as *const c_void, &mut library) == 0
            || library.dli_fname.is_null()
        {
            return ptr::null();
        }
        let handle = libc::dlopen(library.dli_fname, libc::RTLD_LAZY | libc::RTLD_NOLOAD);
        if handle.is_null() {
            return ptr::null();
        }
        let symbol = libc::dlsym(handle, c"pls_internal_reader_try_next_views".as_ptr());
        let mut owner = std::mem::zeroed::<libc::Dl_info>();
        let found = !symbol.is_null()
            && libc::dladdr(symbol, &mut owner) != 0
            && owner.dli_fbase == library.dli_fbase;
        libc::dlclose(handle);
        if found { symbol } else { ptr::null() }
    }
}

#[cfg(windows)]
fn ready_views_symbol() -> *const c_void {
    const FROM_ADDRESS: u32 = 4;
    const UNCHANGED_REFCOUNT: u32 = 2;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut *mut c_void) -> i32;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
    }

    let mut module = ptr::null_mut();
    // FROM_ADDRESS takes a code address in the argument named lpModuleName.
    // The addon already retains the module through its linked ABI symbol.
    unsafe {
        if GetModuleHandleExW(
            FROM_ADDRESS | UNCHANGED_REFCOUNT,
            pls_abi_major as *const () as *const u16,
            &mut module,
        ) == 0
        {
            return ptr::null();
        }
        GetProcAddress(module, c"pls_internal_reader_try_next_views".as_ptr())
    }
}

#[cfg_attr(windows, link(name = "plasmite2", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pls_abi_major() -> u32;
    fn pls_internal_reader_try_next_view(
        stream: *mut pls_reader_t,
        out: *mut *const views::Owner,
        error: *mut *mut pls_error_t,
    ) -> i32;
    #[link_name = "pls_internal_view_stream_next"]
    fn pls_view_stream_next(
        stream: *mut pls_reader_t,
        timeout: u64,
        max_count: usize,
        max_bytes: usize,
        out: *mut *const views::Owner,
        count: *mut usize,
        error: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_udp_follow_next_view(
        follow: *mut pls_udp_follow_t,
        timeout: u64,
        event: *mut pls_udp_event_t,
        owner: *mut *const views::Owner,
        error: *mut *mut pls_error_t,
    ) -> i32;

    fn pls_client_new(
        pool_dir: *const c_char,
        out_client: *mut *mut pls_client_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_client_free(client: *mut pls_client_t);

    fn pls_pool_create(
        client: *mut pls_client_t,
        pool_ref: *const c_char,
        size_bytes: u64,
        out_pool: *mut *mut pls_pool_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_create_described(
        client: *mut pls_client_t,
        pool_ref: *const c_char,
        size_bytes: u64,
        description: *const u8,
        description_len: usize,
        out_pool: *mut *mut pls_pool_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_set_description(
        pool: *mut pls_pool_t,
        description: *const u8,
        description_len: usize,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_open(
        client: *mut pls_client_t,
        pool_ref: *const c_char,
        options: *const pls_open_options_t,
        out_pool: *mut *mut pls_pool_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_internal_pool_list_json(
        client: *mut pls_client_t,
        out: *mut pls_buf_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_internal_pool_info_json(
        pool: *mut pls_pool_t,
        out: *mut pls_buf_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_delete(
        client: *mut pls_client_t,
        pool_ref: *const c_char,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    #[link_name = "pls_internal_pool_feed_json"]
    fn pls_pool_feed_json(
        pool: *mut pls_pool_t,
        json: *const u8,
        len: usize,
        options: *const pls_feed_options_t,
        out: *mut pls_buf_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_follow(
        pool: *mut pls_pool_t,
        options: *const pls_read_options_t,
        out: *mut *mut pls_reader_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_fetch(
        pool: *mut pls_pool_t,
        options: *const pls_read_options_t,
        out: *mut *mut pls_reader_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_internal_pool_capture_read_source(
        pool: *mut pls_pool_t,
        out: *mut DetachedReadSource,
        error: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_pool_free(pool: *mut pls_pool_t);

    #[link_name = "pls_pool_feed_json"]
    fn pls_pool_feed_json_receipt(
        pool: *mut pls_pool_t,
        bytes: *const u8,
        len: usize,
        options: *const pls_feed_options_t,
        out: *mut pls_feed_receipt_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;

    #[link_name = "pls_internal_stream_next_wait"]
    fn pls_stream_next_wait(
        stream: *mut pls_reader_t,
        timeout_ms: u64,
        out: *mut pls_buf_t,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_reader_cancel(stream: *mut pls_reader_t);
    fn pls_internal_pool_is_remote(pool: *const pls_pool_t) -> bool;
    fn pls_reader_free(stream: *mut pls_reader_t);

    fn pls_buf_free(buf: *mut pls_buf_t);
    fn pls_error_free(err: *mut pls_error_t);

    fn pls_udp_client_new(
        endpoint: *const c_char,
        out_client: *mut *mut pls_udp_client_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_udp_client_free(client: *mut pls_udp_client_t);
    fn pls_internal_udp_client_open_pool(
        client: *mut pls_udp_client_t,
        pool_name: *const c_char,
        source: *const c_char,
        out_pool: *mut *mut pls_udp_pool_t,
        out_err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_udp_pool_free(pool: *mut pls_udp_pool_t);
    fn pls_udp_pool_follow(
        pool: *mut pls_udp_pool_t,
        options: *const pls_read_options_t,
        out: *mut *mut pls_udp_follow_t,
        error: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_udp_pool_fetch(
        pool: *mut pls_udp_pool_t,
        options: *const pls_read_options_t,
        out: *mut *mut pls_udp_follow_t,
        error: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_udp_pool_feed_json(
        pool: *mut pls_udp_pool_t,
        bytes: *const u8,
        len: usize,
        options: *const pls_feed_options_t,
        error: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_internal_udp_pool_feed_view(
        pool: *mut pls_udp_pool_t,
        owner: *const views::Owner,
        apply_source: bool,
        err: *mut *mut pls_error_t,
    ) -> c_int;
    fn pls_udp_follow_cancel(follow: *mut pls_udp_follow_t);
    fn pls_udp_follow_free(follow: *mut pls_udp_follow_t);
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
    pool_dir: CString,
    handle: Option<ClientHandle>,
}

struct ClientHandle(*mut pls_client_t);
// Each open task owns a separate client. No threads share a C client handle.
unsafe impl Send for ClientHandle {}

impl ClientHandle {
    fn new(env: Env, pool_dir: &CStr) -> Result<Self> {
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        if unsafe { pls_client_new(pool_dir.as_ptr(), &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(Self(out))
    }
}

impl Drop for ClientHandle {
    fn drop(&mut self) {
        unsafe { pls_client_free(self.0) };
    }
}

impl Client {
    fn pointer(&self) -> *mut pls_client_t {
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
        Ok(Self {
            handle: Some(ClientHandle::new(env, &pool_dir)?),
            pool_dir,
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
                Some(description) => pls_pool_create_described(
                    self.pointer(),
                    pool_ref.as_ptr(),
                    size_bytes,
                    description.as_ptr(),
                    description.len(),
                    &mut out,
                    &mut err,
                ),
                None => pls_pool_create(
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
        Ok(Pool::from_handle(out))
    }

    #[napi]
    pub fn open_pool(
        &self,
        env: Env,
        pool_ref: String,
        create: Option<bool>,
        source: Option<String>,
    ) -> Result<AsyncTask<OpenPoolTask>> {
        if self.handle.is_none() {
            return Err(pool_error(env, "Usage", "client is closed"));
        }
        let pool_ref = CString::new(pool_ref)
            .map_err(|_| pool_error(env, "Usage", "pool reference contains NUL"))?;
        let source = source
            .map(CString::new)
            .transpose()
            .map_err(|_| pool_error(env, "Usage", "source contains NUL"))?;
        Ok(AsyncTask::new(OpenPoolTask {
            handle: ClientHandle::new(env, &self.pool_dir)?,
            pool_ref,
            source,
            create: create.unwrap_or(false),
        }))
    }

    #[napi]
    pub fn list_pools_json(&self, env: Env) -> Result<Buffer> {
        let mut out = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        if unsafe { pls_internal_pool_list_json(self.pointer(), &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(copy_json_buf(out))
    }

    #[napi]
    pub fn delete_pool(&self, env: Env, pool_ref: String) -> Result<()> {
        let pool_ref = CString::new(pool_ref)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_ref contains NUL"))?;
        let mut err = ptr::null_mut();
        if unsafe { pls_pool_delete(self.pointer(), pool_ref.as_ptr(), &mut err) } != 0 {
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
    handle: ClientHandle,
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
        let options = pls_open_options_t {
            struct_size: std::mem::size_of::<pls_open_options_t>() as u32,
            create: u32::from(self.create),
            source: self
                .source
                .as_ref()
                .map_or(ptr::null(), |source| source.as_ptr()),
        };
        let status = unsafe {
            pls_pool_open(
                self.handle.0,
                self.pool_ref.as_ptr(),
                &options,
                &mut out,
                &mut err,
            )
        };
        Ok(if status == 0 {
            Ok(Pool::from_handle(out))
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
    ptr: *mut pls_pool_t,
    remote: bool,
    operation: std::sync::Mutex<()>,
}
// The mutex serializes every C pool call; the last Arc follows in-flight jobs.
unsafe impl Send for PoolHandle {}
unsafe impl Sync for PoolHandle {}
impl Drop for PoolHandle {
    fn drop(&mut self) {
        unsafe { pls_pool_free(self.ptr) }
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
    fn from_handle(ptr: *mut pls_pool_t) -> Self {
        // Read the transport before sharing the handle with any workers.
        let remote = unsafe { pls_internal_pool_is_remote(ptr) };
        Self {
            handle: Some(Arc::new(PoolHandle {
                ptr,
                remote,
                operation: std::sync::Mutex::new(()),
            })),
        }
    }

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

impl From<pls_feed_receipt_t> for FeedReceipt {
    fn from(identity: pls_feed_receipt_t) -> Self {
        Self {
            seq: BigInt::from(identity.seq),
            time: BigInt::from(identity.time),
        }
    }
}

#[napi]
impl Pool {
    #[napi]
    pub fn prepare_append(
        &self,
        env: Env,
        durability: Durability,
        receipt_only: Option<bool>,
        batch: Option<bool>,
    ) -> Result<input::NativeAppendTarget> {
        let handle = self
            .handle
            .as_ref()
            .cloned()
            .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?;
        Ok(input::NativeAppendTarget::new(
            handle,
            durability as u32,
            receipt_only.unwrap_or(false),
            batch.unwrap_or(false),
        ))
    }

    #[napi]
    pub fn info_json(&self, env: Env) -> Result<Buffer> {
        let _operation = self.operation(env)?;
        let mut out = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        let pool = self.handle.as_ref().expect("open pool").ptr;
        if unsafe { pls_internal_pool_info_json(pool, &mut out, &mut err) } != 0 {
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
            pls_pool_set_description(pool, description.as_ptr(), description.len(), &mut error)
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
            tags,
            durability,
        })))
    }

    #[napi(ts_return_type = "Stream | Promise<Stream>")]
    pub fn open_read(
        &self,
        env: Env,
        finite: bool,
        kind: u32,
        value: BigInt,
        tags: Vec<String>,
        view: Option<bool>,
    ) -> Result<Either<Stream, AsyncTask<OpenReaderTask>>> {
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| pool_error(env, "Usage", "pool is closed"))?;
        let mut task = OpenReaderTask {
            handle: handle.clone(),
            detached: None,
            finite,
            kind,
            value: to_u64(Either::B(value), "read start")?,
            tags,
            view: view.unwrap_or(false),
        };
        // Workers wait for HTTP headers and scan history for time-based starts.
        if handle.remote || matches!(kind, 3 | 4) {
            match handle.operation.try_lock() {
                Ok(operation) => {
                    let source = task.capture();
                    drop(operation);
                    task.detached = Some(match source {
                        Ok(source) => source,
                        Err(error) => return Err(error.into_error(env)?),
                    });
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(Error::from_reason("pool operation lock poisoned"));
                }
            }
            return Ok(Either::B(AsyncTask::new(task)));
        }
        if !task.view {
            // The private raw JSON controls still return a stream synchronously.
            let _operation = self.operation(env)?;
            return resolve_reader(env, task.open(None)).map(Either::A);
        }
        // A read open can wait for another operation on a worker instead of
        // reporting Busy or blocking the JavaScript thread on this mutex.
        let _operation = match handle.operation.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Ok(Either::B(AsyncTask::new(task)));
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(Error::from_reason("pool operation lock poisoned"));
            }
        };
        resolve_reader(env, task.open(None)).map(Either::A)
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
            tags,
            durability,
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
}

pub struct FeedFailure(usize);
impl Drop for FeedFailure {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { pls_error_free(self.0 as *mut pls_error_t) };
        }
    }
}
impl FeedFailure {
    fn into_error(mut self, env: Env) -> Result<Error> {
        let ptr = std::mem::replace(&mut self.0, 0) as *mut pls_error_t;
        take_error(env, ptr)
    }
}

type FeedCall<T> = unsafe extern "C" fn(
    *mut pls_pool_t,
    *const u8,
    usize,
    *const pls_feed_options_t,
    *mut T,
    *mut *mut pls_error_t,
) -> c_int;

impl EncodedFeed {
    fn run<T>(&self, mut out: T, feed: FeedCall<T>) -> Result<std::result::Result<T, FeedFailure>> {
        let _operation = self
            .handle
            .operation
            .lock()
            .map_err(|_| Error::from_reason("pool operation lock poisoned"))?;
        let tags = text_spans(&self.tags);
        let options = pls_feed_options_t {
            struct_size: std::mem::size_of::<pls_feed_options_t>() as u32,
            durability: self.durability as u32,
            tags: tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut error = ptr::null_mut();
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
        let out = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        Ok(self.0.run(out, pls_pool_feed_json)?.map(copy_json_buf))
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
            .run(pls_feed_receipt_t::default(), pls_pool_feed_json_receipt)?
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
    Json(*mut pls_reader_t),
    Udp(*mut pls_udp_follow_t),
    View(*mut pls_reader_t),
}

struct StreamHandle {
    pointer: StreamPointer,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    local: bool,
    reading: std::sync::atomic::AtomicBool,
    cancelled: std::sync::atomic::AtomicBool,
    finished: std::sync::atomic::AtomicBool,
    interrupted: std::sync::atomic::AtomicBool,
    udp_job: std::sync::Mutex<usize>,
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
                StreamPointer::Json(ptr) | StreamPointer::View(ptr) => pls_reader_cancel(ptr),
                StreamPointer::Udp(ptr) => pls_udp_follow_cancel(ptr),
            }
        }
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        unsafe {
            match self.pointer {
                StreamPointer::Json(ptr) | StreamPointer::View(ptr) => pls_reader_free(ptr),
                StreamPointer::Udp(ptr) => pls_udp_follow_free(ptr),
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
pub struct OpenReaderTask {
    handle: Arc<PoolHandle>,
    detached: Option<DetachedReadSource>,
    finite: bool,
    kind: u32,
    value: u64,
    tags: Vec<String>,
    view: bool,
}

impl OpenReaderTask {
    fn capture(&self) -> std::result::Result<DetachedReadSource, FeedFailure> {
        let mut source = MaybeUninit::uninit();
        let mut error = ptr::null_mut();
        let status = unsafe {
            pls_internal_pool_capture_read_source(self.handle.ptr, source.as_mut_ptr(), &mut error)
        };
        if status != 0 {
            return Err(FeedFailure(error as usize));
        }
        Ok(unsafe { source.assume_init() })
    }

    fn open(
        &self,
        source: Option<&DetachedReadSource>,
    ) -> std::result::Result<Stream, FeedFailure> {
        let tags = text_spans(&self.tags);
        let options = pls_read_options_t {
            struct_size: std::mem::size_of::<pls_read_options_t>() as u32,
            start_kind: self.kind,
            start_value: self.value,
            tags: tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut out = ptr::null_mut();
        let mut error = ptr::null_mut();
        let status = unsafe {
            if let Some(source) = source {
                (source.open)(source.context, &options, !self.finite, &mut out, &mut error)
            } else {
                let open = if self.finite {
                    pls_pool_fetch
                } else {
                    pls_pool_follow
                };
                open(self.handle.ptr, &options, &mut out, &mut error)
            }
        };
        if status != 0 {
            return Err(FeedFailure(error as usize));
        }
        let pointer = if self.view {
            StreamPointer::View(out)
        } else {
            StreamPointer::Json(out)
        };
        Ok(Stream {
            state: stream_state(
                pointer,
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                !self.handle.remote,
            ),
        })
    }
}

impl Task for OpenReaderTask {
    type Output = std::result::Result<Stream, FeedFailure>;
    type JsValue = Stream;

    fn compute(&mut self) -> Result<Self::Output> {
        let source = match self.detached.take() {
            Some(source) => source,
            None => {
                let _operation = self
                    .handle
                    .operation
                    .lock()
                    .map_err(|_| Error::from_reason("pool operation lock poisoned"))?;
                match self.capture() {
                    Ok(source) => source,
                    Err(error) => return Ok(Err(error)),
                }
            }
        };
        Ok(self.open(Some(&source)))
    }

    fn resolve(&mut self, env: Env, output: Self::Output) -> Result<Stream> {
        resolve_reader(env, output)
    }
}

fn resolve_reader(env: Env, output: std::result::Result<Stream, FeedFailure>) -> Result<Stream> {
    match output {
        Ok(stream) => Ok(stream),
        Err(error) => Err(error.into_error(env)?),
    }
}

fn stream_state(
    pointer: StreamPointer,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))] local: bool,
) -> std::sync::Mutex<StreamState> {
    std::sync::Mutex::new(StreamState {
        handle: Some(Arc::new(StreamHandle {
            pointer,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            local,
            reading: std::sync::atomic::AtomicBool::new(false),
            cancelled: std::sync::atomic::AtomicBool::new(false),
            finished: std::sync::atomic::AtomicBool::new(false),
            interrupted: std::sync::atomic::AtomicBool::new(false),
            udp_job: std::sync::Mutex::new(0),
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
        let mut out = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        match unsafe { pls_stream_next_wait(ptr, u64::MAX, &mut out, &mut err) } {
            1 => Ok(Some(copy_json_buf(out))),
            2 | 3 => Ok(None),
            _ => Err(take_error(env, err)?),
        }
    }

    #[napi(ts_return_type = "StreamWait | Promise<StreamWait>")]
    pub fn next_json_wait(
        &self,
        env: Env,
        timeout_ms: Either<u32, BigInt>,
        take_ready_batch: Option<bool>,
    ) -> Result<Either<StreamWait, napi::JsObject>> {
        let timeout_ms = to_u64(timeout_ms, "timeout_ms")?;
        let read = stream_read(&self.state)?;
        let mut task = StreamReadTask {
            read,
            timeout_ms,
            count: 1,
        };
        if let StreamPointer::View(ptr) = task.read.handle.pointer {
            let mut owners = [ptr::null(); 16];
            let mut count = 0;
            let mut error = ptr::null_mut();
            let status = unsafe {
                if let Some(batch) = take_ready_batch
                    .filter(|enabled| *enabled)
                    .and_then(|_| ready_views())
                {
                    batch(
                        ptr,
                        owners.len(),
                        owners.as_mut_ptr(),
                        &mut count,
                        &mut error,
                    )
                } else {
                    let status =
                        pls_internal_reader_try_next_view(ptr, owners.as_mut_ptr(), &mut error);
                    count = usize::from(status == 1);
                    status
                }
            };
            if status != 0 {
                let bytes = match count {
                    0 => None,
                    1 => Some(StreamPayload::View(views::Owned::new(owners[0]))),
                    _ => Some(StreamPayload::Views(
                        owners
                            .into_iter()
                            .take(count)
                            .map(views::Owned::new)
                            .collect(),
                    )),
                };
                let output = StreamReadOutput {
                    status,
                    bytes,
                    error: error as usize,
                };
                return task.resolve(env, output).map(Either::A);
            }
        }
        schedule_stream_read(env, task.read, timeout_ms, 1, &self.state).map(Either::B)
    }

    #[napi(ts_return_type = "Promise<StreamWait>")]
    pub fn next_many_wait(
        &self,
        env: Env,
        timeout_ms: Either<u32, BigInt>,
        count: u32,
    ) -> Result<napi::JsObject> {
        if count == 0 {
            return Err(pool_error(env, "Usage", "batch size must be positive"));
        }
        schedule_stream_read(
            env,
            stream_read(&self.state)?,
            to_u64(timeout_ms, "timeout_ms")?,
            count as usize,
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

#[napi(object, object_from_js = false)]
pub struct StreamWait {
    pub status: u32,
    pub message: Option<Buffer>,
    pub event: Option<UdpEvent>,
    pub view: Option<views::NativeView>,
    pub views: Option<Vec<views::NativeView>>,
}

pub struct StreamReadTask {
    read: ReadLease,
    timeout_ms: u64,
    count: usize,
}

enum StreamPayload {
    Json(Vec<u8>),
    Udp(Box<UdpEvent>),
    View(views::Owned),
    Views(Vec<views::Owned>),
}

pub struct StreamReadOutput {
    status: i32,
    bytes: Option<StreamPayload>,
    error: usize,
}
impl Drop for StreamReadOutput {
    fn drop(&mut self) {
        if self.error != 0 {
            unsafe { pls_error_free(self.error as *mut pls_error_t) };
        }
    }
}

fn stream_completion(
    env: Env,
    handle: &Arc<StreamHandle>,
    state: &std::sync::Mutex<StreamState>,
) -> Result<(completion::Completion, napi::JsObject)> {
    let existing = state.lock().unwrap().channel.clone();
    let channel = if let Some(channel) = existing {
        channel
    } else {
        let handle = Arc::downgrade(handle);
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
    channel.promise(env)
}

// The absolute budget starts before queueing. Idle rotations retain the same
// lease; only completion on the environment thread permits the next read.
fn schedule_stream_read(
    env: Env,
    read: ReadLease,
    timeout_ms: u64,
    count: usize,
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
    let (deferred, promise) = stream_completion(env, &read.handle, state)?;
    let mut state = Some((
        deferred,
        StreamReadTask {
            read,
            timeout_ms,
            count,
        },
    ));
    waits::submit(
        worker,
        true,
        Box::new(move |slice_ms| {
            let (_, task) = state.as_mut().expect("pending read");
            // Keep the ready probe nonblocking. After it, the local C reader
            // owns the full deadline and wakes promptly on cancellation.
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            let slice_ms = if slice_ms != 0 && task.read.handle.local {
                u64::MAX
            } else {
                slice_ms
            };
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
        if let StreamPointer::Udp(ptr) = self.read.handle.pointer {
            return read_udp(ptr, self.timeout_ms);
        }
        if let StreamPointer::View(ptr) = self.read.handle.pointer {
            if self.count > 1 {
                let mut owners = Vec::new();
                owners
                    .try_reserve_exact(self.count)
                    .map_err(|error| Error::from_reason(error.to_string()))?;
                let mut count = 0;
                let mut error = ptr::null_mut();
                let status = unsafe {
                    pls_view_stream_next(
                        ptr,
                        self.timeout_ms,
                        self.count,
                        usize::MAX,
                        owners.as_mut_ptr(),
                        &mut count,
                        &mut error,
                    )
                };
                // C initializes exactly the reported number of owners.
                unsafe { owners.set_len(count) };
                return Ok(StreamReadOutput {
                    status,
                    bytes: (status == 1).then(|| {
                        StreamPayload::Views(owners.into_iter().map(views::Owned::new).collect())
                    }),
                    error: error as usize,
                });
            }
            let mut owner = ptr::null();
            let mut count = 0;
            let mut error = ptr::null_mut();
            let status = unsafe {
                pls_view_stream_next(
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
                error: error as usize,
            });
        }
        let StreamPointer::Json(ptr) = self.read.handle.pointer else {
            unreachable!();
        };
        let mut buf = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        let status = unsafe { pls_stream_next_wait(ptr, self.timeout_ms, &mut buf, &mut err) };
        let buf = NativeBuf(buf);
        Ok(StreamReadOutput {
            status,
            bytes: (status == 1).then(|| StreamPayload::Json(buf.copy_bytes())),
            error: err as usize,
        })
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
            return Err(take_error(env, error as *mut pls_error_t)?);
        }
        let mut result = StreamWait {
            status: output.status as u32,
            message: None,

            event: None,
            view: None,
            views: None,
        };
        if output.status == 1 {
            match output.bytes.take().expect("item owns payload") {
                StreamPayload::Json(bytes) => result.message = Some(Buffer::from(bytes)),
                StreamPayload::View(owner) => {
                    result.view = Some(views::NativeView::new(env, owner)?)
                }
                StreamPayload::Views(owners) => {
                    result.views = Some(
                        owners
                            .into_iter()
                            .map(|owner| views::NativeView::new(env, owner))
                            .collect::<Result<Vec<_>>>()?,
                    );
                }
                StreamPayload::Udp(event) => result.event = Some(*event),
            }
        }
        Ok(result)
    }
}

#[napi]
pub struct UdpClient {
    ptr: *mut pls_udp_client_t,
}

#[napi]
impl UdpClient {
    #[napi(constructor)]
    pub fn new(env: Env, endpoint: String) -> Result<Self> {
        let endpoint = CString::new(endpoint)
            .map_err(|_| Error::new(Status::InvalidArg, "endpoint contains NUL"))?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let rc = unsafe { pls_udp_client_new(endpoint.as_ptr(), &mut out, &mut err) };
        if rc != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(Self { ptr: out })
    }

    #[napi(js_name = "openPool")]
    pub fn open_pool(
        &self,
        env: Env,
        pool_name: String,
        source: Option<String>,
    ) -> Result<UdpPool> {
        let pool_name = CString::new(pool_name)
            .map_err(|_| Error::new(Status::InvalidArg, "pool_name contains NUL"))?;
        let mut out = ptr::null_mut();
        let mut err = ptr::null_mut();
        let source = source
            .map(CString::new)
            .transpose()
            .map_err(|_| Error::new(Status::InvalidArg, "source contains NUL"))?;
        let rc = unsafe {
            pls_internal_udp_client_open_pool(
                self.ptr,
                pool_name.as_ptr(),
                source.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
                &mut out,
                &mut err,
            )
        };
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
            unsafe { pls_udp_client_free(self.ptr) };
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
    ptr: *mut pls_udp_pool_t,
}

// SAFETY: The C wrapper owns an immutable Rust UdpPool. Its send and follow
// methods only use shared references, and the Arc keeps the C allocation alive
// through worker tasks even if JavaScript closes or drops its pool wrapper.
unsafe impl Send for UdpPoolHandle {}
unsafe impl Sync for UdpPoolHandle {}

impl Drop for UdpPoolHandle {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { pls_udp_pool_free(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

impl UdpPool {
    fn pool_ptr(&self) -> Result<*mut pls_udp_pool_t> {
        self.handle
            .as_ref()
            .map(|handle| handle.ptr)
            .ok_or_else(|| Error::new(Status::GenericFailure, "UDP pool is closed"))
    }
}

#[napi]
impl UdpPool {
    #[napi]
    pub fn feed_view(&self, env: Env, view: &views::NativeView, apply_source: bool) -> Result<()> {
        let pool = self.pool_ptr()?;
        let mut err = ptr::null_mut();
        if unsafe { pls_internal_udp_pool_feed_view(pool, view.pointer(), apply_source, &mut err) }
            != 0
        {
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
        let options = pls_feed_options_t {
            struct_size: std::mem::size_of::<pls_feed_options_t>() as u32,
            durability: durability as u32,
            tags: c_tags.as_ptr(),
            tags_len: tags.len(),
        };
        let mut err = ptr::null_mut();
        if unsafe {
            pls_udp_pool_feed_json(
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
        tags: Vec<String>,
    ) -> Result<AsyncTask<UdpFollowTask>> {
        let start_value = to_u64(start_value, "start_value")?;
        Ok(AsyncTask::new(UdpFollowTask {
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
            unsafe { pls_udp_follow_free(self.follow as *mut pls_udp_follow_t) };
        }
        if self.error != 0 {
            unsafe { pls_error_free(self.error as *mut pls_error_t) };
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
        let options = pls_read_options_t {
            struct_size: std::mem::size_of::<pls_read_options_t>() as u32,
            start_kind: self.start_kind,
            start_value: self.start_value,
            tags: c_tags.as_ptr(),
            tags_len: self.tags.len(),
        };
        let open = if self.live {
            pls_udp_pool_follow
        } else {
            pls_udp_pool_fetch
        };
        let status = unsafe { open(self.pool.ptr, &options, &mut follow, &mut err) };
        Ok(UdpFollowOpenResult {
            status,
            follow: follow as usize,
            error: err as usize,
        })
    }

    fn resolve(&mut self, env: Env, mut output: Self::Output) -> Result<Self::JsValue> {
        if output.status != 0 {
            let error = std::mem::replace(&mut output.error, 0);
            return Err(take_error(env, error as *mut pls_error_t)?);
        }
        let follow = std::mem::replace(&mut output.follow, 0);
        Ok(UdpFollow {
            state: stream_state(
                StreamPointer::Udp(follow as *mut pls_udp_follow_t),
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                false,
            ),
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
                views: None,
                message: None,
            });
        }
        let mut task = StreamReadTask {
            read: stream_read(&self.state)?,
            timeout_ms: to_u64(timeout_ms, "timeout_ms")?,
            count: 1,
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
        udp_wait::start(env, &self.state, to_u64(timeout_ms, "timeout_ms")?)
    }

    #[napi]
    pub fn interrupt_read(&self) {
        if let Some(handle) = self.state.lock().unwrap().handle.clone() {
            udp_wait::interrupt(&handle);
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

fn read_udp(ptr: *mut pls_udp_follow_t, timeout: u64) -> Result<StreamReadOutput> {
    let mut event: pls_udp_event_t = unsafe { std::mem::zeroed() };
    let mut error = ptr::null_mut();
    let mut owner = ptr::null();
    let status =
        unsafe { pls_udp_follow_next_view(ptr, timeout, &mut event, &mut owner, &mut error) };
    udp_output(status, &event, owner, error)
}

fn udp_output(
    status: i32,
    event: &pls_udp_event_t,
    owner: *const views::Owner,
    error: *mut pls_error_t,
) -> Result<StreamReadOutput> {
    let bytes = if status != 1 {
        None
    } else if owner.is_null() {
        Some(StreamPayload::Udp(Box::new(udp_metadata(event)?)))
    } else {
        Some(StreamPayload::View(views::Owned::new(owner)))
    };
    Ok(StreamReadOutput {
        status,
        bytes,
        error: error as usize,
    })
}

fn udp_metadata(event: &pls_udp_event_t) -> Result<UdpEvent> {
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
struct NativeBuf(pls_buf_t);

// SAFETY: This is an exclusively owned byte allocation, with no JS references.
// A worker may move it to the environment thread; only the final owner frees it.
unsafe impl Send for NativeBuf {}

impl Drop for NativeBuf {
    fn drop(&mut self) {
        unsafe { pls_buf_free(&mut self.0) };
    }
}

impl NativeBuf {
    fn copy_bytes(self) -> Vec<u8> {
        if self.0.len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(self.0.data, self.0.len) }.to_vec()
        }
    }
}

// Compact serialized JSON before JS retains it. Release measurements show no
// speed gain from transferring these buffers and higher retained memory for
// small JSON.
fn copy_json_buf(buf: pls_buf_t) -> Buffer {
    Buffer::from(NativeBuf(buf).copy_bytes())
}

fn take_error(env: Env, err: *mut pls_error_t) -> Result<Error> {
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
    unsafe { pls_error_free(err) };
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
            unsafe { pls_error_free(self.error as *mut pls_error_t) }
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
        let read = pls_read_options_t {
            struct_size: std::mem::size_of::<pls_read_options_t>() as u32,
            start_kind: 2,
            start_value: self.seq,
            tags: ptr::null(),
            tags_len: 0,
        };
        let mut stream = ptr::null_mut();
        let rc = unsafe { pls_pool_fetch(self.handle.ptr, &read, &mut stream, &mut error) };
        let rc = if rc == 0 {
            let mut count = 0;
            let status = unsafe {
                pls_view_stream_next(stream, 0, 1, usize::MAX, &mut owner, &mut count, &mut error)
            };
            unsafe { pls_reader_free(stream) };
            if status == 1 { 0 } else { -1 }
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
        return Err(take_error(env, err as *mut pls_error_t)?);
    }
    views::NativeView::new(
        env,
        output
            .owner
            .take()
            .ok_or_else(|| Error::from_reason("native operation returned no owner"))?,
    )
}
