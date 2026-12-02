//! Full UDP transport over actual server processes and deterministic packet loss.
use plasmite::api::{
    AppendOptions, Durability, ErrorKind, LocalClient, PoolOptions, PoolRef, Read, Since,
    UdpClient, UdpEvent, UdpFollow,
};
use serde_json::json;
use std::{
    fs,
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
#[path = "../src/udp_wire.rs"]
#[expect(
    dead_code,
    reason = "Network tests use a subset of the shared wire codec."
)]
mod wire;
type TestResult = Result<(), Box<dyn std::error::Error>>;
struct Server {
    child: Child,
    _temp: tempfile::TempDir,
    pools: PathBuf,
    address: SocketAddr,
}
impl Server {
    fn start(follow: bool, capacity: usize) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_on(
            follow,
            Some(capacity),
            SocketAddr::from(([127, 0, 0, 1], 0)),
        )
    }
    fn start_on(
        follow: bool,
        capacity: Option<usize>,
        udp_bind: SocketAddr,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let pools = temp.path().join("pools");
        let home = temp.path().join("home");
        fs::create_dir_all(&pools)?;
        fs::create_dir_all(&home)?;
        let client = LocalClient::new().with_pool_dir(&pools);
        client.create_pool(&PoolRef::name("events"), PoolOptions::new(4 * 1024 * 1024))?;
        if udp_bind.is_ipv6() {
            // Preserve the OS error so the IPv6 test can skip hosts without IPv6.
            UdpSocket::bind(udp_bind)?;
        }
        let ready = temp.path().join("ready");
        let log = temp.path().join("server.stderr");
        let mut command = Command::new(env!("CARGO_BIN_EXE_plasmite"));
        command
            .env("HOME", &home)
            .env("APPDATA", &home)
            .env_remove("XDG_CONFIG_HOME")
            .arg("--dir")
            .arg(&pools)
            .args([
                "serve",
                "--bind",
                "127.0.0.1:0",
                "--remote-bind",
                "127.0.0.1:0",
            ])
            .arg("--ready-file")
            .arg(&ready)
            .arg(format!("--udp={udp_bind}"))
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log)?);
        if let Some(capacity) = capacity {
            command.env("PLASMITE_TEST_UDP_SUBSCRIPTION_LIMIT", capacity.to_string());
        } else {
            command.env_remove("PLASMITE_TEST_UDP_SUBSCRIPTION_LIMIT");
        }
        if follow {
            command.arg("--udp-follow");
        }
        let child = command.spawn()?;
        let mut server = Self {
            child,
            _temp: temp,
            pools,
            address: udp_bind,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() {
            assert!(
                server.child.try_wait()?.is_none(),
                "server exited before readiness: {}",
                fs::read_to_string(&log)?
            );
            assert!(Instant::now() < deadline, "server startup timed out");
            thread::sleep(Duration::from_millis(10));
        }
        // Read the port the server bound rather than reserving and releasing
        // one before startup, when another parallel test could acquire it.
        let output = fs::read_to_string(log)?;
        server.address = output
            .lines()
            .find_map(|line| line.strip_prefix("UDP input: ")?.split_whitespace().next())
            .ok_or("server did not report its UDP address")?
            .parse()?;
        Ok(server)
    }
    fn local(&self) -> LocalClient {
        LocalClient::new().with_pool_dir(&self.pools)
    }
    fn udp(&self) -> Result<plasmite::api::UdpPool, Box<dyn std::error::Error>> {
        Ok(UdpClient::new(format!("udp://{}", self.address))?
            .open_pool(&PoolRef::name("events"))?)
    }
    fn append(&self, value: serde_json::Value, time: u64) -> TestResult {
        self.local()
            .open_pool(&PoolRef::name("events"), false)?
            .append_view_with_options(
                &plasmite::view::MessageView::encode(&value, &[])?,
                AppendOptions::new(time, Durability::Fast),
            )?;
        Ok(())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn frame(stream: &mut UdpFollow) -> Result<plasmite::api::Message, Box<dyn std::error::Error>> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(UdpEvent::Frame(frame)) =
            stream.next_event_timeout(Duration::from_millis(50))?
        {
            return Ok(frame);
        }
        assert!(Instant::now() < deadline, "frame did not arrive");
    }
}
#[test]
fn send_live_follow_retains_original_attachment_and_real_identity() -> TestResult {
    let server = Server::start(true, 64)?;
    let udp = server.udp()?;
    let mut stream = udp.follow(Read::new().tags(["site", "test"]))?;
    let invalid = udp.feed(&json!({}), plasmite::api::Feed::new().tags([""]));
    assert_eq!(invalid.unwrap_err().kind(), ErrorKind::Usage);
    udp.feed(
        &json!({"sample":42}),
        plasmite::api::Feed::new().tags(["test", "site", "test"]),
    )?;
    let received = frame(&mut stream)?;
    assert_eq!(received.seq, 1);
    assert!(received.time > 0);
    assert_eq!(received.tags()?, ["test", "site", "test"]);
    assert_eq!(*received.data()?, json!({"sample":42}));
    let stored = server
        .local()
        .open_pool(&PoolRef::name("events"), false)?
        .get(1)?;
    assert_eq!(received.time, stored.time);
    stream.close();
    Ok(())
}
#[test]
fn pool_handle_applies_the_shared_udp_source_rules() -> TestResult {
    let server = Server::start(true, 64)?;
    let reference = format!("udp://{}/events", server.address);
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/conformance/udp-source.json"))?;
    for source in cases["invalid_sources"].as_array().unwrap() {
        let result = plasmite::Pool::options()
            .source(source.as_str().unwrap())
            .open(reference.as_str());
        assert!(matches!(result, Err(err) if err.kind() == ErrorKind::Usage));
    }
    let source = cases["source"].as_str().unwrap();
    let pool = plasmite::Pool::options()
        .source(source)
        .open(reference.as_str())?;
    let udp = server.udp()?;
    let mut stream = udp.follow(Read::new())?;
    assert!(pool.feed(&json!({"reading": 42}))?.is_none());
    assert_eq!(frame(&mut stream)?.source(), Some(source));
    Ok(())
}

#[test]
fn localhost_uses_ipv4_and_explicit_ipv6_supports_udp_feed_and_follow() -> TestResult {
    let ipv4 = Server::start(true, 64)?;
    let local = UdpClient::new(format!("udp://localhost:{}", ipv4.address.port()))?
        .open_pool(&PoolRef::name("events"))?;
    let mut stream = local.follow(Read::new())?;
    let ipv4_value = json!({"family":"ipv4"});
    local.feed(&ipv4_value, plasmite::api::Feed::new())?;
    assert_eq!(*frame(&mut stream)?.data()?, ipv4_value);

    let bind = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0));
    let ipv6 = match Server::start_on(true, None, bind) {
        Ok(server) => server,
        Err(err)
            if err.downcast_ref::<std::io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    std::io::ErrorKind::AddrNotAvailable | std::io::ErrorKind::Unsupported
                )
            }) =>
        {
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    let endpoint = format!("udp://[::1]:{}", ipv6.address.port());
    let local = UdpClient::new(endpoint)?.open_pool(&PoolRef::name("events"))?;
    let mut stream = local.follow(Read::new())?;
    let ipv6_value = json!({"family":"ipv6"});
    local.feed(&ipv6_value, plasmite::api::Feed::new())?;
    assert_eq!(*frame(&mut stream)?.data()?, ipv6_value);
    Ok(())
}
#[test]
fn plaintext_data_uses_the_exact_stored_line_and_reports_oversize() -> TestResult {
    let exact = vec![b'x'; wire::MAX_DATAGRAM - wire::HEADER - 1];
    assert_eq!(
        wire::data([0; 16], &exact).unwrap().len(),
        wire::MAX_DATAGRAM
    );
    assert!(wire::data([0; 16], &[exact, vec![b'x']].concat()).is_none());

    let server = Server::start(true, 64)?;
    let name = PoolRef::name("text-events");
    let local = server.local();
    let mut pool = local.create_pool(&name, PoolOptions::new(4 * 1024 * 1024))?;
    let udp = UdpClient::new(format!("udp://{}", server.address))?.open_pool(&name)?;
    let mut stream = udp.follow(Read::new())?;
    let value = json!({"blob": "x".repeat(65_507 - b"text-events\0".len() - br#"{"data":{"blob":""}}"#.len())});
    udp.feed(&value, plasmite::api::Feed::new())?;
    loop {
        match stream
            .next_event_timeout(Duration::from_secs(2))?
            .expect("server skip")
        {
            UdpEvent::Skip {
                first: 1,
                last: 1,
                reason: plasmite::api::UdpSkipReason::Oversized,
            } => break,
            UdpEvent::Progress { .. } => {}
            other => panic!("unexpected event: {other:?}"),
        }
    }
    pool.feed(
        &json!({"exact":22,"value":-0.0}),
        plasmite::api::Feed::new(),
    )?;
    let received = frame(&mut stream)?;
    let mut cursor = plasmite::api::Cursor::new();
    cursor.next(&pool)?;
    let plasmite::api::CursorResult::Message(stored) = cursor.next(&pool)? else {
        panic!("missing stored line")
    };
    assert_eq!(received.to_json()?, stored.payload);
    Ok(())
}

#[test]
fn legacy_subscribe_gets_a_size_bounded_upgrade_error() -> TestResult {
    let server = Server::start(true, 64)?;
    let peer = UdpSocket::bind("127.0.0.1:0")?;
    peer.set_read_timeout(Some(Duration::from_millis(250)))?;
    let id = [42; 16];
    let mut request = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: Some(wire::Selection {
                pool: "events".into(),
                start: wire::Start::New,
                live: true,
            }),
            cookie: None,
        },
    )
    .unwrap();
    request[5] = 1;
    let mut packet = [0; 512];
    peer.send_to(&request, server.address)?;
    assert!(
        peer.recv(&mut packet).is_err(),
        "legacy reply exceeded short request"
    );

    request.resize(256, b' ');
    peer.send_to(&request, server.address)?;
    let length = peer.recv(&mut packet)?;
    assert_eq!(length, 116);
    assert_eq!(&packet[..8], b"\0PUDP\x01\x06\0");
    assert_eq!(&packet[8..wire::HEADER], &id);
    assert_eq!(&packet[wire::HEADER..length],
        br#"{"kind":"Usage","message":"This server speaks UDP version 2. Upgrade your Plasmite client."}"#);

    request[5] = 3;
    peer.send_to(&request, server.address)?;
    assert!(
        peer.recv(&mut packet).is_err(),
        "future version received a reply"
    );
    assert!(
        server
            .local()
            .pool_info(&PoolRef::name("events"))?
            .bounds
            .newest_seq
            .is_none()
    );
    Ok(())
}
#[test]
fn pool_created_after_server_start_accepts_udp_append_and_follow() -> TestResult {
    let server = Server::start(true, 64)?;
    let local = server.local();
    local.create_pool(&PoolRef::name("later"), PoolOptions::new(1024 * 1024))?;
    let udp =
        UdpClient::new(format!("udp://{}", server.address))?.open_pool(&PoolRef::name("later"))?;
    let mut stream = udp.follow(Read::new())?;
    let value = json!({"created_after_start":true});
    udp.feed(&value, plasmite::api::Feed::new())?;
    let received = frame(&mut stream)?;
    assert_eq!(received.seq, 1);
    assert_eq!(*received.data()?, value);
    let stored = local.open_pool(&PoolRef::name("later"), false)?.get(1)?;
    assert_eq!(received.to_json()?, stored.payload);
    Ok(())
}
#[test]
fn retention_overrun_fails_finite_follow_and_reports_live_gap() -> TestResult {
    let server = Server::start(true, 64)?;
    let local = server.local();
    let pool_ref = PoolRef::name("retained");
    local.create_pool(&pool_ref, PoolOptions::new(32 * 1024))?;
    let mut native = local.open_pool(&pool_ref, false)?;
    let mut oldest = 1;
    let mut newest = 0;
    for seq in 1..=256 {
        native.append_view_with_options(
            &plasmite::view::MessageView::encode(&json!({"seq":seq,"text":"x".repeat(128)}), &[])?,
            AppendOptions::new(seq, Durability::Fast),
        )?;
        let bounds = native.info()?.bounds;
        oldest = bounds.oldest_seq.unwrap_or(1);
        newest = bounds.newest_seq.unwrap_or(0);
        if oldest > 1 {
            break;
        }
    }
    assert!(oldest > 1, "native appends should evict the first message");
    assert!(newest >= oldest);

    let udp = UdpClient::new(format!("udp://{}", server.address))?.open_pool(&pool_ref)?;
    let selection = Read::since(Since::Seq(1));
    for live in [false, true] {
        let open = if live {
            udp.follow(selection.clone())
        } else {
            udp.fetch(selection.clone())
        };
        let err = match open {
            Err(err) => err,
            Ok(mut reader) => loop {
                match reader.next_event_timeout(Duration::from_secs(2)) {
                    Err(err) => break err,
                    Ok(Some(UdpEvent::Progress { .. })) => continue,
                    other => panic!("expected a retention gap before data, got {other:?}"),
                }
            },
        };
        assert_eq!(err.kind(), ErrorKind::RetentionGap);
        assert_eq!(err.missing(), Some(1));
        assert_eq!(err.next_seq(), Some(oldest));
    }
    Ok(())
}
#[cfg(debug_assertions)]
#[test]
fn input_only_server_refuses_reads_and_verified_capacity_is_bounded() -> TestResult {
    let input = Server::start(false, 1)?;
    assert_eq!(
        input.udp()?.follow(Read::new()).err().unwrap().kind(),
        ErrorKind::Permission
    );
    for live in [true, false] {
        let server = Server::start(true, 1)?;
        let udp = server.udp()?;
        let mut first = if live {
            udp.follow(Read::last(1))?
        } else {
            udp.fetch(Read::last(1))?
        };
        if !live {
            while first.next_event()?.is_some() {}
        }
        assert_eq!(
            server.udp()?.follow(Read::new()).err().unwrap().kind(),
            ErrorKind::Busy
        );
        first.close();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match server.udp()?.follow(Read::new()) {
                Ok(mut stream) => {
                    stream.close();
                    break;
                }
                Err(err) if err.kind() == ErrorKind::Busy && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(50))
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
    Ok(())
}

#[test]
fn udp_default_capacity_accepts_sixty_four_subscriptions() -> TestResult {
    let server = Server::start_on(true, None, SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let pool = server.udp()?;
    let mut active = Vec::with_capacity(64);
    for _ in 0..64 {
        active.push(pool.follow(Read::new())?);
    }

    let Err(error) = pool.follow(Read::new()) else {
        panic!("server accepted the 65th subscription");
    };
    assert_eq!(error.kind(), ErrorKind::Busy);
    assert!(
        error
            .message()
            .unwrap()
            .contains("limit of 64 subscriptions")
    );

    let mut sample = 0;
    let mut check_deliveries = |subscriptions: &mut [UdpFollow]| -> TestResult {
        let mut pending: Vec<_> = (0..subscriptions.len()).collect();
        for _ in 0..8 {
            // Commit each probe locally. A later probe can recover evidence
            // of a subscriber's admission if loopback drops an earlier frame.
            sample += 1;
            server.append(json!({"sample": sample, "imu": [21, 11, -7]}), sample)?;
            let mut missed = Vec::new();
            for index in pending {
                let subscription = &mut subscriptions[index];
                let deadline = Instant::now() + Duration::from_millis(30);
                let delivered = loop {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break false;
                    }
                    match subscription.next_event_timeout(remaining)? {
                        Some(UdpEvent::Frame(message)) => {
                            assert!(message.seq <= sample);
                            assert_eq!(
                                message.data()?,
                                &json!({"sample": message.seq, "imu": [21, 11, -7]})
                            );
                            break true;
                        }
                        None => break false,
                        Some(_) => {}
                    }
                };
                if !delivered {
                    missed.push(index);
                }
            }
            if missed.is_empty() {
                return Ok(());
            }
            pending = missed;
        }
        panic!("admitted subscriptions never delivered a probe: {pending:?}");
    };
    check_deliveries(&mut active)?;

    active.pop().unwrap().close();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut replacement = loop {
        match pool.follow(Read::new()) {
            Ok(stream) => break stream,
            Err(err) if err.kind() == ErrorKind::Busy && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(err.into()),
        }
    };
    check_deliveries(std::slice::from_mut(&mut replacement))?;
    replacement.close();
    for mut subscription in active {
        subscription.close();
    }
    Ok(())
}

#[test]
fn since_handles_nonmonotone_timestamps_and_oversized_stored_messages() -> TestResult {
    let server = Server::start(true, 64)?;
    server.append(json!({"sample":1}), 200)?;
    server.append(json!({"sample":2}), 10)?;
    server.append(json!({"sample":3}), 300)?;
    let mut stream = server.udp()?.fetch(Read::since(Since::At(100)))?;
    let mut sequences = Vec::new();
    while let Some(event) = stream.next_event()? {
        if let UdpEvent::Frame(frame) = event {
            sequences.push(frame.seq);
        }
    }
    assert_eq!(sequences, vec![1, 2, 3]);
    server.append(json!({"text":"x".repeat(80_000)}), 400)?;
    let mut stream = server.udp()?.fetch(Read::last(1))?;
    let mut oversized = false;
    while let Some(event) = stream.next_event()? {
        if let UdpEvent::Skip {
            first: 4,
            last: 4,
            reason: plasmite::api::UdpSkipReason::Oversized,
        } = event
        {
            oversized = true;
        }
    }
    assert!(oversized);
    Ok(())
}
#[test]
fn replacing_a_pool_ends_the_old_stream_instead_of_resetting_sequence() -> TestResult {
    let server = Server::start(true, 64)?;
    let udp = server.udp()?;
    let mut stream = udp.follow(Read::new())?;
    server.append(json!({"old":true}), 100)?;
    assert_eq!(frame(&mut stream)?.seq, 1);
    let old = server.pools.join("events.plasmite");
    fs::rename(&old, server.pools.join("old.plasmite"))?;
    server
        .local()
        .create_pool(&PoolRef::name("events"), PoolOptions::new(1024 * 1024))?;
    server.append(json!({"replacement":true}), 200)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match stream.next_event_timeout(Duration::from_millis(100)) {
            Err(err) => {
                assert_eq!(err.kind(), ErrorKind::NotFound);
                break;
            }
            Ok(Some(UdpEvent::Frame(_))) => panic!("old stream received replacement data"),
            _ => assert!(Instant::now() < deadline, "old stream did not terminate"),
        }
    }
    Ok(())
}

#[test]
fn completed_follow_rejects_pool_replacement_before_answering_renewal() -> TestResult {
    let server = Server::start(true, 1)?;
    let socket = raw_socket()?;
    // Give each UDP exchange time to finish on emulated runners.
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    let id = [21; 16];
    let selection = wire::Selection {
        pool: "events".into(),
        start: wire::Start::Last(1),
        live: false,
    };
    let cookie = challenge(&socket, server.address, id, &selection)?;
    prove(&socket, server.address, id, &selection, cookie)?;
    let (_, opening) = receive_control(&socket, id, wire::PROGRESS)
        .map_err(|err| format!("opening progress: {err}"))?;
    assert!(!wire::decode::<wire::Progress>(&opening).unwrap().terminal);
    let (_, completion) = receive_control(&socket, id, wire::PROGRESS)
        .map_err(|err| format!("terminal progress: {err}"))?;
    assert!(
        wire::decode::<wire::Progress>(&completion)
            .unwrap()
            .terminal
    );

    let cookie = challenge(&socket, server.address, id, &selection)?;
    let repeated = request_repeated_control(&socket, id, wire::PROGRESS, || {
        prove(&socket, server.address, id, &selection, cookie.clone())
    })
    .map_err(|err| format!("replayed terminal progress: {err}"))?;
    assert!(wire::decode::<wire::Progress>(&repeated).unwrap().terminal);
    let conflicting = wire::Selection {
        start: wire::Start::New,
        ..selection.clone()
    };
    let cookie = challenge(&socket, server.address, id, &conflicting)?;
    prove(&socket, server.address, id, &conflicting, cookie)?;
    let (_, error) = receive_control(&socket, id, wire::ERROR)
        .map_err(|err| format!("conflicting selection: {err}"))?;
    assert_eq!(wire::decode::<wire::Failure>(&error).unwrap().kind, "Usage");
    let cookie = challenge(&socket, server.address, id, &selection)?;
    let repeated = request_repeated_control(&socket, id, wire::PROGRESS, || {
        prove(&socket, server.address, id, &selection, cookie.clone())
    })
    .map_err(|err| format!("replayed progress after conflicting selection: {err}"))?;
    assert!(wire::decode::<wire::Progress>(&repeated).unwrap().terminal);

    let old = server.pools.join("events.plasmite");
    fs::rename(&old, server.pools.join("old.plasmite"))?;
    server
        .local()
        .create_pool(&PoolRef::name("events"), PoolOptions::new(1024 * 1024))?;
    let renewal = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: None,
            cookie: None,
        },
    )
    .unwrap();
    let error = request_repeated_control(&socket, id, wire::ERROR, || {
        socket.send_to(&renewal, server.address)?;
        Ok(())
    })
    .map_err(|err| format!("renewal after pool replacement: {err}"))?;
    assert_eq!(
        wire::decode::<wire::Failure>(&error).unwrap().kind,
        "NotFound"
    );
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn completed_subscription_expiry_releases_capacity() -> TestResult {
    let server = Server::start(true, 1)?;
    let mut finite = server.udp()?.fetch(Read::last(1))?;
    while finite.next_event()?.is_some() {}
    assert_eq!(
        server.udp()?.follow(Read::new()).err().unwrap().kind(),
        ErrorKind::Busy
    );
    // Keep the finished client socket open: CLOSE must not release the record.
    thread::sleep(Duration::from_secs(31));
    let mut next = server.udp()?.follow(Read::new())?;
    next.close();
    finite.close();
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn close_during_history_selection_releases_the_subscriber_slot() -> TestResult {
    let server = Server::start(true, 1)?;
    server.append(json!({"sample":1}), 1)?;
    let native = server.local().open_pool(&PoolRef::name("events"), false)?;
    let locked = native.append_lock()?;
    let socket = raw_socket()?;
    let id = [22; 16];
    let selection = wire::Selection {
        pool: "events".into(),
        start: wire::Start::Since(1),
        live: true,
    };
    let cookie = challenge(&socket, server.address, id, &selection)?;
    prove(&socket, server.address, id, &selection, cookie)?;
    // The exclusive lock keeps the worker in history selection while the
    // listener can still admit requests and see that its one slot is occupied.
    let udp = server.udp()?;
    assert_eq!(
        udp.follow(Read::new()).err().expect("occupied slot").kind(),
        ErrorKind::Busy
    );
    socket.send_to(&wire::header(wire::CLOSE, id), server.address)?;
    // A response on the same socket puts the close ahead of unlocking the pool.
    challenge(&socket, server.address, [23; 16], &selection)?;
    drop(locked);

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match udp.follow(Read::new()) {
            Ok(mut stream) => {
                stream.close();
                break;
            }
            Err(err) if err.kind() == ErrorKind::Busy && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(err.into()),
        }
    }
    quiet_for(&socket)?;
    Ok(())
}

#[test]
fn challenge_requires_return_proof_before_reading_and_binds_the_endpoint() -> TestResult {
    let server = Server::start(true, 64)?;
    server.append(json!({"private":42}), 100)?;
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    let id = [7; 16];
    let selection = wire::Selection {
        pool: "events".into(),
        start: wire::Start::Last(1),
        live: true,
    };
    let mut request = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: Some(selection.clone()),
            cookie: None,
        },
    )
    .unwrap();
    request.resize(256, b' ');
    socket.send_to(&request, server.address)?;
    let mut buffer = [0; 65536];
    let (len, _) = socket.recv_from(&mut buffer)?;
    let (op, _, body) = wire::parse(&buffer[..len]).unwrap();
    assert_eq!(op, wire::CHALLENGE);
    assert!(len <= request.len());
    let challenge: wire::Challenge = wire::decode(body).unwrap();
    assert!(
        socket.recv_from(&mut buffer).is_err(),
        "challenge must not start DATA"
    );
    let other = UdpSocket::bind("127.0.0.1:0")?;
    other.set_read_timeout(Some(Duration::from_millis(200)))?;
    let request = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: Some(selection),
            cookie: Some(challenge.cookie),
        },
    )
    .unwrap();
    other.send_to(&request, server.address)?;
    assert!(
        other.recv_from(&mut buffer).is_err(),
        "cookie must bind source endpoint"
    );
    Ok(())
}
fn raw_socket() -> Result<UdpSocket, Box<dyn std::error::Error>> {
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    Ok(socket)
}
fn challenge(
    socket: &UdpSocket,
    server: SocketAddr,
    id: [u8; 16],
    selection: &wire::Selection,
) -> Result<wire::Cookie, Box<dyn std::error::Error>> {
    let mut packet = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: Some(selection.clone()),
            cookie: None,
        },
    )
    .unwrap();
    packet.resize(256, b' ');
    socket.send_to(&packet, server)?;
    let mut buffer = [0; 65536];
    let (len, source) = socket.recv_from(&mut buffer)?;
    assert_eq!(source, server);
    let (op, response_id, body) = wire::parse(&buffer[..len]).unwrap();
    assert_eq!(op, wire::CHALLENGE);
    assert_eq!(response_id, id);
    Ok(wire::decode::<wire::Challenge>(body).unwrap().cookie)
}
fn prove(
    socket: &UdpSocket,
    server: SocketAddr,
    id: [u8; 16],
    selection: &wire::Selection,
    cookie: wire::Cookie,
) -> Result<(), Box<dyn std::error::Error>> {
    let packet = wire::control(
        wire::SUBSCRIBE,
        id,
        &wire::Subscribe {
            selection: Some(selection.clone()),
            cookie: Some(cookie),
        },
    )
    .unwrap();
    socket.send_to(&packet, server)?;
    Ok(())
}
fn receive_control(
    socket: &UdpSocket,
    id: [u8; 16],
    expected: u8,
) -> Result<(u8, Vec<u8>), Box<dyn std::error::Error>> {
    let mut buffer = [0; 65536];
    let (len, _) = socket.recv_from(&mut buffer)?;
    let (op, response_id, body) = wire::parse(&buffer[..len]).unwrap();
    assert_eq!(response_id, id);
    assert_eq!(op, expected);
    Ok((op, body.to_vec()))
}

fn request_repeated_control(
    socket: &UdpSocket,
    id: [u8; 16],
    expected: u8,
    send: impl Fn() -> TestResult,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // Terminal progress can arrive before the server finishes moving the
    // subscription out of its active workers. Retry an unanswered control.
    for attempt in 1..=3 {
        send()?;
        match receive_control(socket, id, expected) {
            Ok((_, body)) => return Ok(body),
            Err(err)
                if attempt < 3
                    && err.downcast_ref::<std::io::Error>().is_some_and(|err| {
                        matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        )
                    }) => {}
            Err(err) => return Err(err),
        }
    }
    unreachable!("last attempt returns its result")
}

fn quiet_for(socket: &UdpSocket) -> Result<(), Box<dyn std::error::Error>> {
    let mut buffer = [0; 65536];
    match socket.recv_from(&mut buffer) {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            Ok(())
        }
        Ok((len, _)) => Err(format!("unexpected UDP packet: {len} bytes").into()),
        Err(err) => Err(err.into()),
    }
}
#[test]
fn cookie_expiry_and_subscription_id_and_source_binding_are_enforced() -> TestResult {
    let server = Server::start(true, 64)?;
    let selection = wire::Selection {
        pool: "events".into(),
        start: wire::Start::New,
        live: true,
    };
    let socket = raw_socket()?;
    let expired_id = [8; 16];
    let expired = challenge(&socket, server.address, expired_id, &selection)?;
    thread::sleep(Duration::from_millis(10_150));
    prove(&socket, server.address, expired_id, &selection, expired)?;
    quiet_for(&socket)?;

    let id = [9; 16];
    let cookie = challenge(&socket, server.address, id, &selection)?;
    prove(
        &socket,
        server.address,
        [10; 16],
        &selection,
        cookie.clone(),
    )?;
    quiet_for(&socket)?;
    let other = raw_socket()?;
    prove(&other, server.address, id, &selection, cookie.clone())?;
    quiet_for(&other)?;
    prove(&socket, server.address, id, &selection, cookie)?;
    let (_, body) = receive_control(&socket, id, wire::PROGRESS)?;
    let progress: wire::Progress = wire::decode(&body).unwrap();
    assert_eq!(progress.lease_ms, wire::LEASE_MS);
    Ok(())
}
#[test]
fn quiet_subscriptions_renew_and_expire_on_their_lease() -> TestResult {
    let server = Server::start(true, 64)?;
    let selection = wire::Selection {
        pool: "events".into(),
        start: wire::Start::New,
        live: true,
    };
    let renewed_socket = raw_socket()?;
    let expired_socket = raw_socket()?;
    let renewed_id = [11; 16];
    let expired_id = [12; 16];
    let renewed_cookie = challenge(&renewed_socket, server.address, renewed_id, &selection)?;
    prove(
        &renewed_socket,
        server.address,
        renewed_id,
        &selection,
        renewed_cookie,
    )?;
    receive_control(&renewed_socket, renewed_id, wire::PROGRESS)?;
    let expired_cookie = challenge(&expired_socket, server.address, expired_id, &selection)?;
    prove(
        &expired_socket,
        server.address,
        expired_id,
        &selection,
        expired_cookie,
    )?;
    receive_control(&expired_socket, expired_id, wire::PROGRESS)?;

    thread::sleep(Duration::from_secs(5));
    let renew = wire::control(
        wire::SUBSCRIBE,
        renewed_id,
        &wire::Subscribe {
            selection: None,
            cookie: None,
        },
    )
    .unwrap();
    renewed_socket.send_to(&renew, server.address)?;
    let (_, body) = receive_control(&renewed_socket, renewed_id, wire::PROGRESS)?;
    let progress: wire::Progress = wire::decode(&body).unwrap();
    assert_eq!(progress.lease_ms, wire::LEASE_MS);

    // This check lands after the unrenewed lease expires but before the renewed one.
    thread::sleep(Duration::from_secs(26));
    let renew = wire::control(
        wire::SUBSCRIBE,
        renewed_id,
        &wire::Subscribe {
            selection: None,
            cookie: None,
        },
    )
    .unwrap();
    renewed_socket.send_to(&renew, server.address)?;
    receive_control(&renewed_socket, renewed_id, wire::PROGRESS)?;
    let renew = wire::control(
        wire::SUBSCRIBE,
        expired_id,
        &wire::Subscribe {
            selection: None,
            cookie: None,
        },
    )
    .unwrap();
    expired_socket.send_to(&renew, server.address)?;
    quiet_for(&expired_socket)?;
    Ok(())
}
struct Proxy {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    dropped_terminal: Option<Arc<AtomicBool>>,
}
impl Proxy {
    fn impaired(server: SocketAddr) -> Result<Self, Box<dyn std::error::Error>> {
        let socket = UdpSocket::bind("127.0.0.1:0")?;
        let address = socket.local_addr()?;
        socket.set_read_timeout(Some(Duration::from_millis(20)))?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let worker = thread::spawn(move || {
            let mut client = None;
            let mut buffer = [0; 65536];
            let mut delayed = None;
            let mut opening = true;
            while !done.load(Ordering::Acquire) {
                let Ok((len, source)) = socket.recv_from(&mut buffer) else {
                    continue;
                };
                let bytes = &buffer[..len];
                if source != server {
                    client = Some(source);
                    let _ = socket.send_to(bytes, server);
                    continue;
                }
                let Some(client) = client else {
                    continue;
                };
                if let Some((op, _, body)) = wire::parse(bytes) {
                    if op == wire::PROGRESS && opening {
                        opening = false;
                        continue;
                    }
                    if op == wire::DATA {
                        let message: serde_json::Value = serde_json::from_slice(body).unwrap();
                        let seq = message["seq"].as_u64().unwrap();
                        match seq {
                            1 => {
                                let _ = socket.send_to(bytes, client);
                                let _ = socket.send_to(bytes, client);
                                continue;
                            }
                            2 => continue,
                            3 => {
                                delayed = Some(bytes.to_vec());
                                continue;
                            }
                            4 => {
                                let _ = socket.send_to(bytes, client);
                                if let Some(bytes) = delayed.take() {
                                    let _ = socket.send_to(&bytes, client);
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                }
                let _ = socket.send_to(bytes, client);
            }
        });
        Ok(Self {
            address,
            stop,
            worker: Some(worker),
            dropped_terminal: None,
        })
    }
    fn dropping_terminal_progress(server: SocketAddr) -> Result<Self, Box<dyn std::error::Error>> {
        let socket = UdpSocket::bind("127.0.0.1:0")?;
        let address = socket.local_addr()?;
        socket.set_read_timeout(Some(Duration::from_millis(20)))?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let dropped_terminal = Arc::new(AtomicBool::new(false));
        let dropped = dropped_terminal.clone();
        let worker = thread::spawn(move || {
            let mut client = None;
            let mut buffer = [0; 65536];
            while !done.load(Ordering::Acquire) {
                let Ok((len, source)) = socket.recv_from(&mut buffer) else {
                    continue;
                };
                let bytes = &buffer[..len];
                if source != server {
                    client = Some(source);
                    let _ = socket.send_to(bytes, server);
                    continue;
                }
                let Some(client) = client else {
                    continue;
                };
                if let Some((op, _, body)) = wire::parse(bytes)
                    && op == wire::PROGRESS
                    && wire::decode::<wire::Progress>(body)
                        .is_some_and(|progress| progress.terminal)
                    && !dropped.swap(true, Ordering::AcqRel)
                {
                    continue;
                }
                let _ = socket.send_to(bytes, client);
            }
        });
        Ok(Self {
            address,
            stop,
            worker: Some(worker),
            dropped_terminal: Some(dropped_terminal),
        })
    }
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[test]
fn loss_duplicate_reorder_and_lost_opening_progress_preserve_received_data() -> TestResult {
    let server = Server::start(true, 64)?;
    for n in 1..=4 {
        server.append(json!({"sample":n}), n)?;
    }
    let proxy = Proxy::impaired(server.address)?;
    let pool =
        UdpClient::new(format!("udp://{}", proxy.address))?.open_pool(&PoolRef::name("events"))?;
    let mut stream = pool.fetch(Read::last(4))?;
    let mut frames = Vec::new();
    let mut gaps = Vec::new();
    while let Some(event) = stream.next_event()? {
        match event {
            UdpEvent::Frame(frame) => frames.push(frame.seq),
            UdpEvent::Skip { first, last, .. } => gaps.push((first, last)),
            _ => {}
        }
    }
    assert_eq!(frames, vec![1, 1, 4, 3]);
    assert!(gaps.is_empty(), "{gaps:?}");
    Ok(())
}
#[test]
fn dropped_terminal_progress_returns_on_the_next_renewal() -> TestResult {
    let server = Server::start(true, 64)?;
    server.append(json!({"sample":1}), 1)?;
    let proxy = Proxy::dropping_terminal_progress(server.address)?;
    let pool =
        UdpClient::new(format!("udp://{}", proxy.address))?.open_pool(&PoolRef::name("events"))?;
    let started = Instant::now();
    let mut stream = pool.fetch(Read::last(1))?;
    let deadline = Instant::now() + Duration::from_secs(14);
    let mut frames = Vec::new();
    let mut terminal = false;
    while Instant::now() < deadline {
        match stream.next_event_timeout(Duration::from_millis(250))? {
            Some(UdpEvent::Frame(frame)) => frames.push(frame.seq),
            Some(UdpEvent::Progress { terminal: true, .. }) => {
                terminal = true;
                break;
            }
            _ => {}
        }
    }
    assert_eq!(frames, vec![1]);
    assert!(terminal, "terminal progress did not return after renewal");
    assert!(
        proxy
            .dropped_terminal
            .as_ref()
            .unwrap()
            .load(Ordering::Acquire)
    );
    assert!(
        started.elapsed() >= Duration::from_secs(8),
        "terminal state should come from renewal"
    );
    Ok(())
}
