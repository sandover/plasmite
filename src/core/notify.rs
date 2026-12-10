//! Best-effort local pool notifications. Readers always verify committed
//! storage and their own position after a wake-up or a timeout.

use std::io;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::time::Duration;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(any(target_os = "linux", windows))]
pub(crate) const FLAG_CHECK: Duration = Duration::from_millis(50);
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) const RECOVERY_CHECK: Duration = Duration::from_secs(1);

/// Callers own the cancellation operation, so they can wake a parked local
/// reader. The flag also serves remote readers and older notification backends.
#[derive(Debug, Default)]
#[doc(hidden)]
pub struct CancelSignal {
    #[cfg(target_os = "macos")]
    address: std::sync::OnceLock<Arc<ArmedWait>>,
    flag: Arc<std::sync::atomic::AtomicBool>,
    changed: tokio::sync::Notify,
    #[cfg(target_os = "linux")]
    event: std::sync::atomic::AtomicU32,
    #[cfg(windows)]
    event: std::sync::OnceLock<Option<std::os::windows::io::OwnedHandle>>,
}

impl CancelSignal {
    pub(crate) fn flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub(crate) async fn cancelled(&self) {
        let notified = self.changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !self.is_cancelled() {
            notified.await;
        }
    }

    pub fn cancel(&self) {
        #[cfg(target_os = "macos")]
        if !self.flag.swap(true, Ordering::SeqCst)
            && let Some(wait) = self.address.get()
            && wait.armed.load(Ordering::SeqCst)
        {
            wait.watch.wake();
            if wait.armed.load(Ordering::Acquire) {
                // The first wake can beat the park. Retry off the caller's thread
                // until this reader leaves its wait, even if it was descheduled.
                let wait = Arc::clone(wait);
                let _ = std::thread::Builder::new()
                    .name("plasmite-cancel".into())
                    .spawn(move || {
                        while wait.armed.load(Ordering::Acquire) {
                            std::thread::sleep(Duration::from_micros(250));
                            if wait.armed.load(Ordering::Acquire) {
                                wait.watch.wake();
                            }
                        }
                    });
            }
        }
        #[cfg(not(target_os = "macos"))]
        self.flag.store(true, Ordering::Release);
        self.changed.notify_waiters();
        #[cfg(target_os = "linux")]
        linux::cancel(&self.event);
        #[cfg(windows)]
        if let Some(event) = self.event.get_or_init(windows::cancel_event) {
            windows::signal(event);
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn bind(&self, watch: &Arc<super::pool::ProgressWatch>) {
        self.address.get_or_init(|| {
            Arc::new(ArmedWait {
                watch: watch.clone(),
                armed: std::sync::atomic::AtomicBool::new(false),
            })
        });
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn wait(
        &self,
        watch: &super::pool::ProgressWatch,
        expected: u64,
        timeout: Duration,
    ) -> Result<WaitOutcome, NotifyError> {
        let armed = &self.address.get().expect("bound pool wait").armed;
        // Either cancellation sees an armed reader, or the reader sees the
        // cancelled flag before parking. Sequential consistency orders the pair.
        armed.store(true, Ordering::SeqCst);
        let result = if self.flag.load(Ordering::SeqCst) {
            Ok(WaitOutcome::Signaled)
        } else {
            watch.wait(expected, timeout)
        };
        armed.store(false, Ordering::Release);
        result
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug)]
struct ArmedWait {
    watch: Arc<super::pool::ProgressWatch>,
    armed: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
// The polling fallback keeps this shared result type but cannot produce semaphore events.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
pub(crate) enum WaitOutcome {
    Signaled,
    TimedOut,
}

#[derive(Debug)]
pub(crate) enum NotifyError {
    Unavailable,
    // Native Unix notification operations can report operating-system errors.
    #[cfg_attr(not(any(unix, windows)), allow(dead_code))]
    Io(io::Error),
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn plasmite_address_wait_available() -> libc::c_int;
    fn plasmite_address_wait(address: *mut u64, expected: u64, timeout_ns: u64) -> libc::c_int;
    fn plasmite_address_wake_all(address: *mut u64) -> libc::c_int;
}

pub(crate) fn shared_address_available() -> bool {
    #[cfg(test)]
    if FORCE_UNAVAILABLE.load(Ordering::SeqCst) {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAILABLE.get_or_init(|| unsafe { plasmite_address_wait_available() != 0 })
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        true
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn wait_address(
    word: &AtomicU64,
    expected: u64,
    timeout: Duration,
) -> Result<WaitOutcome, NotifyError> {
    if word.load(Ordering::Acquire) != expected {
        return Ok(WaitOutcome::Signaled);
    }
    if timeout.is_zero() {
        return Ok(WaitOutcome::TimedOut);
    }
    let nanos = timeout.as_nanos().min(u64::MAX as u128) as u64;
    let result = unsafe { plasmite_address_wait(word.as_ptr(), expected, nanos) };
    if result >= 0 {
        return Ok(WaitOutcome::Signaled);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ETIMEDOUT) => Ok(WaitOutcome::TimedOut),
        Some(libc::EINTR) => Ok(WaitOutcome::Signaled),
        _ => Err(map_notify_error_with(error)),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn wake_sequence(word: &AtomicU64) {
    // The reader's bounded check covers any failed hint.
    unsafe { plasmite_address_wake_all(word.as_ptr()) };
}

#[cfg(test)]
pub(crate) fn force_unavailable_for_tests(enabled: bool) {
    FORCE_UNAVAILABLE.store(enabled, Ordering::SeqCst);
}

#[cfg(test)]
static FORCE_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

#[cfg(all(unix, not(target_os = "linux")))]
fn map_notify_error() -> NotifyError {
    map_notify_error_with(io::Error::last_os_error())
}

#[cfg(unix)]
fn map_notify_error_with(err: io::Error) -> NotifyError {
    match err.raw_os_error() {
        Some(code) if code == libc::ENOSYS || code == libc::ENOTSUP => NotifyError::Unavailable,
        _ => NotifyError::Io(err),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod semaphore;
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) use semaphore::{PoolSemaphore, open_for_path, pool_semaphore_name, post_for_name};

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    #[test]
    fn cancellation_retries_a_wake_that_arrives_before_park() {
        if unsafe { plasmite_address_wait_available() } == 0 {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let pool = crate::api::Pool::create(
            temp.path().join("wake.plasmite"),
            crate::api::PoolOptions::new(65536),
        )
        .unwrap();
        let watch = Arc::new(pool.progress_watch().unwrap());
        let signal = CancelSignal::default();
        signal.bind(&watch);
        let armed = &signal.address.get().unwrap().armed;

        // Stop after the waiter arms and checks cancellation, but before it parks.
        let expected = watch.generation();
        armed.store(true, Ordering::SeqCst);
        assert!(!signal.flag.load(Ordering::SeqCst));
        signal.cancel();
        let result = watch.wait(expected, Duration::from_millis(500));
        armed.store(false, Ordering::Release);
        assert_eq!(result.unwrap(), WaitOutcome::Signaled);
    }
}
