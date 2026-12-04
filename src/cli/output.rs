//! Render structured CLI output independently of terminal styling.

use clap::ValueEnum;
use plasmite::api::{Error, ErrorKind};
use serde_json::Value;
use std::error::Error as StdError;
use std::fmt;
use std::io::{self, Write};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputMode {
    #[default]
    #[value(name = "pretty")]
    Human,
    Compact,
    Json,
    Yaml,
}

impl OutputMode {
    pub(crate) fn is_structured(self) -> bool {
        matches!(self, Self::Json | Self::Yaml)
    }
}

pub(crate) fn render_output(value: &Value, mode: OutputMode) -> String {
    match mode {
        OutputMode::Yaml => {
            // Quote strings so older YAML readers cannot turn them into dates or booleans.
            let options = serde_saphyr::ser_options! { quote_all: true };
            let body = serde_saphyr::to_string_with_options(value, options)
                .expect("JSON values serialize as YAML");
            format!("---\n{}\n...\n", body.trim_end_matches('\n'))
        }
        OutputMode::Human | OutputMode::Compact | OutputMode::Json => {
            format!(
                "{}\n",
                serde_json::to_string(value).expect("JSON value serializes")
            )
        }
    }
}

// Only a closed stdout is a normal early exit. Input/network errors stay failures.
#[derive(Debug)]
pub(crate) struct StdoutFailure {
    pub(crate) closed: bool,
    source: Box<dyn StdError + Send + Sync>,
}
impl fmt::Display for StdoutFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source.fmt(f)
    }
}
impl StdError for StdoutFailure {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self.source.as_ref())
    }
}
pub(crate) fn stdout_error(source: impl StdError + Send + Sync + 'static) -> Error {
    fn closed(error: &(dyn StdError + 'static)) -> bool {
        error
            .downcast_ref::<io::Error>()
            .is_some_and(|err| err.kind() == io::ErrorKind::BrokenPipe)
            || error.source().is_some_and(closed)
    }
    Error::new(ErrorKind::Io)
        .with_message("failed to write stdout")
        .with_hint("Check the destination of stdout; completed appends remain stored.")
        .with_source(StdoutFailure {
            closed: closed(&source),
            source: Box::new(source),
        })
}

pub(crate) fn write_stdout(bytes: &[u8]) -> Result<(), Error> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(bytes)
        .and_then(|()| stdout.flush())
        .map_err(stdout_error)
}

pub(crate) fn read_available_json_lines(
    reader: &mut plasmite::api::Follow<'_>,
    max_count: usize,
    max_bytes: usize,
) -> Result<plasmite::api::ReadStatus<Vec<Vec<u8>>>, Error> {
    let wait = std::time::Duration::ZERO;
    match reader.poll_cli_json_batch(wait, max_count, max_bytes) {
        // A single frame may exceed the prefetch budget.
        Err(error) if error.kind() == ErrorKind::Usage => {
            reader.poll_cli_json_batch(wait, 1, usize::MAX)
        }
        result => result,
    }
}

pub(crate) fn emit_json_line(
    line: Vec<u8>,
    mode: OutputMode,
    color: crate::ColorMode,
) -> Result<(), Error> {
    if mode == OutputMode::Json {
        return write_json_lines(&[line]);
    }
    let value = serde_json::from_slice(&line).map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("invalid message JSON")
            .with_source(err)
    })?;
    super::output_support::emit_message(value, mode, color)
}

// Let the receiver drain part of a full pipe before starting the next large write.
#[cfg(target_os = "macos")]
fn wait_for_pipe_space() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::OnceLock;

    static QUEUE: OnceLock<Option<OwnedFd>> = OnceLock::new();
    let Some(queue) = QUEUE.get_or_init(|| {
        let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat writes one stat on success.
        if unsafe { libc::fstat(libc::STDOUT_FILENO, status.as_mut_ptr()) } != 0
            || (unsafe { status.assume_init() }.st_mode & libc::S_IFMT) != libc::S_IFIFO
        {
            return None;
        }
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return None;
        }
        // SAFETY: kqueue returned a fresh descriptor owned by this process.
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        let change = libc::kevent {
            ident: libc::STDOUT_FILENO as _,
            filter: libc::EVFILT_WRITE,
            flags: libc::EV_ADD,
            fflags: libc::NOTE_LOWAT,
            data: 48 * 1024,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: kevent reads one initialized change and writes no events here.
        let result = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        (result == 0).then_some(queue)
    }) else {
        return;
    };
    let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
    // Keep the ordinary write path when the reader needs more time to drain.
    let timeout = libc::timespec {
        tv_sec: 0,
        tv_nsec: 5_000_000,
    };
    // SAFETY: kevent may write one event into the supplied buffer.
    unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            std::ptr::null(),
            0,
            event.as_mut_ptr(),
            1,
            &timeout,
        );
    }
}

pub(crate) fn write_json_lines(lines: &[Vec<u8>]) -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    if lines.first().is_some_and(|line| line.len() >= 16 * 1024) {
        wait_for_pipe_space();
    }
    // On Windows, use one contiguous write even for a single record.
    #[cfg(not(windows))]
    if lines.len() < 2 {
        let mut stdout = io::stdout().lock();
        for line in lines {
            stdout.write_all(line).map_err(stdout_error)?;
            stdout.write_all(b"\n").map_err(stdout_error)?;
        }
        return stdout.flush().map_err(stdout_error);
    }
    #[cfg(target_os = "linux")]
    {
        let mut slices: Vec<_> = lines
            .iter()
            .flat_map(|line| [io::IoSlice::new(line), io::IoSlice::new(b"\n")])
            .collect();
        let mut pending = slices.as_mut_slice();
        let mut stdout = io::stdout().lock();
        while !pending.is_empty() {
            match stdout.write_vectored(pending) {
                Ok(0) => return Err(stdout_error(io::Error::from(io::ErrorKind::WriteZero))),
                Ok(count) => io::IoSlice::advance_slices(&mut pending, count),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(stdout_error(error)),
            }
        }
        stdout.flush().map_err(stdout_error)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut output = Vec::with_capacity(lines.iter().map(|line| line.len() + 1).sum());
        for line in lines {
            output.extend_from_slice(line);
            output.push(b'\n');
        }
        write_stdout(&output)
    }
}

pub(crate) fn emit_output(value: Value, mode: OutputMode) -> Result<(), Error> {
    write_stdout(render_output(&value, mode).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stdout_broken_pipe_is_a_normal_exit() {
        let output = stdout_error(io::Error::from(io::ErrorKind::BrokenPipe));
        assert!(crate::is_broken_pipe(&output));
        let input =
            Error::new(ErrorKind::Io).with_source(io::Error::from(io::ErrorKind::BrokenPipe));
        assert!(!crate::is_broken_pipe(&input));
        let failed = stdout_error(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(!crate::is_broken_pipe(&failed));
    }

    #[test]
    fn yaml_preserves_full_width_numbers_and_scalar_types() {
        let value = serde_json::json!({
            "unsigned": u64::MAX, "signed": i64::MIN,
            "float": 1.0, "negative_zero": -0.0,
            "date": "2026-10-12", "boolean_text": "yes", "empty": "",
            "null": null, "array": [], "map": {},
        });
        let output = render_output(&value, OutputMode::Yaml);
        let decoded: Value = yaml_serde::from_str(&output).unwrap();
        assert_eq!(decoded, value);
        assert_eq!(decoded["unsigned"].as_u64(), Some(u64::MAX));
        assert_eq!(decoded["signed"].as_i64(), Some(i64::MIN));
        assert!(decoded["float"].is_f64());
        assert!(
            decoded["negative_zero"]
                .as_f64()
                .unwrap()
                .is_sign_negative()
        );
    }
}
