//! CLI output and cancellation for local, HTTPS and UDP readers.

use super::output::OutputMode;
use crate::RunOutcome;
use plasmite::api::{Error, Pool, UdpEvent};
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
    let deadline = args
        .timeout
        .and_then(|duration| Instant::now().checked_add(duration));
    loop {
        let result = (|| {
            let mut reader = pool.follow(options)?;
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

pub(super) fn follow_udp(
    pool: &plasmite::api::UdpPool,
    args: &super::stream::FollowArgs,
    read: plasmite::api::Read,
    context: &super::context::CliContext,
    signal: &mut dyn FnMut(),
) -> Result<RunOutcome, Error> {
    let mut options = read.tags(args.tags.clone());
    let watch = watches_stdout();
    let deadline = args
        .timeout
        .and_then(|duration| Instant::now().checked_add(duration));
    loop {
        let result = (|| {
            let mut reader = pool.follow(options)?;
            signal();
            loop {
                if watch && stdout_closed() {
                    return Ok(());
                }
                let wait = wait_for(deadline, watch);
                if wait == Some(Duration::ZERO) {
                    return Ok(());
                }
                let event = if let Some(wait) = wait {
                    reader.next_event_timeout(wait)?
                } else {
                    reader.next_event()?
                };
                if let Some(event) = event {
                    match event {
                        UdpEvent::Frame(frame) => {
                            super::output::emit_json_line(
                                frame.to_json()?,
                                context.output_mode(),
                                context.color_mode(),
                            )?;
                            if args.one {
                                return Ok(());
                            }
                        }
                        UdpEvent::Skip {
                            first,
                            last,
                            reason,
                        } => {
                            report_udp_skip("follow", &args.pool, first, last, reason, context);
                        }
                        UdpEvent::Progress { .. } => {}
                    }
                } else if reader.is_finished() {
                    return Ok(());
                }
            }
        })();
        match result {
            Ok(()) => return Ok(RunOutcome::with_code(0)),
            Err(error) => options = report_read_gap(error, args, context)?,
        }
    }
}

pub(super) fn follow_remote(
    pool: &plasmite::api::RemotePool,
    args: &super::stream::FollowArgs,
    read: plasmite::api::Read,
    context: &super::context::CliContext,
    signal: &mut dyn FnMut(),
) -> Result<RunOutcome, Error> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let cancel = Arc::new(AtomicBool::new(false));
    let watch = watches_stdout();
    let deadline = args
        .timeout
        .and_then(|duration| Instant::now().checked_add(duration));
    std::thread::scope(|scope| {
        let watcher = (watch || deadline.is_some()).then(|| {
            scope.spawn(|| {
                while !cancel.load(Ordering::Acquire) {
                    let wait = wait_for(deadline, watch).expect("deadline or stdout watch");
                    if wait.is_zero() || (watch && stdout_closed()) {
                        cancel.store(true, Ordering::Release);
                        break;
                    }
                    std::thread::park_timeout(wait);
                }
            })
        });
        let result = (|| {
            let mut options = read.tags(args.tags.clone());
            loop {
                if watcher.is_some() {
                    options = options.cancel(cancel.clone());
                }
                let result = (|| {
                    let mut reader = pool.follow(options)?;
                    signal();
                    while let Some(line) = reader.next_json_line()? {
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
                })();
                match result {
                    Ok(()) => return Ok(RunOutcome::with_code(0)),
                    Err(error) => options = report_read_gap(error, args, context)?,
                }
            }
        })();
        cancel.store(true, Ordering::Release);
        if let Some(watcher) = watcher {
            watcher.thread().unpark();
        }
        result
    })
}
