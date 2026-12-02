#![cfg(any(target_os = "macos", target_os = "linux"))]

use plasmite::api::internal::{LocalPoolTransport, SerialDecoder, SerialEvent, decode_device_feed};
use plasmite::api::{Cursor, CursorResult, Feed, LocalClient, PoolOptions, PoolRef};
use serde_json::json;
use std::ffi::CStr;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[allow(dead_code, unused_imports)]
mod support;

use support::cli::KillOnDrop;

#[test]
fn serial_bridge_accepts_1khz_readings_and_sends_only_new_commands() {
    let dir = tempfile::tempdir().unwrap();
    let client = LocalClient::new().with_pool_dir(dir.path());
    let options = PoolOptions::new(1024 * 1024);
    let readings = client
        .create_pool(&PoolRef::name("readings"), options.clone())
        .unwrap();
    let mut commands = client
        .create_pool(&PoolRef::name("commands"), options)
        .unwrap();
    commands.feed(&json!({"old": true}), Feed::new()).unwrap();

    let (mut child, mut port, log, logs) = start_bridge(dir.path());

    commands
        .feed(&json!({"too_big": "x".repeat(600)}), Feed::new())
        .unwrap();
    let raw_command = decode_device_feed(&[0, 0xde, 0xad], None, &[]).unwrap();
    commands.feed_view(&raw_command, Feed::new()).unwrap();
    commands.feed(&json!({"op":"sample"}), Feed::new()).unwrap();
    let mut cursor = Cursor::new();
    for _ in 0..3 {
        cursor.next(&commands).unwrap();
    }
    let CursorResult::Message(stored) = cursor.next(&commands).unwrap() else {
        panic!("missing command")
    };
    let mut decoder = SerialDecoder::default();
    assert_eq!(serial_reply(&mut port, &mut decoder), [0, 0xde, 0xad]);
    let mut expected = stored.payload;
    expected.push(b'\n');
    assert_eq!(serial_reply(&mut port, &mut decoder), expected);

    let started = Instant::now();
    for tick in 0u64..1000 {
        let remaining =
            (started + Duration::from_millis(tick)).saturating_duration_since(Instant::now());
        thread::sleep(remaining);
        let mut body = [0; 17];
        body[1..9].copy_from_slice(&tick.to_be_bytes());
        body[9..].fill(42);
        let encoded = device_frame(&body);
        if tick == 500 {
            let mut bad = encoded.clone();
            let nonzero = bad.len() - 2;
            bad[nonzero] ^= 0x80;
            if bad[nonzero] == 0 {
                bad[nonzero] = 1;
            }
            port.write_all(&bad).unwrap();
            port.write_all(&device_frame(br#"{"data":{"id":-9223372036854775809}}"#))
                .unwrap();
            port.write_all(&device_frame(br#"{"data":{},"tags":[""]}"#))
                .unwrap();
        }
        port.write_all(&encoded).unwrap();
    }
    port.write_all(&device_frame(
        br#"{"data":{"end":true},"tags":["site","imu","site"]}"#,
    ))
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while readings.bounds().unwrap().newest_seq != Some(1001) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(readings.bounds().unwrap().newest_seq, Some(1001));
    let mut read = readings.fetch(plasmite::api::Read::new()).unwrap();
    for (tick, reading) in read.by_ref().take(1000).enumerate() {
        let reading = reading.unwrap();
        assert_eq!(reading.tags().unwrap(), ["imu"]);
        assert_eq!(reading.source(), Some("imu-port"));
        let raw = reading.field("bytes").unwrap().unwrap().span().unwrap();
        assert_eq!(&raw[..8], &(tick as u64).to_be_bytes());
        assert_eq!(&raw[8..], &[42; 8]);
    }
    let last = read.next().unwrap().unwrap();
    assert_eq!(last.tags().unwrap(), ["site", "imu", "site", "imu"]);
    assert_eq!(last.data().unwrap()["end"], true);
    let mut descriptor = libc::pollfd {
        fd: port.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    assert_eq!(
        unsafe { libc::poll(&mut descriptor, 1, 100) },
        0,
        "reading echoed as a command"
    );
    drop(port);
    let mut reported = Vec::new();
    while let Ok(line) = log.recv_timeout(Duration::from_secs(5)) {
        reported.push(line);
    }
    assert!(
        reported
            .iter()
            .any(|line| line.contains("readings=1001, discarded=3, commands=2, oversized=1")),
        "{reported:?}"
    );
    assert!(
        !child.0.wait().unwrap().success(),
        "disconnect should report an I/O error"
    );
    logs.join().unwrap();
}

#[test]
fn serial_bridge_keeps_reading_after_an_oversized_frame() {
    let dir = tempfile::tempdir().unwrap();
    let client = LocalClient::new().with_pool_dir(dir.path());
    let readings = client
        .create_pool(&PoolRef::name("readings"), PoolOptions::new(32768))
        .unwrap();
    drop(
        client
            .create_pool(&PoolRef::name("commands"), PoolOptions::new(32768))
            .unwrap(),
    );
    let (mut child, mut port, log, logs) = start_bridge(dir.path());

    let oversized = vec![0; 30_000];
    port.write_all(&device_frame(&oversized)).unwrap();
    let accepted = vec![0; 7_000];
    let frame = device_frame(&accepted);
    port.write_all(&[frame.as_slice(), frame.as_slice()].concat())
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while readings.bounds().unwrap().newest_seq != Some(2) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(readings.bounds().unwrap().newest_seq, Some(2));
    drop(port);
    let reported: Vec<_> = log.iter().collect();
    assert!(
        reported
            .iter()
            .any(|line| line.contains("readings=2, discarded=1")),
        "{reported:?}"
    );
    assert!(!child.0.wait().unwrap().success());
    logs.join().unwrap();
}

#[test]
fn an_idle_serial_bridge_wakes_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let client = LocalClient::new().with_pool_dir(dir.path());
    for name in ["readings", "commands"] {
        client
            .create_pool(&PoolRef::name(name), PoolOptions::new(65536))
            .unwrap();
    }
    let (mut child, _port, _log, logs) = start_bridge(dir.path());
    // The bridge has announced readiness and can be blocked in its work wait.
    // SAFETY: This process owns the child and has not reaped it.
    assert_eq!(
        unsafe { libc::kill(child.0.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    assert!(
        support::cli::wait_within(&mut child.0, Duration::from_secs(2), "serial shutdown")
            .success()
    );
    logs.join().unwrap();
}

fn start_bridge(
    directory: &std::path::Path,
) -> (
    KillOnDrop,
    File,
    mpsc::Receiver<String>,
    thread::JoinHandle<()>,
) {
    let mut master = -1;
    let mut slave = -1;
    let mut path = [0; 1024];
    // openpty returns two owned descriptors and writes the slave's path.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                path.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    let port = unsafe { File::from_raw_fd(master) };
    let slave = unsafe { File::from_raw_fd(slave) };
    // The bridge must not inherit the controller descriptor or see its own data.
    for fd in [port.as_raw_fd(), slave.as_raw_fd()] {
        assert_ne!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            -1
        );
    }
    let path = unsafe { CStr::from_ptr(path.as_ptr()) }.to_str().unwrap();
    let endpoint = format!("serial://{path}");
    let mut child = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_plasmite"))
            .arg("--dir")
            .arg(directory)
            .args([
                "--source",
                "imu-port",
                "bridge",
                &endpoint,
                "--into",
                "readings",
                "--commands",
                "commands",
                "--tag",
                "imu",
                "--baud",
                "115200",
            ])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = child.0.stderr.take().unwrap();
    let (lines, log) = mpsc::channel();
    let logs = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let first = log.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(first.contains("Serial bridge listening"), "{first}");
    drop(slave);

    (child, port, log, logs)
}

fn serial_reply(port: &mut File, decoder: &mut SerialDecoder) -> Vec<u8> {
    loop {
        let mut descriptor = libc::pollfd {
            fd: port.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        assert_eq!(
            unsafe { libc::poll(&mut descriptor, 1, 2_000) },
            1,
            "no serial response"
        );
        let mut byte = [0];
        port.read_exact(&mut byte).unwrap();
        match decoder.push(byte[0]) {
            Some(SerialEvent::Body(payload)) => return payload,
            Some(SerialEvent::Discarded) => panic!("bridge returned a malformed frame"),
            None => {}
        }
    }
}

fn device_frame(body: &[u8]) -> Vec<u8> {
    let mut checksum = !0u32;
    for &byte in body {
        checksum ^= u32::from(byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0x82f6_3b78 } else { 0 };
        }
    }
    let checked = [body, &(!checksum).to_be_bytes()].concat();
    let mut encoded = Vec::new();
    for run in checked.split(|&byte| byte == 0) {
        assert!(run.len() < 254);
        encoded.push((run.len() + 1) as u8);
        encoded.extend_from_slice(run);
    }
    encoded.push(0);
    encoded
}
