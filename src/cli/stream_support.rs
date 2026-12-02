//! CLI output and cancellation for local, HTTPS and UDP readers.

use super::output::OutputMode;
use crate::RunOutcome;
use plasmite::api::internal::{AsyncHttpRead, AsyncUdpRead, stream_runtime};
use plasmite::api::{Error, Pool, UdpStreamEvent};
use plasmite::notice::Notice;
use serde_json::{Map, json};
use std::time::{Duration, Instant};

const STDOUT_CHECK: Duration = Duration::from_millis(50);

fn wait_for(deadline: Option<Instant>, watch: bool) -> Option<Duration> {
    match (deadline, watch) {
        (Some(deadline), true) => Some(
            deadline
                .saturating_duration_since(Instant::now())
                .min(STDOUT_CHECK),
        ),
        (Some(deadline), false) => Some(deadline.saturating_duration_since(Instant::now())),
        (None, true) => Some(STDOUT_CHECK),
        (None, false) => None,
    }
}

use super::output_support::{emit_error, emit_notice, notice_time_now};

// Redirected output can have a downstream reader, including a socketpair.
fn watches_stdout() -> bool {
    #[cfg(unix)]
    {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat writes one stat to the supplied buffer on success.
        unsafe {
            libc::fstat(libc::STDOUT_FILENO, stat.as_mut_ptr()) == 0
                && stat.assume_init().st_mode & libc::S_IFMT != libc::S_IFREG
                && libc::isatty(libc::STDOUT_FILENO) == 0
        }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn stdout_closed() -> bool {
    #[cfg(unix)]
    {
        let mut output = libc::pollfd {
            fd: libc::STDOUT_FILENO,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: poll receives one initialized descriptor and does not retain it.
        (unsafe { libc::poll(&mut output, 1, 0) } > 0)
            && output.revents & (libc::POLLERR | libc::POLLHUP) != 0
    }
    #[cfg(not(unix))]
    false
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct OutputWatch {
    // Closing this end wakes the helper when follow finishes on its own.
    stop: Option<std::os::unix::net::UnixStream>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl OutputWatch {
    fn start(on_close: impl FnOnce() + Send + 'static) -> Option<Self> {
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;

        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: a successful fstat initializes the supplied buffer.
        if unsafe { libc::fstat(libc::STDOUT_FILENO, stat.as_mut_ptr()) } != 0 {
            return None;
        }
        let kind = unsafe { stat.assume_init() }.st_mode & libc::S_IFMT;
        if !matches!(kind, libc::S_IFIFO | libc::S_IFSOCK) {
            return None;
        }
        let (stop, input) = UnixStream::pair().ok()?;
        #[cfg(target_os = "macos")]
        let socket = if kind == libc::S_IFSOCK {
            Some(watch_socket(input.as_raw_fd())?)
        } else {
            None
        };
        let worker = std::thread::Builder::new()
            .name("plasmite-output".into())
            .spawn(move || {
                #[cfg(target_os = "macos")]
                let closed = match socket {
                    Some(queue) => wait_for_socket_close(queue.as_raw_fd(), input.as_raw_fd()),
                    None => wait_for_pipe_close(input.as_raw_fd()),
                };
                #[cfg(target_os = "linux")]
                let closed = wait_for_pipe_close(input.as_raw_fd());
                if closed {
                    on_close();
                }
            })
            .ok()?;
        Some(Self {
            stop: Some(stop),
            worker: Some(worker),
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for OutputWatch {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn wait_for_pipe_close(stop: libc::c_int) -> bool {
    let mut descriptors = [
        libc::pollfd {
            fd: stop,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: libc::STDOUT_FILENO,
            events: libc::POLLHUP | libc::POLLERR,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: both entries remain valid for the duration of the call.
        let ready = unsafe { libc::poll(descriptors.as_mut_ptr(), 2, -1) };
        if ready < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return descriptors[0].revents == 0;
    }
}

#[cfg(target_os = "macos")]
fn socket_event(fd: libc::c_int, filter: i16, flags: u16) -> libc::kevent {
    libc::kevent {
        ident: fd as libc::uintptr_t,
        filter,
        flags,
        fflags: 0,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

#[cfg(target_os = "macos")]
fn watch_socket(stop: libc::c_int) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // Keep the private event queue in the watcher and close it on setup failure.
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return None;
    }
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(queue) };
    let flags = libc::EV_ADD | libc::EV_CLEAR;
    let changes = [
        socket_event(stop, libc::EVFILT_READ, flags),
        socket_event(libc::STDOUT_FILENO, libc::EVFILT_READ, flags),
    ];
    set_socket_events(queue, &changes).then_some(owned)
}

#[cfg(target_os = "macos")]
fn set_socket_events(queue: libc::c_int, changes: &[libc::kevent]) -> bool {
    // SAFETY: kevent reads the supplied changes. A null event list asks it
    // to return after applying them.
    unsafe {
        libc::kevent(
            queue,
            changes.as_ptr(),
            changes.len() as libc::c_int,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        ) == 0
    }
}

#[cfg(target_os = "macos")]
fn wait_for_socket_close(queue: libc::c_int, stop: libc::c_int) -> bool {
    loop {
        let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
        // SAFETY: kevent can write one event and returns its count.
        let ready = unsafe {
            libc::kevent(
                queue,
                std::ptr::null(),
                0,
                event.as_mut_ptr(),
                1,
                std::ptr::null(),
            )
        };
        if ready != 1 {
            if ready < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            return true;
        }
        let event = unsafe { event.assume_init() };
        if event.ident == stop as libc::uintptr_t {
            return false;
        }
        if event.flags & libc::EV_EOF == 0 {
            continue;
        }
        if event.filter == libc::EVFILT_WRITE {
            return true;
        }
        // Read EOF can mean the peer shut down only its send side. Watch
        // for write EOF, which the kernel also reports if it already happened.
        // Starting with the read filter avoids writable events during output.
        let changes = [
            socket_event(libc::STDOUT_FILENO, libc::EVFILT_READ, libc::EV_DELETE),
            socket_event(
                libc::STDOUT_FILENO,
                libc::EVFILT_WRITE,
                libc::EV_ADD | libc::EV_CLEAR,
            ),
        ];
        if !set_socket_events(queue, &changes) {
            return true;
        }
    }
}

fn report_read_gap(
    error: Error,
    args: &super::stream::FollowArgs,
    context: &super::context::CliContext,
) -> Result<plasmite::api::Read, Error> {
    let (Some(_), Some(next_seq)) = (error.missing(), error.next_seq()) else {
        return Err(error);
    };
    emit_error(&error, context.color_mode(), context.output_mode());
    Ok(plasmite::api::Read::since(plasmite::api::Since::Seq(next_seq)).tags(args.tags.clone()))
}

pub(super) fn follow_local(
    pool: &Pool,
    args: &super::stream::FollowArgs,
    read: plasmite::api::Read,
    context: &super::context::CliContext,
    signal: &mut dyn FnMut(),
) -> Result<RunOutcome, Error> {
    use plasmite::api::ReadStatus;
    let mut options = read.tags(args.tags.clone());
    let watch = watches_stdout();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let output = watch
        .then(|| {
            let cancel = std::sync::Arc::new(plasmite::api::internal::CancelSignal::default());
            let wake = cancel.clone();
            let output = OutputWatch::start(move || wake.cancel())?;
            Some((output, cancel))
        })
        .flatten();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let watch = watch && output.is_none();
    let deadline = args
        .timeout
        .and_then(|duration| Instant::now().checked_add(duration));
    loop {
        let result = (|| {
            let reader = pool.follow(options)?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let reader = if let Some((_, cancel)) = &output {
                reader.with_cli_cancel(cancel.clone())
            } else {
                reader
            };
            let mut reader = reader;
            signal();
            let lookback = args.last.is_some() || args.since.is_some();
            let batch_size = if lookback && deadline.is_none() {
                Some(32)
            } else if cfg!(target_os = "linux")
                && (lookback || args.after.is_some())
                // A filtered nonblocking scan can traverse the remaining history.
                && (deadline.is_none() || args.tags.is_empty())
            {
                // Smaller batches give Linux pipes back to the consumer sooner.
                Some(8)
            } else {
                None
            };
            if let Some(batch_size) = batch_size
                && context.output_mode() == super::output::OutputMode::Json
                && !args.one
            {
                loop {
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline)
                        || (watch && stdout_closed())
                    {
                        return Ok(());
                    }
                    match super::output::read_available_json_lines(
                        &mut reader,
                        batch_size,
                        1024 * 1024,
                    )? {
                        ReadStatus::Message(lines) => super::output::write_json_lines(&lines)?,
                        ReadStatus::Waiting => break,
                        ReadStatus::Complete | ReadStatus::Cancelled => return Ok(()),
                    }
                }
            }
            loop {
                if watch && stdout_closed() {
                    return Ok(());
                }
                let wait = wait_for(deadline, watch);
                if wait == Some(Duration::ZERO) {
                    return Ok(());
                }
                match reader.next_cli_json(wait)? {
                    ReadStatus::Message(line) => {
                        super::output::emit_json_line(
                            line,
                            context.output_mode(),
                            context.color_mode(),
                        )?;
                        if args.one {
                            return Ok(());
                        }
                    }
                    ReadStatus::Waiting => {}
                    ReadStatus::Complete | ReadStatus::Cancelled => return Ok(()),
                }
            }
        })();
        match result {
            Ok(()) => return Ok(RunOutcome::with_code(0)),
            Err(error) => options = report_read_gap(error, args, context)?,
        }
    }
}

pub(super) fn report_udp_skip(
    command: &str,
    pool: &str,
    first: u64,
    last: u64,
    reason: plasmite::api::UdpSkipReason,
    context: &super::context::CliContext,
) {
    emit_notice(
        &Notice {
            kind: "udp-skip".into(),
            time: notice_time_now().unwrap_or_default(),
            cmd: command.into(),
            pool: pool.into(),
            message: format!("UDP server skipped sequences {first} through {last}"),
            details: Map::from_iter([
                ("first_seq".into(), json!(first)),
                ("last_seq".into(), json!(last)),
                ("reason".into(), json!(format!("{reason:?}").to_lowercase())),
            ]),
        },
        context.color_mode(),
        context.output_mode(),
    );
}

struct NetworkWait {
    deadline: Option<tokio::time::Instant>,
    closed: Option<tokio::sync::oneshot::Receiver<()>>,
    poll_output: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    _output: Option<OutputWatch>,
}

impl NetworkWait {
    fn new(args: &super::stream::FollowArgs) -> Self {
        let watch = watches_stdout();
        let (closed, handle) = tokio::sync::oneshot::channel();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let output = watch
            .then(|| {
                OutputWatch::start(move || {
                    let _ = closed.send(());
                })
            })
            .flatten();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let event_driven = output.is_some();
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let event_driven = {
            drop(closed);
            false
        };
        Self {
            deadline: args
                .timeout
                .and_then(|duration| Instant::now().checked_add(duration))
                .map(Into::into),
            closed: event_driven.then_some(handle),
            poll_output: watch && !event_driven,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            _output: output,
        }
    }

    async fn until<T>(
        &mut self,
        operation: impl Future<Output = Result<T, Error>>,
    ) -> Result<Option<T>, Error> {
        let closed = async {
            if let Some(closed) = &mut self.closed {
                let _ = closed.await;
            } else {
                std::future::pending().await
            }
        };
        let timeout = async {
            if let Some(deadline) = self.deadline {
                tokio::time::sleep_until(deadline).await;
            } else {
                std::future::pending().await
            }
        };
        let fallback = async {
            if self.poll_output {
                while !stdout_closed() {
                    tokio::time::sleep(STDOUT_CHECK).await;
                }
            } else {
                std::future::pending().await
            }
        };
        tokio::select! {
            biased;
            _ = closed => Ok(None),
            _ = timeout => Ok(None),
            _ = fallback => Ok(None),
            result = operation => result.map(Some),
        }
    }
}

pub(super) fn follow_udp(
    pool: &plasmite::api::UdpPool,
    args: &super::stream::FollowArgs,
    read: plasmite::api::Read,
    context: &super::context::CliContext,
    signal: &mut dyn FnMut(),
) -> Result<RunOutcome, Error> {
    let mut wait = NetworkWait::new(args);
    stream_runtime()?.block_on(async {
        let mut options = read.tags(args.tags.clone());
        loop {
            let result = async {
                let Some(mut reader) = wait.until(AsyncUdpRead::open(pool, options, true)).await?
                else {
                    return Ok(());
                };
                signal();
                while let Some(Some(event)) = wait.until(reader.next_event()).await? {
                    match event {
                        UdpStreamEvent::Frame(frame) => {
                            super::output::emit_json_line(
                                frame.to_json()?,
                                context.output_mode(),
                                context.color_mode(),
                            )?;
                            if args.one {
                                break;
                            }
                        }
                        UdpStreamEvent::Skip {
                            first,
                            last,
                            reason,
                        } => {
                            report_udp_skip("follow", &args.pool, first, last, reason, context);
                        }
                        UdpStreamEvent::Progress { .. } => {}
                    }
                }
                Ok(())
            }
            .await;
            match result {
                Ok(()) => return Ok(RunOutcome::with_code(0)),
                Err(error) => options = report_read_gap(error, args, context)?,
            }
        }
    })
}

pub(super) fn follow_remote(
    pool: &plasmite::api::RemotePool,
    args: &super::stream::FollowArgs,
    read: plasmite::api::Read,
    context: &super::context::CliContext,
    signal: &mut dyn FnMut(),
) -> Result<RunOutcome, Error> {
    let mut wait = NetworkWait::new(args);
    stream_runtime()?.block_on(async {
        let mut options = read.tags(args.tags.clone());
        loop {
            let result = async {
                let Some(mut reader) = wait.until(AsyncHttpRead::open(pool, options, true)).await?
                else {
                    return Ok(());
                };
                signal();
                while let Some(Some(line)) = wait.until(reader.next_json_line()).await? {
                    if context.output_mode() == OutputMode::Json {
                        super::output::write_stdout(line.as_bytes())?;
                    } else {
                        super::output::emit_json_line(
                            line.into_bytes(),
                            context.output_mode(),
                            context.color_mode(),
                        )?;
                    }
                    if args.one {
                        break;
                    }
                }
                Ok(())
            }
            .await;
            match result {
                Ok(()) => return Ok(RunOutcome::with_code(0)),
                Err(error) => options = report_read_gap(error, args, context)?,
            }
        }
    })
}
