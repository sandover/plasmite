//! Connect a local serial port to two separate pools.

use super::{CliContext, CommandResult};
use plasmite::api::{Error, ErrorKind};

#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    expect(
        dead_code,
        reason = "the unsupported-platform command rejects all options"
    )
)]
pub(super) struct Options {
    pub endpoint: String,
    pub into: String,
    pub commands: String,
    pub baud: u32,
    pub max_frame: usize,
    pub tags: Vec<String>,
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn run(_options: Options, _context: &CliContext) -> Result<CommandResult, Error> {
    Err(Error::new(ErrorKind::Usage).with_message("serial bridging requires macOS or Linux"))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) use native::run;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod native {
    use super::*;
    use crate::PoolTarget;
    use crate::cli::support::resolve_pool_target;
    use plasmite::api::internal::{
        LocalPoolTransport, SerialDecoder, SerialEvent, decode_device_feed, encode_serial_command,
    };
    use plasmite::api::notify::SharedPoolWaiters;
    use plasmite::api::{Cursor, CursorResult, Durability, Pool};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct Counts {
        readings: u64,
        discarded: u64,
        commands: u64,
        oversized: u64,
    }

    impl Drop for Counts {
        fn drop(&mut self) {
            eprintln!(
                "Serial bridge summary: readings={}, discarded={}, commands={}, oversized={}",
                self.readings, self.discarded, self.commands, self.oversized,
            );
        }
    }

    pub(in crate::cli) fn run(
        options: Options,
        context: &CliContext,
    ) -> Result<CommandResult, Error> {
        if options.max_frame == 0 {
            return Err(usage("--max-frame must be positive"));
        }
        if options.tags.iter().any(String::is_empty) {
            return Err(usage("tags must not contain an empty string"));
        }
        let endpoint = serial_path(&options.endpoint)?;
        let mut readings = local_pool(&options.into, context)?;
        let commands = local_pool(&options.commands, context)?;
        let ring_bytes = readings.header_from_mmap()?.ring_size as usize;
        if identity(readings.path())? == identity(commands.path())? {
            return Err(usage("--into and --commands must name separate pools"));
        }
        let mut port = open_port(&endpoint, options.baud)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (mut wake, notify) = wake_pair().map_err(|error| {
            serial_error(&endpoint, "could not open the serial wake socket", error)
        })?;
        let mut signals = SignalHandlers(Vec::new());
        for signal in [libc::SIGINT, libc::SIGTERM] {
            signals.0.push(
                signal_hook::flag::register(signal, stop.clone()).map_err(|error| {
                    serial_error(&endpoint, "could not install shutdown handler", error)
                })?,
            );
            let writer = notify.try_clone().map_err(|error| {
                serial_error(
                    &endpoint,
                    "could not open the serial shutdown socket",
                    error,
                )
            })?;
            signals.0.push(
                signal_hook::low_level::pipe::register(signal, writer).map_err(|error| {
                    serial_error(&endpoint, "could not install shutdown wake", error)
                })?,
            );
        }
        let start = commands.header_from_mmap()?;
        let (_, _subscription) = SharedPoolWaiters::default().subscribe(
            &commands,
            || Pool::open(commands.path()).map(Arc::new),
            move |_| {
                // A full socket is already readable.
                let _ = (&notify).write(&[1]);
            },
        )?;
        let mut cursor = Cursor::new();
        cursor.seek_to(start.head_off as usize);
        let mut next_seq = start.newest_seq.saturating_add(1);
        let mut decoder = SerialDecoder::default();
        let mut counts = Counts::default();
        let mut buffer = [0; 8192];
        let mut pending = Vec::new();
        let mut sent = 0;
        let mut batch = Vec::new();
        eprintln!("Serial bridge listening on {}", endpoint.display());
        while !stop.load(Ordering::Relaxed) {
            let mut active = false;
            match port.read(&mut buffer) {
                Ok(0) => {
                    return Err(serial_error(
                        &endpoint,
                        "serial device disconnected",
                        io::ErrorKind::UnexpectedEof.into(),
                    ));
                }
                Ok(length) => {
                    active = true;
                    let mut batch_bytes = 0usize;
                    for event in buffer[..length]
                        .iter()
                        .filter_map(|&byte| decoder.push(byte))
                    {
                        match event {
                            SerialEvent::Body(body) => match decode_device_feed(
                                &body,
                                context.source.as_deref(),
                                &options.tags,
                            ) {
                                Ok(reading) => {
                                    let width = reading.text_feed_upper_width();
                                    if width > ring_bytes {
                                        counts.discarded += 1;
                                        continue;
                                    }
                                    if batch_bytes.saturating_add(width) > ring_bytes {
                                        publish(&mut readings, &mut batch, &mut counts)?;
                                        batch_bytes = 0;
                                    }
                                    batch_bytes += width;
                                    batch.push(reading);
                                }
                                Err(_) => counts.discarded += 1,
                            },
                            SerialEvent::Discarded => counts.discarded += 1,
                        }
                        if batch.len() == 16 {
                            publish(&mut readings, &mut batch, &mut counts)?;
                            batch_bytes = 0;
                        }
                    }
                    publish(&mut readings, &mut batch, &mut counts)?;
                }
                Err(error) if retry(&error) => {}
                Err(error) => {
                    return Err(serial_error(
                        &endpoint,
                        "could not read serial device",
                        error,
                    ));
                }
            }
            if pending.is_empty() {
                commands.check_current_path()?;
                match cursor.next(&commands)? {
                    CursorResult::Message(record) => {
                        if record.seq > next_seq {
                            return Err(Error::retention_gap(next_seq, record.seq));
                        }
                        if record.seq == next_seq {
                            next_seq += 1;
                            if let Some(frame) = encode_serial_command(record, options.max_frame)? {
                                pending = frame;
                            } else {
                                counts.oversized += 1;
                            }
                        }
                        active = true;
                    }
                    CursorResult::WouldBlock => {}
                    CursorResult::FellBehind => {
                        let oldest = commands.bounds()?.oldest_seq.unwrap_or(next_seq);
                        return Err(Error::retention_gap(next_seq, oldest));
                    }
                }
            }
            if !pending.is_empty() {
                match port.write(&pending[sent..]) {
                    Ok(length) => {
                        sent += length;
                        active |= length != 0;
                        if sent == pending.len() {
                            pending.clear();
                            sent = 0;
                            counts.commands += 1;
                        }
                    }
                    Err(error) if retry(&error) => {}
                    Err(error) => {
                        return Err(serial_error(
                            &endpoint,
                            "could not write serial device",
                            error,
                        ));
                    }
                }
            }
            if !active {
                wait_for_work(&port, &mut wake, !pending.is_empty()).map_err(|error| {
                    serial_error(&endpoint, "could not wait for serial activity", error)
                })?;
            }
        }
        Ok(CommandResult::ok())
    }

    struct SignalHandlers(Vec<signal_hook::SigId>);

    impl Drop for SignalHandlers {
        fn drop(&mut self) {
            for handler in self.0.drain(..) {
                signal_hook::low_level::unregister(handler);
            }
        }
    }

    fn wake_pair() -> io::Result<(UnixStream, UnixStream)> {
        let (reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        writer.set_nonblocking(true)?;
        Ok((reader, writer))
    }

    fn wait_for_work(port: &File, wake: &mut UnixStream, writing: bool) -> io::Result<()> {
        let mut descriptors = [
            libc::pollfd {
                fd: port.as_raw_fd(),
                events: libc::POLLIN | if writing { libc::POLLOUT } else { 0 },
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: Both descriptors stay open and the array is writable.
        if unsafe { libc::poll(descriptors.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(())
            } else {
                Err(error)
            };
        }
        if descriptors[1].revents & libc::POLLIN != 0 {
            let mut buffer = [0; 256];
            // One drain is enough. If a burst fills the socket, the remaining
            // bytes keep it readable on the next idle turn.
            match wake.read(&mut buffer) {
                Ok(_) => {}
                Err(error) if retry(&error) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn publish(
        readings: &mut Pool,
        batch: &mut Vec<plasmite::view::MessageView>,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        if !batch.is_empty() {
            readings.feed_text_batch(batch, Durability::Fast)?;
            counts.readings += batch.len() as u64;
            batch.clear();
        }
        Ok(())
    }

    fn local_pool(input: &str, context: &CliContext) -> Result<Pool, Error> {
        let PoolTarget::LocalPath(path) = resolve_pool_target(input, context.optional_pool_dir())?
        else {
            return Err(usage("serial bridging requires local pools"));
        };
        Pool::open(&path)
    }

    fn identity(path: &Path) -> Result<(u64, u64), Error> {
        let metadata = path
            .metadata()
            .map_err(|error| serial_error(path, "could not identify pool", error))?;
        Ok((metadata.dev(), metadata.ino()))
    }

    fn serial_path(endpoint: &str) -> Result<PathBuf, Error> {
        let file_url = endpoint
            .strip_prefix("serial:///")
            .ok_or_else(|| usage("expected serial:///absolute/device/path"))?;
        let url = url::Url::parse(&format!("file:///{file_url}"))
            .map_err(|_| usage("invalid serial device URL"))?;
        if url.query().is_some()
            || url.fragment().is_some()
            || url.host().is_some()
            || url.path() == "/"
        {
            return Err(usage(
                "expected serial:///absolute/device/path without a query or fragment",
            ));
        }
        url.to_file_path()
            .map_err(|()| usage("invalid serial device path"))
    }

    fn open_port(path: &Path, baud: u32) -> Result<File, Error> {
        let port = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open(path)
            .map_err(|error| serial_error(path, "could not open serial device", error))?;
        let fd = port.as_raw_fd();
        let mut settings = std::mem::MaybeUninit::uninit();
        // termios uses the open terminal descriptor and fills this structure.
        unsafe {
            terminal_call(libc::tcgetattr(fd, settings.as_mut_ptr()), path)?;
            let mut settings = settings.assume_init();
            libc::cfmakeraw(&mut settings);
            settings.c_cflag |= libc::CLOCAL | libc::CREAD;
            settings.c_cflag &= !(libc::CRTSCTS as libc::tcflag_t);
            settings.c_cc[libc::VMIN] = 1;
            settings.c_cc[libc::VTIME] = 0;
            let speed = match baud {
                9_600 => libc::B9600,
                19_200 => libc::B19200,
                38_400 => libc::B38400,
                57_600 => libc::B57600,
                115_200 => libc::B115200,
                230_400 => libc::B230400,
                #[cfg(target_os = "linux")]
                460_800 => libc::B460800,
                #[cfg(target_os = "macos")]
                460_800 => libc::B115200,
                _ => {
                    return Err(usage(
                        "baud must be 9600, 19200, 38400, 57600, 115200, 230400, or 460800",
                    ));
                }
            };
            terminal_call(libc::cfsetspeed(&mut settings, speed), path)?;
            terminal_call(libc::tcsetattr(fd, libc::TCSANOW, &settings), path)?;
            #[cfg(target_os = "macos")]
            if baud == 460_800 {
                // IOKit serial/ioss.h defines IOSSIOSPEED as _IOW('T', 2, speed_t).
                const SET_SPEED: libc::c_ulong =
                    0x8000_5402 | ((std::mem::size_of::<libc::speed_t>() as libc::c_ulong) << 16);
                let speed = baud as libc::speed_t;
                terminal_call(libc::ioctl(fd, SET_SPEED, &speed), path)?;
            }
        }
        Ok(port)
    }

    fn terminal_call(result: libc::c_int, path: &Path) -> Result<(), Error> {
        if result == -1 {
            return Err(serial_error(
                path,
                "could not configure serial device",
                io::Error::last_os_error(),
            ));
        }
        Ok(())
    }

    fn retry(error: &io::Error) -> bool {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
        )
    }

    fn usage(message: &str) -> Error {
        Error::new(ErrorKind::Usage).with_message(message)
    }

    fn serial_error(path: &Path, message: &str, error: io::Error) -> Error {
        Error::new(ErrorKind::Io)
            .with_path(path)
            .with_message(message)
            .with_source(error)
    }
}
