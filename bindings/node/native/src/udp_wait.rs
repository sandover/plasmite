//! Complete UDP reads from the native event wait without a worker per reader.
use super::*;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

#[repr(C)]
struct EventResult {
    event: pls_udp_event_t,
    owner: *const views::Owner,
}

#[cfg_attr(windows, link(name = "plasmite2", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pls_internal_async_udp_event(
        follow: *const pls_udp_follow_t,
        timeout: u64,
        token: u64,
        report: extern "C" fn(u64, i32, *const c_void, *mut pls_error_t),
        job: *mut *mut c_void,
        error: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_internal_async_job_free(job: *mut c_void);
}

struct Pending {
    completion: completion::Completion,
    task: StreamReadTask,
}

pub(super) fn start(env: Env, state: &Mutex<StreamState>, timeout: u64) -> Result<napi::JsObject> {
    let read = stream_read(state)?;
    let StreamPointer::Udp(pointer) = read.handle.pointer else {
        unreachable!("UDP reader");
    };
    let handle = read.handle.clone();
    let (completion, promise) = stream_completion(env, &handle, state)?;
    let pending = Box::new(Pending {
        completion,
        task: StreamReadTask {
            read,
            timeout_ms: timeout,
            count: 1,
        },
    });
    let token = Box::into_raw(pending) as u64;
    let mut active = handle.udp_job.lock().unwrap();
    if handle.interrupted.load(Ordering::Acquire) || handle.cancelled.load(Ordering::Acquire) {
        drop(active);
        report(token, 3, ptr::null(), ptr::null_mut());
        return Ok(promise);
    }
    let mut job = ptr::null_mut();
    let mut error = ptr::null_mut();
    // An immediate callback waits for this guard before releasing the job.
    let status = unsafe {
        pls_internal_async_udp_event(pointer, timeout, token, report, &mut job, &mut error)
    };
    *active = job as usize;
    drop(active);
    if status != 0 {
        report(token, -1, ptr::null(), error);
    }
    Ok(promise)
}

pub(super) fn interrupt(handle: &StreamHandle) {
    handle.interrupted.store(true, Ordering::Release);
    release_job(handle);
}

fn release_job(handle: &StreamHandle) {
    let job = std::mem::take(&mut *handle.udp_job.lock().unwrap());
    if job != 0 {
        unsafe { pls_internal_async_job_free(job as *mut c_void) };
    }
}

extern "C" fn report(token: u64, status: i32, value: *const c_void, error: *mut pls_error_t) {
    let Pending {
        completion,
        mut task,
    } = *unsafe { Box::from_raw(token as *mut Pending) };
    release_job(&task.read.handle);
    let output = if status == 7 {
        let result = unsafe { &*value.cast::<EventResult>() };
        udp_output(1, &result.event, result.owner, error)
    } else {
        let status = if status == 3 && !task.read.handle.cancelled.load(Ordering::Acquire) {
            0
        } else {
            status
        };
        Ok(StreamReadOutput {
            status,
            bytes: None,
            error: error as usize,
        })
    };
    completion.resolve(move |env| task.resolve(env, output?));
}
