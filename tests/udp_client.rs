use plasmite::api::internal::UdpPoolTransport;
use plasmite::api::{
    ErrorKind, Feed, PoolRef, Read, Since, UdpClient, UdpEvent, UdpSkipReason, lite3,
};
use serde_json::{Value, json};
use std::net::UdpSocket;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;
use std::time::Duration;

const HEADER: usize = 24;
const SUBSCRIBE: u8 = 1;
const CLOSE: u8 = 2;
const CHALLENGE: u8 = 3;
const PROGRESS: u8 = 4;
const SKIP: u8 = 5;
const DATA: u8 = 7;

fn packet(op: u8, id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut packet = b"\0PUDP\x01".to_vec();
    packet.extend_from_slice(&[op, 0]);
    packet.extend_from_slice(id);
    packet.extend_from_slice(body);
    packet
}

fn accept_subscription(peer: &UdpSocket) -> (Vec<u8>, std::net::SocketAddr, Value) {
    let mut received = [0u8; 4096];
    let (length, client) = peer.recv_from(&mut received).expect("initial subscribe");
    let request = &received[..length];
    assert_eq!(&request[..6], b"\0PUDP\x01");
    assert_eq!(&request[6..8], &[SUBSCRIBE, 0]);
    assert!(request.len() >= 256);
    let id = request[8..HEADER].to_vec();
    let subscribe: Value = serde_json::from_slice(&request[HEADER..]).expect("subscribe json");
    let cookie = json!({"expires_ms": 10_000, "mac": "mock-cookie"});
    let body = serde_json::to_vec(&json!({"cookie": cookie})).unwrap();
    peer.send_to(&packet(CHALLENGE, &id, &body), client)
        .expect("send challenge");

    let (length, source) = peer.recv_from(&mut received).expect("verified subscribe");
    let verified = &received[..length];
    assert_eq!(source, client);
    assert_eq!(verified[6], SUBSCRIBE);
    assert_eq!(&verified[8..HEADER], id);
    let verified: Value = serde_json::from_slice(&verified[HEADER..]).expect("verified json");
    assert_eq!(verified["cookie"], cookie);
    assert_eq!(verified["selection"], subscribe["selection"]);
    (id, client, subscribe)
}

#[test]
fn sends_complete_routed_lite3_datagrams_and_checks_both_sizes() {
    let peer = UdpSocket::bind("127.0.0.1:0").expect("bind peer");
    peer.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    let endpoint = peer.local_addr().expect("peer address");
    let client = UdpClient::new(format!("udp://{endpoint}")).expect("client");
    let pool = client.open_pool(&PoolRef::name("sensors")).expect("pool");
    let data = json!({"temperature": 23});
    let tags = vec!["lab".to_string()];
    let expected = lite3::encode_message(&tags, &data).expect("encode");

    pool.feed(&data, Feed::new().tags(tags))
        .expect("send json message");
    let mut received = [0u8; 65_507];
    let (length, _) = peer.recv_from(&mut received).expect("receive json message");
    let mut expected_packet = b"sensors\0".to_vec();
    expected_packet.extend_from_slice(expected.as_slice());
    assert_eq!(&received[..length], expected_packet);

    pool.feed_lite3(expected.as_slice(), Feed::new())
        .expect("send Lite3 message");
    let (length, _) = peer
        .recv_from(&mut received)
        .expect("receive Lite3 message");
    assert_eq!(&received[..length], expected_packet);

    let oversized = vec![0; 65_468];
    let error = pool
        .feed_lite3(&oversized, Feed::new())
        .expect_err("oversized payload");
    assert_eq!(error.kind(), ErrorKind::Usage);
    assert!(error.message().unwrap_or_default().contains("65508"));

    let uri_pool = client
        .open_pool(&PoolRef::uri(format!("udp://{endpoint}/sensors")))
        .expect("same endpoint URL");
    assert!(uri_pool.feed_lite3(&[0], Feed::new()).is_err());
}

#[test]
fn cancellation_during_udp_handshake_finishes_without_peer_response() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let client = UdpClient::new(format!("udp://{}", peer.local_addr().unwrap())).unwrap();
    let pool = client.open_pool(&PoolRef::name("sensors")).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let read = Read::new().cancel(cancel.clone());
    let (send, result) = mpsc::channel();
    let opening = thread::spawn(move || {
        let outcome = pool.follow(read).map(|follow| follow.is_finished());
        send.send(outcome).unwrap();
    });

    let mut packet = [0; 1024];
    let (size, _) = peer.recv_from(&mut packet).unwrap();
    assert!(size >= HEADER);
    assert_eq!(packet[6], SUBSCRIBE);
    cancel.store(true, Ordering::Release);
    assert!(
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap()
    );
    opening.join().unwrap();
}

#[test]
fn follows_arrival_order_across_progress_skips_duplicates_and_clock_steps() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = peer.local_addr().unwrap();
    let timestamp = 1_700_000_000_000_000_000u64;
    let payload = lite3::encode_message(&["lab".into()], &json!({"temperature": 23})).unwrap();
    let original = payload.as_slice().to_vec();
    let server = thread::spawn(move || {
        let (id, address, subscribe) = accept_subscription(&peer);
        assert_eq!(subscribe["selection"]["start"]["kind"], "since");
        let send_data = |seq: u64, time: u64| {
            let mut body = seq.to_be_bytes().to_vec();
            body.extend_from_slice(&time.to_be_bytes());
            body.extend_from_slice(payload.as_slice());
            peer.send_to(&packet(DATA, &id, &body), address).unwrap();
        };
        let progress = |next| {
            packet(
                PROGRESS,
                &id,
                &serde_json::to_vec(&json!({
                    "start_seq": 1, "next_seq": next, "end_seq": null,
                    "lease_ms": 30_000, "terminal": false
                }))
                .unwrap(),
            )
        };
        send_data(10, timestamp); // DATA can open the follow before PROGRESS.
        peer.send_to(&progress(20), address).unwrap();
        peer.send_to(
            &packet(
                SKIP,
                &id,
                &serde_json::to_vec(&json!({
                    "first": 11, "last": 11, "reason": "pressure"
                }))
                .unwrap(),
            ),
            address,
        )
        .unwrap();
        peer.send_to(&progress(11), address).unwrap(); // Stale progress is descriptive.
        for seq in [12, 11, 12] {
            send_data(seq, timestamp);
        }
        send_data(13, timestamp - 1); // Time can step back after the starting record.
        peer.send_to(&progress(21), address).unwrap();
    });
    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.follow(Read::since(Since::At(timestamp))).unwrap();
    let mut sequences = Vec::new();
    let mut progress = Vec::new();
    let mut skips = Vec::new();
    for _ in 0..9 {
        match follow
            .next_event_timeout(Duration::from_secs(1))
            .unwrap()
            .expect("event")
        {
            UdpEvent::Frame(frame) => {
                sequences.push(frame.seq);
                assert_eq!(
                    frame.time,
                    if frame.seq == 13 {
                        timestamp - 1
                    } else {
                        timestamp
                    }
                );
                assert_eq!(frame.to_lite3().unwrap(), original);
                assert_eq!(frame.tags().unwrap(), ["lab"]);
                assert_eq!(frame.data().unwrap(), &json!({"temperature": 23}));
            }
            UdpEvent::Skip {
                first,
                last,
                reason,
            } => skips.push((first, last, reason)),
            UdpEvent::Progress { next_seq, .. } => progress.push(next_seq),
        }
    }
    assert_eq!(sequences, [10, 12, 11, 12, 13]);
    assert_eq!(progress, [20, 11, 21]);
    assert_eq!(skips, [(11, 11, UdpSkipReason::Pressure)]);
    assert!(
        follow
            .next_event_timeout(Duration::from_millis(20))
            .unwrap()
            .is_none()
    );
    assert!(!follow.is_finished());
    follow.close();
    server.join().unwrap();
}

#[test]
fn finite_terminal_progress_ends_without_waiting_for_late_data() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = peer.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (id, address, _) = accept_subscription(&peer);
        let payload = lite3::encode_message(&[], &json!({"sample": 1})).unwrap();
        let data = |seq: u64| {
            let mut body = seq.to_be_bytes().to_vec();
            body.extend_from_slice(&1u64.to_be_bytes());
            body.extend_from_slice(payload.as_slice());
            packet(DATA, &id, &body)
        };
        peer.send_to(&data(10), address).unwrap();
        peer.send_to(
            &packet(
                PROGRESS,
                &id,
                &serde_json::to_vec(&json!({
                    "start_seq": 10, "next_seq": 12, "end_seq": 11,
                    "lease_ms": 30_000, "terminal": true
                }))
                .unwrap(),
            ),
            address,
        )
        .unwrap();
        peer.send_to(&data(11), address).unwrap();
    });
    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.fetch(Read::last(2)).unwrap();
    assert!(
        matches!(follow.next_event().unwrap(), Some(UdpEvent::Frame(frame)) if frame.seq == 10)
    );
    assert!(matches!(
        follow.next_event().unwrap(),
        Some(UdpEvent::Progress { terminal: true, .. })
    ));
    assert_eq!(follow.next_event().unwrap(), None);
    server.join().unwrap();
}

#[test]
fn finite_follow_drains_early_skips_and_terminal_progress_after_close() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let endpoint = peer.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (id, client, _) = accept_subscription(&peer);
        // Opening progress and the final DATA packet were lost. Two earlier SKIPs
        // arrive while the client is still opening.
        for (seq, reason) in [(2, "oversized"), (3, "pressure")] {
            let body =
                serde_json::to_vec(&json!({"first": seq, "last": seq, "reason": reason})).unwrap();
            peer.send_to(&packet(SKIP, &id, &body), client).unwrap();
        }
        let body = serde_json::to_vec(&json!({
            "start_seq": 2, "next_seq": 5, "end_seq": 4, "lease_ms": 30_000, "terminal": true
        }))
        .unwrap();
        peer.send_to(&packet(PROGRESS, &id, &body), client).unwrap();

        let mut close = [0; HEADER + 1];
        let (len, source) = peer.recv_from(&mut close).expect("close datagram");
        assert_eq!(source, client);
        assert_eq!(&close[..len], packet(CLOSE, &id, &[]));
        peer.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let err = peer
            .recv_from(&mut close)
            .expect_err("close must only send once");
        assert!(matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ));
    });

    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.fetch(Read::last(3)).unwrap();
    assert!(follow.is_finished(), "SKIP alone must not finish opening");
    follow.close();
    follow.close();
    assert_eq!(
        follow.next_event().unwrap(),
        Some(UdpEvent::Skip {
            first: 2,
            last: 2,
            reason: UdpSkipReason::Oversized
        })
    );
    assert_eq!(
        follow.next_event().unwrap(),
        Some(UdpEvent::Skip {
            first: 3,
            last: 3,
            reason: UdpSkipReason::Pressure
        })
    );
    assert_eq!(
        follow.next_event().unwrap(),
        Some(UdpEvent::Progress {
            start_seq: 2,
            next_seq: 5,
            end_seq: Some(4),
            terminal: true,
        })
    );
    assert_eq!(follow.next_event().unwrap(), None);
    drop(follow);
    server.join().unwrap();
}

#[test]
fn follow_rejects_progress_that_changes_the_opening_range() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let endpoint = peer.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (id, client, _) = accept_subscription(&peer);
        for (start, next, end, terminal) in [
            (1, 1, 2, false),
            (1, 4, 3, true), // Different upper bound.
            (2, 3, 2, true), // Different start.
            (1, 3, 2, true), // Original range, final DATA lost.
        ] {
            let body = serde_json::to_vec(&json!({
                "start_seq": start, "next_seq": next, "end_seq": end,
                "lease_ms": 30_000, "terminal": terminal
            }))
            .unwrap();
            peer.send_to(&packet(PROGRESS, &id, &body), client).unwrap();
        }
    });

    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.fetch(Read::last(2)).unwrap();
    let timeout = Duration::from_secs(1);
    assert!(matches!(
        follow.next_event_timeout(timeout).unwrap(),
        Some(UdpEvent::Progress {
            terminal: false,
            ..
        })
    ));
    for _ in 0..2 {
        assert_eq!(
            follow
                .next_event_timeout(timeout)
                .expect_err("changed bounds")
                .kind(),
            ErrorKind::Corrupt
        );
    }
    assert!(matches!(
        follow.next_event_timeout(timeout).unwrap(),
        Some(UdpEvent::Progress {
            start_seq: 1,
            end_seq: Some(2),
            terminal: true,
            ..
        })
    ));
    assert_eq!(follow.next_event_timeout(timeout).unwrap(), None);
    server.join().unwrap();
}

#[test]
fn rejects_pool_paths_and_other_server_urls() {
    let peer = UdpSocket::bind("127.0.0.1:0").expect("bind peer");
    let endpoint = peer.local_addr().expect("peer address");
    let client = UdpClient::new(format!("udp://{endpoint}")).expect("client");

    for pool_ref in [
        PoolRef::path("sensors.plasmite"),
        PoolRef::uri(format!("udp://{endpoint}/pool/sensors")),
        PoolRef::uri(format!("udp://{endpoint}/bad%2Fname")),
        PoolRef::uri(format!("udp://{endpoint}/bad%5Cname")),
        PoolRef::uri("udp://127.0.0.1:1/sensors"),
    ] {
        assert_eq!(
            client
                .open_pool(&pool_ref)
                .expect_err("invalid pool ref")
                .kind(),
            ErrorKind::Usage
        );
    }
    assert!(UdpClient::new("udp://127.0.0.1/sensors").is_err());
}

#[test]
fn unknown_skip_reason_is_reserved_in_both_receive_phases() {
    for opening in [true, false] {
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let endpoint = peer.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (id, client, _) = accept_subscription(&peer);
            if !opening {
                let body = serde_json::to_vec(&json!({
                    "start_seq":1, "next_seq":1, "end_seq":null,
                    "lease_ms":30000, "terminal":false,
                }))
                .unwrap();
                peer.send_to(&packet(PROGRESS, &id, &body), client).unwrap();
            }
            let body =
                serde_json::to_vec(&json!({"first":1, "last":1, "reason":"unknown"})).unwrap();
            peer.send_to(&packet(SKIP, &id, &body), client).unwrap();
        });
        let pool = UdpClient::new(format!("udp://{endpoint}"))
            .unwrap()
            .open_pool(&PoolRef::name("events"))
            .unwrap();
        let result = pool.follow(Read::new());
        let error = if opening {
            result.err().expect("unknown startup skip reason")
        } else {
            let mut stream = result.unwrap();
            assert!(matches!(
                stream.next_event().unwrap(),
                Some(UdpEvent::Progress { .. })
            ));
            stream.next_event().expect_err("unknown live skip reason")
        };
        assert_eq!(error.kind(), ErrorKind::Corrupt);
        server.join().unwrap();
    }
}

#[test]
fn view_follow_preserves_arrival_order_and_retained_snapshots() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = peer.local_addr().unwrap();
    let timestamp = 1_700_000_000_000_000_000u64;
    let payload = lite3::encode_message(
        &["lab".into()],
        &json!({"temperature":23,"exact":i64::MAX,"negative":-0.0,"blob":"native bytes"}),
    )
    .unwrap();
    let data = payload.as_doc().key_offset("data").unwrap();
    let blob = payload.as_doc().key_offset_at(data, "blob").unwrap();
    let mut payload = payload.as_slice().to_vec();
    payload[blob] = lite3::sys::LITE3_TYPE_BYTES;
    let original = payload.clone();
    let server = thread::spawn(move || {
        let (id, address, subscribe) = accept_subscription(&peer);
        assert_eq!(subscribe["selection"]["start"]["kind"], "since");
        let send_data = |seq: u64, time: u64| {
            let mut body = seq.to_be_bytes().to_vec();
            body.extend_from_slice(&time.to_be_bytes());
            body.extend_from_slice(&payload);
            peer.send_to(&packet(DATA, &id, &body), address).unwrap();
        };
        let progress = |next| {
            packet(
                PROGRESS,
                &id,
                &serde_json::to_vec(&json!({
                    "start_seq": 1, "next_seq": next, "end_seq": null,
                    "lease_ms": 30_000, "terminal": false
                }))
                .unwrap(),
            )
        };
        send_data(10, timestamp); // DATA can open the follow before PROGRESS.
        peer.send_to(&progress(20), address).unwrap();
        peer.send_to(
            &packet(
                SKIP,
                &id,
                &serde_json::to_vec(&json!({
                    "first": 11, "last": 11, "reason": "pressure"
                }))
                .unwrap(),
            ),
            address,
        )
        .unwrap();
        peer.send_to(&progress(11), address).unwrap(); // Stale progress is descriptive.
        for seq in [12, 11, 12] {
            send_data(seq, timestamp);
        }
        send_data(13, timestamp - 1); // Time can step back after the starting record.
        peer.send_to(&progress(21), address).unwrap();
    });
    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.follow_view(Read::since(Since::At(timestamp))).unwrap();
    let mut retained = Vec::new();
    let mut sequences = Vec::new();
    let mut progress = Vec::new();
    let mut skips = Vec::new();
    for _ in 0..9 {
        match follow
            .next_event_timeout(Duration::from_secs(1))
            .unwrap()
            .expect("event")
        {
            plasmite::api::UdpViewEvent::Frame(frame) => {
                sequences.push(frame.seq);
                assert_eq!(
                    frame.time,
                    if frame.seq == 13 {
                        timestamp - 1
                    } else {
                        timestamp
                    }
                );
                assert_eq!(frame.to_lite3().unwrap(), original);
                assert_eq!(
                    frame.data().get("temperature").unwrap().unwrap().integer(),
                    Some(23)
                );
                assert_eq!(
                    frame
                        .root()
                        .get("meta")
                        .unwrap()
                        .unwrap()
                        .get("tags")
                        .unwrap()
                        .unwrap()
                        .index(0)
                        .unwrap()
                        .unwrap()
                        .text(),
                    Some("lab")
                );
                assert_eq!(
                    frame.data().get("exact").unwrap().unwrap().integer(),
                    Some(i64::MAX)
                );
                assert!(
                    frame
                        .data()
                        .get("negative")
                        .unwrap()
                        .unwrap()
                        .real()
                        .unwrap()
                        .is_sign_negative()
                );
                let bytes = frame.data().get("blob").unwrap().unwrap();
                assert_eq!(bytes.kind(), lite3::sys::LITE3_TYPE_BYTES);
                assert_eq!(bytes.span(), Some(b"native bytes\0".as_slice()));
                retained.push(frame);
            }
            plasmite::api::UdpViewEvent::Skip {
                first,
                last,
                reason,
            } => skips.push((first, last, reason)),
            plasmite::api::UdpViewEvent::Progress { next_seq, .. } => progress.push(next_seq),
        }
    }
    assert_eq!(sequences, [10, 12, 11, 12, 13]);
    assert_eq!(progress, [20, 11, 21]);
    assert_eq!(skips, [(11, 11, UdpSkipReason::Pressure)]);
    assert!(
        follow
            .next_event_timeout(Duration::from_millis(20))
            .unwrap()
            .is_none()
    );
    assert!(!follow.is_finished());
    follow.close();
    server.join().unwrap();
    drop(follow);
    drop(pool);
    assert_eq!(retained.len(), 5);
    assert_eq!(
        retained[0]
            .data()
            .get("temperature")
            .unwrap()
            .unwrap()
            .integer(),
        Some(23)
    );
    assert_ne!(
        retained[0].to_lite3().unwrap().as_ptr(),
        retained[1].to_lite3().unwrap().as_ptr()
    );
}

#[test]
fn view_follow_ends_at_terminal_progress_without_waiting_for_late_data() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = peer.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (id, address, _) = accept_subscription(&peer);
        let payload = lite3::encode_message(&[], &json!({"sample": 1})).unwrap();
        let data = |seq: u64| {
            let mut body = seq.to_be_bytes().to_vec();
            body.extend_from_slice(&1u64.to_be_bytes());
            body.extend_from_slice(payload.as_slice());
            packet(DATA, &id, &body)
        };
        peer.send_to(&data(10), address).unwrap();
        peer.send_to(
            &packet(
                PROGRESS,
                &id,
                &serde_json::to_vec(&json!({
                    "start_seq": 10, "next_seq": 12, "end_seq": 11,
                    "lease_ms": 30_000, "terminal": true
                }))
                .unwrap(),
            ),
            address,
        )
        .unwrap();
        peer.send_to(&data(11), address).unwrap();
    });
    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    let mut follow = pool.fetch_view(Read::last(2)).unwrap();
    assert!(
        matches!(follow.next_event().unwrap(), Some(plasmite::api::UdpViewEvent::Frame(frame)) if frame.seq == 10)
    );
    assert!(matches!(
        follow.next_event().unwrap(),
        Some(plasmite::api::UdpViewEvent::Progress { terminal: true, .. })
    ));
    assert!(follow.next_event().unwrap().is_none());
    server.join().unwrap();
}

#[test]
fn view_follow_rejects_malformed_data_before_exposure() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let endpoint = peer.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (id, address, _) = accept_subscription(&peer);
        let invalid = lite3::Lite3Buf::from_json_str(r#"{"meta":{"tags":[7]},"data":{}}"#).unwrap();
        let mut body = 1u64.to_be_bytes().to_vec();
        body.extend_from_slice(&2u64.to_be_bytes());
        body.extend_from_slice(invalid.as_slice());
        peer.send_to(&packet(DATA, &id, &body), address).unwrap();
    });
    let pool = UdpClient::new(format!("udp://{endpoint}"))
        .unwrap()
        .open_pool(&PoolRef::name("sensors"))
        .unwrap();
    assert!(matches!(pool.follow_view(Read::new()),Err(error) if error.kind()==ErrorKind::Corrupt));
    server.join().unwrap();
}
