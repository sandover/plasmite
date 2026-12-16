//! Purpose: End-to-end tests for authenticated remote HTTPS server/client behavior.
//! Exports: None (integration test module).
//! Role: Validate remote append/get/tail and error propagation across TCP.
//! Invariants: Uses loopback-only server with temp pool directory.
//! Invariants: Bounded waits avoid test flakiness.
//! Invariants: Server processes are cleaned up on drop.

use plasmite::api::{
    ErrorKind, Feed, Pool, PoolOptions, PoolRef, Read as ReadOptions, RemoteClient, RemotePool,
    Since, access,
};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::sleep;
use std::time::{Duration, Instant};

pub mod support;
use support::server::TestServer;

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

#[test]
fn legacy_files_appear_alongside_readable_pools() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    std::fs::write(
        temp.path().join("archive.plasmite"),
        include_bytes!("fixtures/pool-v1.3.0.plasmite"),
    )?;
    drop(Pool::create(
        temp.path().join("live.plasmite"),
        PoolOptions::new(65536),
    )?);

    let local = plasmite::Client::new().with_pool_dir(temp.path());
    let infos = local.list_pools()?;
    assert_eq!(infos.len(), 2);
    assert!(infos.iter().any(|entry| {
        entry
            .warning
            .as_ref()
            .is_some_and(|warning| warning.contains("Read it with Plasmite 1.3"))
    }));
    assert!(
        infos
            .iter()
            .any(|entry| entry.path.ends_with("live.plasmite") && entry.warning.is_none())
    );

    let server = TestServer::try_start(temp.path())?;
    let url = format!("{}/pools", server.local_url);
    let received: Value = ureq::get(&url).call()?.into_json()?;
    let events = ureq::get(&url).set("Accept", "text/event-stream").call()?;
    let snapshot = read_pool_event(&mut BufReader::new(events.into_reader()))?;
    assert_eq!(snapshot["available"], true);
    assert!(
        snapshot["pools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "live" && entry["ring"].is_object())
    );
    let mcp: Value = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"plasmite_pool_list","arguments":{}}
        }),
    )?
    .into_json()?;
    for list in [
        &received["pools"],
        &snapshot["pools"],
        &mcp["result"]["structuredContent"]["pools"],
    ] {
        let list = list.as_array().expect("list entries");
        assert_eq!(list.len(), 2);
        let archive = list
            .iter()
            .find(|entry| entry["name"] == "archive")
            .unwrap();
        assert!(
            archive["warning"]
                .as_str()
                .unwrap()
                .contains("Read it with Plasmite 1.3")
        );
        assert_eq!(archive["bounds"], json!({}));
        assert!(
            list.iter()
                .any(|entry| entry["name"] == "live" && entry.get("warning").is_none())
        );
    }
    let client = server.client()?;
    assert!(
        client
            .list_pools()?
            .iter()
            .any(|entry| entry.warning.is_some())
    );
    Ok(())
}

#[test]
fn batch_feeds_over_https_publish_together_and_return_receipts() -> TestResult<()> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};

    let directory = tempfile::tempdir()?;
    let path = directory.path().join("batched.plasmite");
    drop(Pool::create(&path, PoolOptions::new(65536))?);
    let server = TestServer::start_with_args(directory.path(), &["--max-body-bytes", "256"]);
    let state = directory.path().join(".plasmite-serve");
    let identity: Value = serde_json::from_slice(&std::fs::read(state.join("identity.json"))?)?;
    let file = state.join(identity["cert_file"].as_str().ok_or("certificate file")?);
    let mut roots = rustls::RootCertStore::empty();
    roots.add(
        CertificateDer::pem_file_iter(file)?
            .next()
            .ok_or("missing PEM")??,
    )?;
    let agent = ureq::AgentBuilder::new()
        .tls_config(Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        ))
        .build();
    let key = access::AccessKey::parse(server.access_key())?;
    let batch = || {
        agent
            .post(&format!("{}/pools/batched/feed-many", server.remote_url))
            .set("Authorization", &format!("Bearer {}", key.secret_hex()))
            .set("Content-Type", "application/json")
    };
    let small_batch = r#"{"messages":[{"data":{"oversized":true}}]}"#;
    let oversized = format!("{small_batch:257}");
    for (reply, message) in [
        (
            batch().send_string(&oversized),
            "request declares 257 bytes and the limit is 256 bytes",
        ),
        (
            batch().send(oversized.as_bytes()),
            "request body uses at least 257 bytes and the limit is 256 bytes",
        ),
    ] {
        let Err(ureq::Error::Status(413, response)) = reply else {
            panic!("expected an oversized request error");
        };
        assert_eq!(response.header("plasmite-version"), Some("2"));
        let body: Value = response.into_json()?;
        assert_eq!(body["error"]["kind"], "Usage");
        assert_eq!(body["error"]["message"], message);
    }
    let bad = batch().send_string(
        r#"{"messages":[{"data":{"ok":true}},{"data":{"a/b":[-9223372036854775809]}}]}"#,
    );
    let Err(ureq::Error::Status(400, response)) = bad else {
        panic!("expected an invalid batch")
    };
    let error: Value = response.into_json()?;
    assert_eq!(error["error"]["kind"], "Usage");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("-9223372036854775809 at /data/a~1b/0")
    );
    let single = agent
        .post(&format!("{}/pools/batched/feed", server.remote_url))
        .set("Authorization", &format!("Bearer {}", key.secret_hex()))
        .set("Content-Type", "application/json")
        .send_string(r#"{"data":{},"tags":[""]}"#);
    let batch_with_empty =
        batch().send_string(r#"{"messages":[{"data":{"ok":true}},{"data":{},"tags":[""]}]}"#);
    for rejected in [single, batch_with_empty] {
        let Err(ureq::Error::Status(400, response)) = rejected else {
            panic!("expected an empty tag error");
        };
        let error: Value = response.into_json()?;
        assert_eq!(error["error"]["kind"], "Usage");
    }
    let remote = server
        .client()?
        .open_pool(&PoolRef::name("batched"), false)?;
    assert!(remote.fetch(ReadOptions::new())?.next_message()?.is_none());

    let at_limit = r#"{"messages":[{"data":{"native":"AP8="},"tags":["test","site","test"],"source":"cam","meta":{"types":{"/data/native":"bytes/base64"}}},{"data":{"n":9223372036854775807}}],"durability":"flush"}"#;
    let reply: Value = batch()
        .send_string(&format!("{at_limit:256}"))?
        .into_json()?;
    let receipts = reply["receipts"].as_array().ok_or("batch needs receipts")?;
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].as_object().unwrap().len(), 2);
    assert_eq!(receipts[0]["seq"], 1);
    assert_eq!(receipts[1]["seq"], 2);
    let mut read = remote.fetch(ReadOptions::new())?;
    let first: Value = serde_json::from_str(&read.next_json_line()?.ok_or("missing first")?)?;
    let second: Value = serde_json::from_str(&read.next_json_line()?.ok_or("missing second")?)?;
    assert!(read.next_json_line()?.is_none());
    assert_eq!(first["meta"]["sender"], "integration-test");
    assert_eq!(first["meta"]["tags"], json!(["test", "site", "test"]));
    assert_eq!(first["meta"]["source"], "cam");
    assert_eq!(first["meta"]["types"]["/data/native"], "bytes/base64");
    assert_eq!(first["time"], receipts[0]["time"]);
    assert_eq!(second["time"], receipts[1]["time"]);
    assert_eq!(second["data"]["n"], i64::MAX);
    let mut filtered = remote.fetch(ReadOptions::new().tags(["site", "test"]))?;
    assert_eq!(filtered.next_message()?.unwrap().seq, 1);
    assert!(filtered.next_message()?.is_none());

    let original = r#"{"z":1e+20, "native":"AP8=","a":1}"#;
    let incoming = format!(
        r#"{{"seq":99,"time":"1970-01-01T00:00:00.000000000Z","meta":{{"tags":["pipe"],"sender":"source-writer","source":"cam","types":{{"/data/native":"bytes/base64"}}}},"data":{original}}}"#,
    );
    let forwarded = plasmite::view::MessageView::forwarded_json_line(incoming.as_bytes())?
        .expect("checked compact message");
    let second = plasmite::view::MessageView::from_typed_json(
        &json!({"followup": true}),
        Vec::new(),
        None,
        Default::default(),
    )?;
    let receipts =
        remote.feed_many_views(&[forwarded, second], plasmite::api::Durability::Flush)?;
    assert_eq!(
        receipts
            .iter()
            .map(|receipt| receipt.seq)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    let line = remote
        .fetch(ReadOptions::after(2))?
        .next_json_line()?
        .expect("forwarded message");
    assert!(line.contains(original), "{line}");
    let record: Value = serde_json::from_str(&line)?;
    assert_eq!(record["meta"]["sender"], "integration-test");
    assert_eq!(record["meta"]["source"], "cam");
    assert_eq!(record["meta"]["tags"], json!(["pipe"]));
    assert_eq!(record["meta"]["types"]["/data/native"], "bytes/base64");
    Ok(())
}

#[test]
fn default_http_request_body_limit_is_inclusive() -> TestResult<()> {
    let directory = tempfile::tempdir()?;
    drop(Pool::create(
        directory.path().join("events.plasmite"),
        PoolOptions::new(65536),
    )?);
    let server = TestServer::try_start(directory.path())?;
    let url = format!("{}/pools/events/feed", server.local_url);
    let request = || ureq::post(&url).set("Content-Type", "application/json");

    let mut body = br#"{"data":{"ok":true}}"#.to_vec();
    body.resize(1024 * 1024 + 1, b' ');
    let Err(ureq::Error::Status(413, response)) = request().send_bytes(&body) else {
        panic!("the default body limit must reject 1 MiB plus one byte");
    };
    let error: Value = response.into_json()?;
    assert_eq!(error["error"]["kind"], "Usage");
    assert_eq!(
        error["error"]["message"],
        "request declares 1048577 bytes and the limit is 1048576 bytes"
    );
    body.pop();
    let receipt: Value = request().send_bytes(&body)?.into_json()?;
    assert_eq!(receipt["seq"], 1);
    Ok(())
}

#[test]
fn public_rust_batch_client_reads_until_the_remote_boundary() -> TestResult<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("batched.plasmite");
    drop(Pool::create(&path, PoolOptions::new(65536))?);
    let server = TestServer::try_start(directory.path())?;
    let pool = plasmite::Pool::open(format!("{}/batched", server.local_url))?;
    let values: Vec<_> = (0..20).map(|number| json!({"number": number})).collect();
    let receipts = pool.writer().tags(["batch"]).feed_many(&values)?;
    let mut reader = pool.reader().tags(["batch"]).fetch()?;
    let mut messages = Vec::new();
    while reader.recv_many(&mut messages, 7)? > 0 {}
    assert_eq!(messages.len(), values.len());
    for ((message, receipt), expected) in messages.iter().zip(receipts).zip(values) {
        assert_eq!((message.seq(), message.time()), (receipt.seq, receipt.time));
        assert_eq!(message.data::<Value>()?, expected);
    }
    Ok(())
}

fn fetch_message(
    pool: &RemotePool,
    seq: u64,
) -> Result<plasmite::api::Message, Box<plasmite::api::Error>> {
    pool.fetch(ReadOptions::since(Since::Seq(seq)))?
        .next_message()?
        .ok_or_else(|| Box::new(plasmite::api::Error::new(ErrorKind::NotFound).with_seq(seq)))
}

#[test]
fn remote_append_and_get() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("chat");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let payload = json!({"kind": "note", "body": "hello"});
    let message = pool.feed(&payload, Feed::default())?;

    let fetched = fetch_message(&pool, message.seq)?;
    assert_eq!(fetched.seq, message.seq);
    assert_eq!(fetched.data()?, &payload);
    Ok(())
}

#[test]
fn http_feed_preserves_native_byte_markers_when_resuming() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("bytes");
    plasmite::api::LocalClient::new()
        .with_pool_dir(temp.path())
        .create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;

    let agent = ureq::AgentBuilder::new().build();
    let base_url = format!("{}/pools/bytes", server.local_url);
    let plain = json!({"data": {"bytes": "AAH/"}});
    let typed = json!({
        "data": {"bytes": "AAH/"},
        "meta": {"types": {"/data/bytes": "bytes/base64"}, "source": "sensor-west"}
    });
    for input in [plain, typed.clone()] {
        agent.post(&format!("{base_url}/feed")).send_json(input)?;
    }
    for meta in [
        json!({"sender": "spoof"}),
        json!({"tags": ["wrong location"]}),
        json!({"unknown": false}),
    ] {
        let reply = agent
            .post(&format!("{base_url}/feed"))
            .send_json(json!({"data": {}, "meta": meta}));
        assert!(matches!(reply, Err(ureq::Error::Status(400, _))));
    }
    let response = agent.get(&format!("{base_url}/fetch?after=1")).call()?;
    let mut line = String::new();
    BufReader::new(response.into_reader()).read_line(&mut line)?;
    let file = std::fs::read(temp.path().join("bytes.plasmite"))?;
    assert!(
        file.split_inclusive(|&byte| byte == b'\n')
            .any(|stored| stored == line.as_bytes())
    );
    let message: Value = serde_json::from_str(&line)?;
    assert_eq!(message["seq"], 2);
    assert_eq!(message["data"], typed["data"]);
    assert_eq!(message["meta"]["types"], typed["meta"]["types"]);
    assert_eq!(message["meta"]["source"], "sensor-west");

    let pool = client.open_pool(&pool_ref, false)?;
    let message = pool.fetch(ReadOptions::after(1))?.next_message()?.unwrap();
    assert_eq!(
        message.field("bytes")?.unwrap().span(),
        Some(&[0, 1, 255][..])
    );
    Ok(())
}

#[test]
fn public_rust_reader_resumes_after_remote_wait_expires() -> TestResult<()> {
    let directory = tempfile::tempdir()?;
    let server = TestServer::try_start(directory.path())?;
    let pool = plasmite::Pool::options()
        .create(true)
        .open(format!("{}/public-reader", server.local_url))?;
    let mut reader = pool.follow()?;
    assert!(reader.recv_timeout(Duration::from_millis(20))?.is_none());

    let receipt = pool
        .feed(&json!({"hello":"world"}))?
        .expect("remote receipt");
    let received = reader
        .recv_timeout(Duration::from_secs(2))?
        .expect("first remote message");
    assert_eq!(received.seq(), receipt.seq());
    assert_eq!(received.time(), receipt.time());
    assert_eq!(received.data::<Value>()?, json!({"hello":"world"}));
    Ok(())
}

#[test]
fn keyed_feed_stamps_sender_and_forwarding_uses_the_destination_identity() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let server = TestServer::try_start(dir.path())?;
    let client = server.client()?;
    let remote = client.create_pool(&PoolRef::name("notes"), PoolOptions::new(65536))?;
    let sent = remote.feed(
        &json!({"n":7}),
        Feed::new().source("agent:writer").tags(["note"]),
    )?;
    let received = fetch_message(&remote, sent.seq)?;
    assert_eq!(received.sender(), Some("integration-test"));
    assert_eq!(received.source(), Some("agent:writer"));
    assert_eq!((received.seq, received.time), (sent.seq, sent.time));
    assert_eq!(received.tags()?, ["note"]);
    assert_eq!(received.data()?, &json!({"n":7}));
    let mut local = Pool::create(dir.path().join("copy.plasmite"), PoolOptions::new(65536))?;
    let copy = local.feed(&received, Feed::new())?;
    assert_eq!(copy.sender(), None);
    assert_eq!(copy.source(), Some("agent:writer"));
    assert_eq!(copy.data()?, received.data()?);
    assert_eq!(copy.tags()?, received.tags()?);
    Ok(())
}

#[test]
fn pool_descriptions_round_trip_through_http() -> TestResult<()> {
    use plasmite::api::PoolDescription;

    let dir = tempfile::tempdir()?;
    let server = TestServer::try_start(dir.path())?;
    let client = server.client()?;
    let description = PoolDescription {
        about: Some("Deployment updates".into()),
        example: Some(json!({"deployed":true})),
    };
    let pool = client.create_pool(
        &PoolRef::name("deploys"),
        PoolOptions::new(65536).with_description(description.clone()),
    )?;
    assert_eq!(pool.info()?.description, description);
    assert_eq!(client.list_pools()?[0].description, description);
    pool.set_description(PoolDescription::default())?;
    assert_eq!(pool.info()?.description, PoolDescription::default());
    Ok(())
}

#[test]
fn remote_delete_sends_no_body_and_reuses_connection() -> TestResult<()> {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let client = RemoteClient::new(format!("http://{}", listener.local_addr()?))?;
    let (done_tx, done_rx) = mpsc::channel();
    let server = std::thread::spawn(move || -> std::io::Result<Vec<usize>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline || done_rx.try_recv().is_ok() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "client did not connect to the wire server",
                        ));
                    }
                    sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error),
            }
        };
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut body_lengths = Vec::new();
        for (request_line, response) in [
            ("DELETE /pools/shared HTTP/1.1", "{\"ok\":true}"),
            ("GET /pools HTTP/1.1", "{\"pools\":[]}"),
        ] {
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                assert!(headers.len() < 8192, "request headers exceed test limit");
                let mut byte = [0];
                socket.read_exact(&mut byte)?;
                headers.push(byte[0]);
            }
            let headers = String::from_utf8(headers).expect("UTF-8 request headers");
            assert_eq!(headers.lines().next(), Some(request_line));
            let headers = headers.to_ascii_lowercase();
            assert!(!headers.contains("transfer-encoding:"));
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map(|value| value.trim().parse::<usize>().expect("content length"))
                .unwrap_or(0);
            assert!(length <= 1024, "request body exceeds test limit");
            // Drain any unexpected body so the final framing assertion fails
            // deterministically instead of racing a socket close.
            socket.read_exact(&mut vec![0; length])?;
            body_lengths.push(length);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{response}",
                response.len()
            )?;
            socket.flush()?;
        }
        // Keep the connection open until the client consumes the last response.
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(std::io::Error::other)?;
        Ok(body_lengths)
    });

    let result: TestResult<bool> = (|| {
        client.delete_pool(&PoolRef::name("shared"))?;
        Ok(client.list_pools()?.is_empty())
    })();
    let _ = done_tx.send(());
    let body_lengths = server.join().expect("wire server")?;
    assert!(result?);
    assert_eq!(body_lengths, [0, 0], "DELETE and GET must send no body");
    Ok(())
}

#[test]
fn remote_feed_receipt_and_forwarding_preserve_data_and_tags() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    let client = server.client()?;
    let pool = client.create_pool(&PoolRef::name("receipt"), PoolOptions::new(1024 * 1024))?;
    let tags = ["heartbeat"];
    let data = json!({"x": "y"});
    let seed = pool.feed(&data, Feed::new().tags(tags))?;
    let message = fetch_message(&pool, seed.seq)?;
    let receipt = pool.feed(&message, Feed::new())?;
    assert_eq!(receipt.seq, seed.seq + 1);
    let mut reader = pool.follow(ReadOptions::since(Since::Seq(receipt.seq)))?;
    let copied = reader.next_message()?.expect("forwarded message");
    assert_eq!((copied.seq, copied.time), (receipt.seq, receipt.time));
    assert_eq!(copied.data()?, &data);
    assert_eq!(copied.tags()?, tags);

    let before = pool.info()?.bounds;
    let invalid = br#"{"x":9223372036854775808}"#;
    let error = pool
        .feed(plasmite::api::FeedInput::Json(invalid), Feed::new())
        .expect_err("integers outside the signed range cannot append");
    assert_eq!(error.kind(), ErrorKind::Usage);
    assert!(error.to_string().contains("/data/x"));
    assert_eq!(pool.info()?.bounds, before);
    Ok(())
}

#[test]
fn remote_fetch_and_follow_reject_corrupted_records() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let pool_dir = temp_dir.path();
    let pool_path = pool_dir.join("bad-record.plasmite");
    let mut raw_pool = Pool::create(&pool_path, PoolOptions::new(1024 * 1024))?;
    let large = "x".repeat(160 * 1024);
    raw_pool.feed(&json!({"id": "valid prefix"}), Feed::default())?;
    raw_pool.feed(&json!({"padding": large}), Feed::default())?;
    raw_pool.feed(&json!({"id": "unique record body"}), Feed::default())?;
    drop(raw_pool);
    let mut bytes = std::fs::read(&pool_path)?;
    let marker = b"unique record body";
    let at = bytes
        .windows(marker.len())
        .position(|part| part == marker)
        .unwrap();
    bytes[at] ^= 1;
    std::fs::write(&pool_path, bytes)?;

    let server = TestServer::try_start(pool_dir)?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("bad-record");
    let pool = client.open_pool(&pool_ref, false)?;

    let err = fetch_message(&pool, 3).expect_err("corrupt record");
    assert_eq!(err.kind(), ErrorKind::Corrupt);

    let mut fetch = pool.fetch(ReadOptions::after(0))?;
    let first = fetch.next_message()?.expect("valid prefix");
    assert_eq!(first.seq, 1);
    let second = fetch.next_message()?.expect("record above batch budget");
    assert_eq!(second.seq, 2);
    assert_eq!(second.data()?["padding"].as_str(), Some(large.as_str()));
    let err = fetch.next_message().expect_err("corrupt suffix");
    assert_eq!(err.kind(), ErrorKind::Corrupt);

    let options = ReadOptions::since(Since::Seq(3));
    let err = pool
        .follow(options)?
        .next_message()
        .expect_err("corrupt record");
    assert_eq!(err.kind(), ErrorKind::Corrupt);
    Ok(())
}

#[test]
fn remote_tail_streams_in_order() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("tail");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let first = pool.feed(&json!({"n": 1}), Feed::default())?;
    let second = pool.feed(&json!({"n": 2}), Feed::default())?;

    let options = ReadOptions::since(Since::Seq(first.seq));
    let mut tail = pool.follow(options)?;

    let msg1 = tail.next_message()?.expect("first message");
    let msg2 = tail.next_message()?.expect("second message");
    assert_eq!(msg1.seq, first.seq);
    assert_eq!(msg2.seq, second.seq);
    Ok(())
}

#[test]
fn remote_tail_reconnects_with_stable_since_seq_without_duplicates() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("tail-reconnect");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;

    let first = pool.feed(&json!({"seq": 1}), Feed::default())?;
    let second = pool.feed(&json!({"seq": 2}), Feed::default())?;

    let mut first_tail = pool.fetch(ReadOptions::since(Since::Oldest))?;
    let message_one = first_tail.next_message()?.expect("first replay message");
    let message_two = first_tail.next_message()?.expect("second replay message");
    assert_eq!(message_one.seq, first.seq);
    assert_eq!(message_two.seq, second.seq);
    assert!(
        first_tail.next_message()?.is_none(),
        "replay tail should stop after max_messages"
    );

    let third = pool.feed(&json!({"seq": 3}), Feed::default())?;
    let fourth = pool.feed(&json!({"seq": 4}), Feed::default())?;

    let mut reconnect_tail = pool.fetch(ReadOptions::since(Since::Seq(message_two.seq + 1)))?;
    let resume_three = reconnect_tail
        .next_message()?
        .expect("first resumed message");
    let resume_four = reconnect_tail
        .next_message()?
        .expect("second resumed message");
    assert_eq!(resume_three.seq, third.seq);
    assert_eq!(resume_four.seq, fourth.seq);
    assert_ne!(resume_three.seq, message_one.seq);
    assert!(
        reconnect_tail.next_message()?.is_none(),
        "resumed tail should stop after max_messages"
    );
    Ok(())
}

#[test]
fn remote_tail_cancel_under_active_writes_is_prompt() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let base_client = server.client()?;
    let pool_ref = PoolRef::name("tail-cancel-active");

    base_client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;

    let append_client = base_client.clone();
    let writer_pool = append_client.open_pool(&pool_ref, false)?;
    let tail_pool = base_client.open_pool(&pool_ref, false)?;
    // Complete the HTTPS setup within the client's request deadline before
    // starting the writer. The one-second assertion covers cancellation.
    let mut tail = tail_pool.follow(ReadOptions::since(Since::Oldest))?;

    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));

    let (first_message_tx, first_message_rx) = mpsc::channel::<()>();

    let done_writer = Arc::clone(&done);
    let writer = std::thread::spawn(move || -> Result<(), String> {
        let mut seq = 0u64;
        while !done_writer.load(Ordering::Acquire) {
            let payload = json!({"seq": seq});
            writer_pool
                .feed(&payload, Feed::default())
                .map(|_| ())
                .map_err(|err| err.to_string())?;
            seq += 1;
            if seq > 1_000 {
                break;
            }
            sleep(Duration::from_millis(10));
        }
        Ok(())
    });

    let cancel_tail = Arc::clone(&cancel);
    let done_tail = Arc::clone(&done);
    let reader = std::thread::spawn(move || -> Result<usize, String> {
        let mut observed = 0usize;
        loop {
            if cancel_tail.load(Ordering::Acquire) {
                tail.close();
                return Ok(observed);
            }
            if tail
                .next_message()
                .map_err(|err| err.to_string())?
                .is_some()
            {
                if observed == 0 {
                    first_message_tx
                        .send(())
                        .map_err(|err| format!("failed to signal first message: {err}"))?;
                }
                observed += 1;
            }
            if observed > 2_000 || done_tail.load(Ordering::Acquire) {
                return Ok(observed);
            }
        }
    });

    first_message_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|err| format!("tail did not observe a message before cancel: {err}"))?;

    let start = Instant::now();
    cancel.store(true, Ordering::Release);
    let observed = reader
        .join()
        .map_err(|_| std::io::Error::other("reader thread panicked"))?
        .map_err(std::io::Error::other)?;
    done.store(true, Ordering::Release);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "cancellation path was unexpectedly slow"
    );

    assert!(
        observed > 0,
        "expected at least one message before cancellation"
    );
    writer
        .join()
        .map_err(|_| std::io::Error::other("writer thread panicked"))?
        .map_err(std::io::Error::other)?;
    Ok(())
}

#[test]
fn remote_errors_propagate_kind() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let err = match client.open_pool(&PoolRef::name("missing"), false) {
        Ok(_) => return Err("expected missing pool error".into()),
        Err(err) => err,
    };
    assert_eq!(err.kind(), ErrorKind::NotFound);
    Ok(())
}

#[test]
fn remote_auth_requires_a_valid_named_access_key() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;

    let missing = access::status(&server.remote_url)?;
    assert!(!missing.credentials_saved);
    assert_eq!(missing.reachable, Some(true));
    assert_eq!(missing.accepted, None);

    let key_fields: Vec<_> = server.access_key().split('.').collect();
    let wrong_secret = if key_fields[2] == "0".repeat(64) {
        "1".repeat(64)
    } else {
        "0".repeat(64)
    };
    let invalid_key = format!("{}.{}.{}", key_fields[0], key_fields[1], wrong_secret);
    let invalid = RemoteClient::with_access_key(server.remote_url.clone(), &invalid_key)?;
    let err = invalid.list_pools().expect_err("invalid access key");
    assert_eq!(err.kind(), ErrorKind::Permission);

    let client = server.client()?;
    client.create_pool(&PoolRef::name("alpha"), PoolOptions::new(1024 * 1024))?;
    let pools = client.list_pools()?;
    assert!(pools.iter().any(|pool| {
        pool.path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "alpha.plasmite")
    }));
    Ok(())
}

#[test]
fn remote_rejects_path_pool_names() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;

    let create_url = format!("{}/pools", server.local_url);
    let create_body = r#"{"pool":"/tmp/evil","size_bytes":1024}"#;
    match ureq::post(&create_url)
        .set("Content-Type", "application/json")
        .send_string(create_body)
    {
        Ok(_) => return Err("expected create to fail with Usage error".into()),
        Err(ureq::Error::Status(code, resp)) => {
            assert_eq!(code, 400);
            let body = resp.into_string()?;
            let value: Value = serde_json::from_str(&body)?;
            assert_eq!(value["error"]["kind"], "Usage");
        }
        Err(err) => return Err(err.into()),
    }

    let open_url = format!("{}/pools/%2Ftmp%2Fevil", server.local_url);
    match ureq::put(&open_url).call() {
        Ok(_) => return Err("expected open to fail with Usage error".into()),
        Err(ureq::Error::Status(code, resp)) => {
            assert_eq!(code, 400);
            let body = resp.into_string()?;
            let value: Value = serde_json::from_str(&body)?;
            assert_eq!(value["error"]["kind"], "Usage");
        }
        Err(err) => return Err(err.into()),
    }

    Ok(())
}

#[test]
fn remote_put_creates_pool_once_without_replacing_it() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let url = format!("{}/pools/events", server.local_url);
    let missing = ureq::get(&url).call().unwrap_err();
    assert!(matches!(missing, ureq::Error::Status(404, _)));

    let created: Value = ureq::put(&url).call()?.into_json()?;
    assert_eq!(created["pool"]["file_size"], 4 * 1024 * 1024);
    let client = server.client()?;
    let pool_ref = PoolRef::name("events");
    let pool = client.open_pool(&pool_ref, false)?;
    let first = pool.feed(&json!({"hello": "world"}), Feed::default())?;

    let reopened: Value = ureq::put(&url).call()?.into_json()?;
    let opened: Value = ureq::get(&url).call()?.into_json()?;
    for field in ["incarnation", "file_size", "bounds"] {
        assert_eq!(opened["pool"][field], reopened["pool"][field]);
    }
    assert_eq!(
        created["pool"]["incarnation"],
        reopened["pool"]["incarnation"]
    );
    assert!(!reopened["pool"]["incarnation"].is_null());
    assert_eq!(
        fetch_message(&pool, first.seq)?.data()?,
        &json!({"hello": "world"})
    );
    Ok(())
}

#[test]
fn remote_list_delete_and_info() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("info");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let info = client.pool_info(&pool_ref)?;
    assert!(info.file_size >= 1024 * 1024);

    let pools = client.list_pools()?;
    assert!(
        pools
            .iter()
            .any(|pool| pool.path.ends_with("info.plasmite"))
    );

    client.delete_pool(&pool_ref)?;
    let pools = client.list_pools()?;
    assert!(
        !pools
            .iter()
            .any(|pool| pool.path.ends_with("info.plasmite"))
    );
    Ok(())
}

#[test]
fn remote_corrupt_errors() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let pool_dir = temp_dir.path();
    let server = TestServer::try_start(pool_dir)?;
    let client = server.client()?;

    let corrupt_path = pool_dir.join("bad.plasmite");
    std::fs::write(&corrupt_path, b"NOPE")?;
    let err = match client.open_pool(&PoolRef::name("bad"), false) {
        Ok(_) => return Err("expected corrupt pool error".into()),
        Err(err) => err,
    };
    assert_eq!(err.kind(), ErrorKind::Corrupt);
    Ok(())
}

#[test]
fn remote_json_tail_can_fail_closed_on_retention_gaps() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("tail-gap");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let first = pool.feed(&json!({"kind": "first"}), Feed::default())?;
    for i in 0..10_000 {
        pool.feed(
            &json!({"i": i, "padding": "x".repeat(64 * 1024)}),
            Feed::default(),
        )?;
        match fetch_message(&pool, first.seq) {
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::RetentionGap => break,
            Err(err) => return Err(err.into()),
        }
        if i == 9_999 {
            return Err("first sequence remained retained after filling pool".into());
        }
    }

    let mut failing = pool.follow(ReadOptions::since(Since::Seq(first.seq)).tags(["never"]))?;
    let err = failing
        .next_message()
        .expect_err("expected remote retention gap");
    assert_eq!(err.kind(), ErrorKind::RetentionGap);
    assert_eq!(err.seq(), Some(first.seq));
    let repeated = failing
        .next_message()
        .expect_err("the failure remains visible");
    assert_eq!(repeated.kind(), ErrorKind::RetentionGap);
    assert_eq!(repeated.missing(), err.missing());
    assert_eq!(repeated.next_seq(), err.next_seq());
    Ok(())
}

#[test]
fn remote_tail_filters_by_tags() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("tail-tags");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let first = pool.feed(
        &json!({"kind": "drop"}),
        Feed::default().tags(["drop".to_string()]),
    )?;
    let second = pool.feed(
        &json!({"kind": "keep"}),
        Feed::default().tags(["keep".to_string()]),
    )?;

    let options = ReadOptions::since(Since::Seq(first.seq)).tags(["keep"]);
    let mut tail = pool.follow(options)?;
    let msg = tail.next_message()?.expect("filtered message");
    assert_eq!(msg.seq, second.seq);
    assert_eq!(msg.data()?, &json!({"kind": "keep"}));
    Ok(())
}

#[test]
fn remote_tail_filters_by_tags_with_commas() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("tail-tags-commas");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let first = pool.feed(
        &json!({"kind": "drop"}),
        Feed::default().tags(["keep".to_string()]),
    )?;
    let second = pool.feed(
        &json!({"kind": "keep"}),
        Feed::default().tags(["keep,prod".to_string()]),
    )?;

    let options = ReadOptions::since(Since::Seq(first.seq)).tags(["keep,prod"]);
    let mut tail = pool.follow(options)?;
    let msg = tail.next_message()?.expect("filtered message");
    assert_eq!(msg.seq, second.seq);
    assert_eq!(msg.data()?, &json!({"kind": "keep"}));
    Ok(())
}

#[test]
fn remote_ui_routes_serve_single_page_html() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;

    let ui = ureq::get(&format!("{}/ui", server.local_url))
        .call()
        .expect("ui route");
    assert_eq!(ui.status(), 200);
    assert!(
        ui.header("content-type")
            .unwrap_or_default()
            .starts_with("text/html")
    );
    let body = ui.into_string()?;
    assert!(body.contains("Plasmite UI"));
    assert!(body.contains("href=\"/ui/map\""));

    let map = ureq::get(&format!("{}/ui/map", server.local_url))
        .call()
        .expect("map route");
    assert_eq!(map.status(), 200);
    assert!(
        map.header("content-security-policy")
            .unwrap_or_default()
            .contains("font-src 'self'")
    );
    assert!(map.into_string()?.contains("Plasmite Map"));

    let font = ureq::get(&format!("{}/ui/assets/inconsolata.woff2", server.local_url))
        .call()
        .expect("font asset");
    assert_eq!(font.status(), 200);
    assert_eq!(font.header("content-type"), Some("font/woff2"));
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut font.into_reader(), &mut bytes)?;
    assert!(bytes.starts_with(b"wOF2"));

    let common = ureq::get(&format!("{}/ui/assets/common.js", server.local_url))
        .call()
        .expect("shared UI script");
    assert_eq!(common.status(), 200);
    assert_eq!(
        common.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(common.into_string()?.contains("showDirectory"));

    let pool_view = ureq::get(&format!("{}/ui/pools/demo", server.local_url))
        .call()
        .expect("pool ui route");
    assert_eq!(pool_view.status(), 200);
    assert!(
        pool_view
            .header("content-type")
            .unwrap_or_default()
            .starts_with("text/html")
    );
    Ok(())
}

#[test]
fn pool_collection_stream_reports_ring_layout() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("ring");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    client.create_pool(&PoolRef::name("empty"), PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    pool.feed(&json!({"body": "short"}), Feed::default())?;
    pool.feed(&json!({"body": "x".repeat(2000)}), Feed::default())?;

    let response = ureq::get(&format!("{}/pools", server.local_url))
        .set("Accept", "text/event-stream")
        .timeout(Duration::from_secs(5))
        .call()
        .expect("pool collection stream");
    let body = read_pool_event(&mut BufReader::new(response.into_reader()))?;
    let pools = body["pools"].as_array().expect("pools array");
    let find = |name: &str| pools.iter().find(|pool| pool["name"] == name).expect(name);

    let ring = &find("ring")["ring"];
    let frames: Vec<(u64, u64)> = ring["frames"]
        .as_array()
        .expect("frames array")
        .iter()
        .map(|frame| {
            let at = |i: usize| frame[i].as_u64().expect("frame number");
            (at(0), at(1))
        })
        .collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].0, ring["tail"].as_u64().expect("tail"));
    assert_eq!(ring["first"], find("ring")["bounds"]["oldest"]);
    assert_eq!(frames[1].0, frames[0].0 + frames[0].1);
    assert_eq!(
        frames[1].0 + frames[1].1,
        ring["head"].as_u64().expect("head")
    );
    assert!(frames[1].1 > frames[0].1 + 1900);
    assert_eq!(
        frames[0].1 + frames[1].1,
        find("ring")["metrics"]["utilization"]["used_bytes"]
            .as_u64()
            .expect("used bytes")
    );
    assert_eq!(find("empty")["ring"]["frames"], json!([]));
    Ok(())
}

fn read_pool_event(reader: &mut impl BufRead) -> TestResult<Value> {
    let mut event = String::new();
    let mut data = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err("pool stream closed before an event".into());
        }
        if line == "\n" || line == "\r\n" {
            if event.is_empty() {
                continue;
            }
            assert_eq!(event, "pools");
            return Ok(serde_json::from_str(&data)?);
        }
        if let Some(value) = line.strip_prefix("event: ") {
            event = value.trim_end().to_string();
        } else if let Some(value) = line.strip_prefix("data: ") {
            data.push_str(value.trim_end());
        }
    }
}

/// How soon a pool change must reach the stream: the server checks every 200 ms
/// and then takes a snapshot, so a busy debug build needs room. Much longer than
/// this would mean the stream had stopped pushing.
const PUSH_WITHIN: Duration = Duration::from_secs(3);

#[test]
fn local_ui_pool_stream_sends_changes_and_stays_quiet() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let response = ureq::get(&format!("{}/pools", server.local_url))
        .set("Accept", "text/event-stream")
        .timeout(Duration::from_secs(5))
        .call()?;
    assert_eq!(response.status(), 200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(response.header("vary"), Some("Accept"));
    let mut reader = BufReader::new(response.into_reader());
    let first = read_pool_event(&mut reader)?;
    let response = ureq::get(&format!("{}/pools", server.local_url)).call()?;
    assert_eq!(response.header("vary"), Some("Accept"));
    assert_eq!(response.into_json::<Value>()?, json!({"pools": []}));
    assert_eq!(first, json!({"pools": [], "available": true}));

    let pool_ref = PoolRef::name("changing");
    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let created_at = Instant::now();
    let created = read_pool_event(&mut reader)?;
    assert!(created_at.elapsed() < PUSH_WITHIN);
    assert_eq!(created["pools"][0]["name"], "changing");

    let pool = client.open_pool(&pool_ref, false)?;
    let message = pool.feed(&json!({"n": 1}), Feed::default())?;
    let appended_at = Instant::now();
    let appended = read_pool_event(&mut reader)?;
    assert!(appended_at.elapsed() < PUSH_WITHIN);
    assert_eq!(appended["pools"][0]["bounds"]["newest"], message.seq);

    client.delete_pool(&pool_ref)?;
    let deleted_at = Instant::now();
    let deleted = read_pool_event(&mut reader)?;
    assert!(deleted_at.elapsed() < PUSH_WITHIN);
    assert_eq!(deleted["pools"], json!([]));

    // A pool that holds messages must also go quiet. Its message ages grow on
    // every read, and the stream must not count that as a change.
    let resting_ref = PoolRef::name("resting");
    client.create_pool(&resting_ref, PoolOptions::new(1024 * 1024))?;
    let resting = client.open_pool(&resting_ref, false)?;
    let last = resting.feed(&json!({"n": 1}), Feed::default())?;
    while read_pool_event(&mut reader)?["pools"][0]["bounds"]["newest"] != last.seq {}

    // A second reader thread lets this assertion time the idle interval from
    // the last event, instead of from when the HTTP request began.
    let (tx, rx) = mpsc::channel();
    let idle_reader = std::thread::spawn(move || {
        let _ = tx.send(read_pool_event(&mut reader).is_ok());
    });
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    idle_reader.join().expect("idle reader thread");
    Ok(())
}

#[test]
fn browser_reads_and_pool_info_share_the_pool_incarnation() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("ui-events");

    client.create_pool(&pool_ref, PoolOptions::new(1024 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    let created = pool.feed(&json!({"kind": "ui", "ok": true}), Feed::default())?;

    let info: Value = ureq::get(&format!("{}/pools/ui-events", server.local_url))
        .call()?
        .into_json()?;
    let incarnation = info["pool"]["incarnation"].as_str().expect("pool identity");
    let response = ureq::get(&format!(
        "{}/pools/ui-events/fetch?since={}&until=1",
        server.local_url, created.seq
    ))
    .call()
    .expect("local fetch request");
    assert_eq!(response.status(), 200);
    assert_eq!(response.header("content-type"), Some("application/jsonl"));
    assert_eq!(response.header("plasmite-incarnation"), Some(incarnation));
    let body = response.into_string()?;
    let mut lines = body.lines();
    assert_eq!(
        serde_json::from_str::<Value>(lines.next().unwrap())?["seq"],
        1
    );
    assert_eq!(
        serde_json::from_str::<Value>(lines.next().unwrap())?["type"],
        "complete"
    );
    Ok(())
}

#[test]
fn continuation_checks_incarnation_before_replacement_bounds() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let server = TestServer::try_start(dir.path())?;
    let client = server.client()?;
    let reference = PoolRef::name("replaced");
    let pool = client.create_pool(&reference, PoolOptions::new(65536))?;
    for n in 1..=3 {
        pool.feed(&json!({"n": n}), Feed::default())?;
    }
    let url = format!("{}/pools/replaced/fetch", server.local_url);
    let response = ureq::get(&url).call()?;
    let original = response.header("plasmite-incarnation").unwrap().to_owned();
    let _ = response.into_string()?;

    drop(pool);
    client.delete_pool(&reference)?;
    client.create_pool(&reference, PoolOptions::new(65536))?;

    let result = ureq::get(&url)
        .query("since", "2")
        .query("until", "3")
        .query("incarnation", &original)
        .call();
    let Err(ureq::Error::Status(status, response)) = result else {
        panic!("expected replacement to fail");
    };
    assert_eq!(status, 404);
    assert_eq!(response.into_json::<Value>()?["error"]["kind"], "NotFound");
    Ok(())
}

#[test]
fn local_ui_tail_reads_reported_oldest_after_small_pool_wrap() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let client = server.client()?;
    let pool_ref = PoolRef::name("wrapped");
    client.create_pool(&pool_ref, PoolOptions::new(64 * 1024))?;
    let pool = client.open_pool(&pool_ref, false)?;
    for i in 1..=450 {
        pool.feed(
            &json!({"message": format!("tick {i}"), "level": "info"}),
            Feed::default(),
        )?;
    }
    let oldest = pool.info()?.bounds.oldest_seq.expect("oldest");
    assert!(oldest > 1, "the pool must wrap and overwrite messages");

    let response = ureq::get(&format!(
        "{}/pools/wrapped/fetch?since={oldest}&until={oldest}",
        server.local_url
    ))
    .call()?;
    let body = response.into_string()?;
    let message: Value = serde_json::from_str(body.lines().next().unwrap())?;
    assert_eq!(message["seq"], oldest);
    Ok(())
}

fn mcp_payload(payload: &Value) -> Value {
    let mut payload = payload.clone();
    if payload.get("params").is_none() {
        payload["params"] = json!({});
    }
    payload["params"]["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientCapabilities":{}
    });
    payload
}

fn mcp_request(base_url: &str, payload: &Value) -> ureq::Request {
    let method = payload["method"].as_str().expect("MCP request method");
    let mut request = ureq::post(&format!("{base_url}/mcp"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream")
        .set("MCP-Protocol-Version", "2026-07-28")
        .set("Mcp-Method", method);
    let name = match method {
        "tools/call" | "events/stream" => payload["params"]["name"].as_str(),
        "resources/read" => payload["params"]["uri"].as_str(),
        _ => None,
    };
    if let Some(name) = name {
        request = request.set("Mcp-Name", name);
    }
    request
}

fn mcp_post(base_url: &str, payload: &Value) -> Result<ureq::Response, Box<ureq::Error>> {
    mcp_request(base_url, payload)
        .send_json(mcp_payload(payload))
        .map_err(Box::new)
}

#[test]
fn mcp_fetch_preserves_stored_json() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("events.plasmite");
    drop(Pool::create(&path, PoolOptions::new(65536))?);
    let data = r#"{"z":1e+20, "a":1}"#;
    plasmite::Pool::open(path.as_path())?.feed_json(data.as_bytes())?;
    let server = TestServer::try_start(dir.path())?;
    for include_time in [false, true] {
        let body = mcp_post(
            &server.local_url,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "name": "plasmite_fetch",
                    "arguments": {"pool": "events", "include_time": include_time},
                }
            }),
        )?
        .into_string()?;
        let result: Value = serde_json::from_str(&body)?;
        let message = &result["result"]["structuredContent"]["messages"][0];
        assert_eq!(message["seq"], 1, "{body}");
        assert_eq!(message.get("time").is_some(), include_time);
        assert!(body.contains(data), "{body}");
    }
    Ok(())
}

#[test]
fn mcp_events_filters_and_replays_from_a_pool_cursor() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let mut pool = Pool::create(
        temp_dir.path().join("project.plasmite"),
        PoolOptions::new(65536),
    )?;
    pool.feed(&json!({"n": 1}), Feed::new().tags(["handoff"]))?;

    let open = |id, cursor| -> TestResult<_> {
        let body = json!({
            "jsonrpc": "2.0", "id": id, "method": "events/stream",
            "params": {"name": "pool.message", "arguments": {"pool": "project", "tags": ["handoff"]},
                       "cursor": cursor, "heartbeatMs": 1000}
        });
        let response = mcp_request(&server.local_url, &body)
            .timeout(Duration::from_secs(5))
            .send_json(mcp_payload(&body))?;
        assert_eq!(response.header("Content-Type"), Some("text/event-stream"));
        Ok(BufReader::new(response.into_reader()))
    };
    let frame = |body: &mut BufReader<Box<dyn std::io::Read + Send + Sync>>| -> TestResult<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if body.read_line(&mut line)? == 0 {
                return Err("SSE stream ended before the next notification".into());
            }
            if let Some(data) = line.strip_prefix("data: ") {
                return Ok(serde_json::from_str(data)?);
            }
        }
    };

    let listed = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0", "id": 8, "method": "events/list"
        }),
    )?
    .into_json::<Value>()?;
    assert_eq!(listed["result"]["events"][0]["delivery"], json!(["push"]));
    let mut body = open(9, Value::Null)?;
    let active = frame(&mut body)?;
    assert_eq!(active["method"], "notifications/events/active");
    assert_eq!(active["params"]["truncated"], false);
    let first_cursor = active["params"]["cursor"].clone();
    assert_eq!(
        active["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
        9
    );

    pool.feed(&json!({"n": 2}), Feed::new().tags(["ignored"]))?;
    let heartbeat = frame(&mut body)?;
    assert_eq!(heartbeat["method"], "notifications/events/heartbeat");
    assert_ne!(heartbeat["params"]["cursor"], active["params"]["cursor"]);
    pool.feed(&json!({"n": 3}), Feed::new().tags(["handoff"]))?;
    let event = frame(&mut body)?;
    assert_eq!(event["method"], "notifications/events/event");
    assert_eq!(
        event["params"]["data"],
        json!({"pool": "project", "seq": "3"})
    );
    let cursor = event["params"]["cursor"].clone();
    drop(body);
    pool.feed(&json!({"n": 4}), Feed::new().tags(["handoff"]))?;

    let mut body = open(10, cursor)?;
    assert_eq!(frame(&mut body)?["params"]["truncated"], false);
    let replayed = frame(&mut body)?;
    assert_eq!(replayed["params"]["data"]["seq"], "4");
    drop(body);

    let large = json!({"message": "x".repeat(2048)});
    for _ in 0..40 {
        pool.feed(&large, Feed::new().tags(["handoff"]))?;
    }
    let oldest = pool.info()?.bounds.oldest_seq.unwrap();
    assert!(oldest > 4);
    let mut body = open(11, first_cursor)?;
    assert_eq!(frame(&mut body)?["params"]["truncated"], true);
    assert_eq!(
        frame(&mut body)?["params"]["data"]["seq"],
        oldest.to_string()
    );
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn dropping_a_pending_mcp_follow_frees_its_slot() -> TestResult<()> {
    use std::io::Write;

    let temp = tempfile::tempdir()?;
    let server = TestServer::start_with_read_limits(
        temp.path(),
        "http",
        &[("PLASMITE_TEST_LIVE_READ_LIMIT", "1")],
    );
    Pool::create(
        temp.path().join("pending.plasmite"),
        PoolOptions::new(65536),
    )?;
    let address = server.local_url.strip_prefix("http://").unwrap();
    let follow = |timeout_ms| {
        json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call","params":{
                "name":"plasmite_follow","arguments":{"pool":"pending","timeout_ms":timeout_ms}
            }
        })
    };
    let request = mcp_payload(&follow(60_000)).to_string();
    let start_request = || -> TestResult<std::net::TcpStream> {
        let mut socket = std::net::TcpStream::connect(address)?;
        write!(
            socket,
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: plasmite_follow\r\nContent-Length: {}\r\n\r\n{request}",
            request.len()
        )?;
        socket.set_nonblocking(true)?;
        Ok(socket)
    };
    let mut socket = start_request()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let probe = || -> TestResult<Value> {
        Ok(mcp_request(&server.local_url, &follow(0))
            .timeout(Duration::from_secs(1))
            .send_json(mcp_payload(&follow(0)))?
            .into_json::<Value>()?["result"]["structuredContent"]
            .clone())
    };
    loop {
        if probe()?["error_kind"] == "Busy" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "long MCP call never took the live slot"
        );
        // A probe can take the sole slot first. If the pending request
        // already received a response, open another one and try again.
        match socket.peek(&mut [0]) {
            Ok(_) => socket = start_request()?,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        sleep(Duration::from_millis(10));
    }
    drop(socket);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let result = probe()?;
        if result["error_kind"] != "Busy" {
            assert_eq!(result["messages"], json!([]));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "disconnected call held its live slot"
        );
        sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn remote_mcp_http_negotiates_both_versions_and_rejects_get() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;

    let response = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc":"2.0", "id":1, "method":"server/discover"
        }),
    )
    .expect("discovery");
    assert_eq!(response.status(), 200);
    assert!(
        response
            .header("content-type")
            .unwrap_or_default()
            .starts_with("application/json")
    );
    let discovery: Value = serde_json::from_str(&response.into_string()?)?;
    assert_eq!(discovery["id"], 1);
    assert_eq!(
        discovery["result"]["supportedVersions"],
        json!(["2026-07-28", "2025-11-25"])
    );

    let legacy_request = || {
        ureq::post(&format!("{}/mcp", server.local_url))
            .set("Content-Type", "application/json")
            .set("MCP-Protocol-Version", "2025-11-25")
    };
    let initialize = ureq::post(&format!("{}/mcp", server.local_url))
        .set("Content-Type", "application/json")
        .send_json(json!({"jsonrpc":"2.0", "id":2, "method":"initialize", "params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }}))?
        .into_json::<Value>()?;
    assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        legacy_request()
            .send_json(json!({"jsonrpc":"2.0", "method":"notifications/initialized"}))?
            .status(),
        202
    );
    let tools = legacy_request()
        .send_json(json!({"jsonrpc":"2.0", "id":3, "method":"tools/list"}))?
        .into_json::<Value>()?;
    assert!(tools["result"]["tools"].is_array());
    assert!(tools["result"].get("resultType").is_none());
    let missing = legacy_request()
        .send_json(
            json!({"jsonrpc":"2.0", "id":4, "method":"resources/read","params":{
                "uri":"plasmite:///pools/missing"
            }}),
        )?
        .into_json::<Value>()?;
    assert_eq!(missing["error"]["code"], -32002);

    let response_payload = ureq::post(&format!("{}/mcp", server.local_url))
        .set("Content-Type", "application/json")
        .set("MCP-Protocol-Version", "2025-11-25")
        .send_json(json!({
            "jsonrpc": "2.0",
            "id": 42,
            "result": {}
        }));
    assert!(matches!(response_payload, Err(ureq::Error::Status(400, _))));

    let unknown = mcp_post(
        &server.local_url,
        &json!({"jsonrpc":"2.0","id":43,"method":"missing/action","params":{}}),
    );
    assert!(matches!(unknown, Err(error) if matches!(*error, ureq::Error::Status(404, _))));

    match ureq::get(&format!("{}/mcp", server.local_url)).call() {
        Ok(_) => return Err("expected GET /mcp to be rejected".into()),
        Err(ureq::Error::Status(code, _)) => assert_eq!(code, 405),
        Err(err) => return Err(err.into()),
    }

    Ok(())
}

#[test]
fn remote_mcp_tool_flow_via_http_post() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;

    let tools_list = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {}
        }),
    )
    .expect("tools/list");
    let tools_json: Value = serde_json::from_str(&tools_list.into_string()?)?;
    let names = tools_json["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .collect::<Vec<_>>();
    assert!(names.contains(&"plasmite_pool_create"));
    assert!(names.contains(&"plasmite_pool_delete"));

    let create = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "plasmite_pool_create",
                "arguments": {"name":"flow","about":"Build output","example":{"step":"test"}}
            }
        }),
    )
    .expect("create");
    let create_json: Value = serde_json::from_str(&create.into_string()?)?;
    assert_eq!(
        create_json["result"]["structuredContent"]["pool"]["about"],
        "Build output"
    );
    assert_eq!(
        create_json["result"]["structuredContent"]["pool"]["example"]["step"],
        "test"
    );
    let resources: Value = serde_json::from_str(
        &mcp_post(
            &server.local_url,
            &json!({"jsonrpc":"2.0","method":"resources/list","id":101}),
        )?
        .into_string()?,
    )?;
    assert_eq!(
        resources["result"]["resources"][0]["description"],
        "Build output"
    );
    assert_eq!(
        create_json["result"]["structuredContent"]["pool"]["name"],
        json!("flow")
    );

    let feed_one = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "plasmite_feed",
                "arguments": { "pool": "flow", "data": {"n": 1} }
            }
        }),
    )
    .expect("feed one");
    let feed_one_json: Value = serde_json::from_str(&feed_one.into_string()?)?;
    let first_seq = feed_one_json["result"]["structuredContent"]["seq"]
        .as_u64()
        .expect("first seq");

    let feed_two = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "plasmite_feed",
                "arguments": { "pool": "flow", "data": {"n": 2} }
            }
        }),
    )
    .expect("feed two");
    let feed_two_json: Value = serde_json::from_str(&feed_two.into_string()?)?;
    let second_seq = feed_two_json["result"]["structuredContent"]["seq"]
        .as_u64()
        .expect("second seq");

    let read = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "plasmite_fetch",
                "arguments": {
                    "pool": "flow",
                    "since": first_seq + 1,
                    "count": 10
                }
            }
        }),
    )
    .expect("read");
    let read_json: Value = serde_json::from_str(&read.into_string()?)?;
    assert_eq!(
        read_json["result"]["structuredContent"]["messages"][0]["seq"],
        json!(second_seq)
    );

    let fetch = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "plasmite_fetch",
                "arguments": { "pool": "flow", "since": second_seq, "count": 1 }
            }
        }),
    )
    .expect("fetch");
    let fetch_json: Value = serde_json::from_str(&fetch.into_string()?)?;
    assert_eq!(
        fetch_json["result"]["structuredContent"]["messages"][0]["data"]["n"],
        json!(2)
    );

    let delete = mcp_post(
        &server.local_url,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "plasmite_pool_delete",
                "arguments": { "pool": "flow" }
            }
        }),
    )
    .expect("delete");
    let delete_json: Value = serde_json::from_str(&delete.into_string()?)?;
    assert_ne!(delete_json["result"]["isError"], json!(true));

    Ok(())
}

#[test]
fn remote_mcp_protocol_version_header_validation() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    });

    let mut unsupported = mcp_payload(&payload);
    unsupported["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    let response = mcp_request(&server.local_url, &payload)
        .set("MCP-Protocol-Version", "1900-01-01")
        .send_json(unsupported);
    let Err(ureq::Error::Status(400, response)) = response else {
        panic!("unsupported transport version was not rejected");
    };
    let rejected: Value = serde_json::from_str(&response.into_string()?)?;
    assert_eq!(rejected["error"]["code"], -32022);
    assert_eq!(
        rejected["error"]["data"],
        json!({
            "requested":"1900-01-01", "supported":["2026-07-28","2025-11-25"]
        })
    );

    let supported = mcp_post(&server.local_url, &payload).expect("supported protocol");
    assert_eq!(supported.status(), 200);

    let absent = ureq::post(&format!("{}/mcp", server.local_url))
        .set("Content-Type", "application/json")
        .send_json(mcp_payload(&payload));
    assert!(matches!(absent, Err(ureq::Error::Status(400, _))));
    Ok(())
}

#[test]
fn remote_mcp_origin_header_validation() -> TestResult<()> {
    let temp_dir = tempfile::tempdir()?;
    let server = TestServer::try_start(temp_dir.path())?;
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    });

    match mcp_request(&server.local_url, &payload)
        .set("Origin", "not a valid origin")
        .send_json(mcp_payload(&payload))
    {
        Ok(_) => return Err("expected invalid Origin to fail".into()),
        Err(ureq::Error::Status(code, _)) => assert_eq!(code, 403),
        Err(err) => return Err(err.into()),
    }

    let valid = mcp_request(&server.local_url, &payload)
        .set("Origin", &server.local_url)
        .send_json(mcp_payload(&payload))
        .expect("valid Origin");
    assert_eq!(valid.status(), 200);
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn http_follow_keeps_the_same_response_open_on_a_quiet_pool() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::start_with_read_limits(
        temp.path(),
        "http",
        &[("PLASMITE_TEST_READ_TIMEOUT_MS", "500")],
    );
    let client = server.client()?;
    let pool = client.create_pool(&PoolRef::name("events"), PoolOptions::new(65536))?;
    let url = format!("{}/pools/events/follow", server.local_url);
    let response = ureq::get(&url).timeout(Duration::from_secs(3)).call()?;
    let mut lines = BufReader::new(response.into_reader()).lines();
    for n in 1..=2 {
        sleep(Duration::from_millis(650));
        let saved = pool.feed(&json!({"n": n}), Feed::new())?;
        let line = lines.next().expect("follow remains open")?;
        let record: Value = serde_json::from_str(&line)?;
        assert_eq!(record["seq"], saved.seq, "{record}");
        assert_eq!(record["data"], json!({"n": n}));
    }
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn real_fetch_continues_after_cutoff_with_its_original_end() -> TestResult<()> {
    use plasmite::api::LocalClient;

    let temp = tempfile::tempdir()?;
    let server = TestServer::start_with_read_limits(
        temp.path(),
        "http",
        &[("PLASMITE_TEST_READ_TIMEOUT_MS", "300")],
    );
    let mut writer = LocalClient::new().with_pool_dir(temp.path()).create_pool(
        &PoolRef::name("history"),
        PoolOptions::new(24 * 1024 * 1024),
    )?;
    let payload = json!({"padding": "x".repeat(64 * 1024)});
    let count = 192;
    for _ in 0..count {
        writer.feed(&payload, Feed::new())?;
    }
    let url = format!("{}/pools/history/fetch", server.local_url);
    let request = |url: &str| -> TestResult<ureq::Response> {
        Ok(ureq::get(url).timeout(Duration::from_secs(5)).call()?)
    };
    let read = |response: ureq::Response, next: &mut u64| -> TestResult<Value> {
        let mut terminal = None;
        for line in BufReader::new(response.into_reader()).lines() {
            let record: Value = serde_json::from_str(&line?)?;
            assert!(terminal.is_none(), "record after stream ended");
            if let Some(seq) = record["seq"].as_u64() {
                assert_eq!(seq, *next);
                *next += 1;
            } else {
                terminal = Some(record);
            }
        }
        Ok(terminal.expect("one terminal record"))
    };

    let response = request(&url)?;
    // Let the initial response hit the socket's backpressure before draining it.
    sleep(Duration::from_millis(450));
    let mut next = 1;
    let mut terminal = read(response, &mut next)?;
    assert_eq!(
        terminal,
        json!({"type":"cutoff", "next_seq":next, "until":count})
    );
    assert!(next > 1 && next <= count);
    writer.feed(&json!({"after":"opening boundary"}), Feed::new())?;
    while next <= count {
        let start = next;
        terminal = read(
            request(&format!("{url}?since={start}&until={count}"))?,
            &mut next,
        )?;
        assert!(next > start);
    }
    assert_eq!(next, count + 1);
    assert_eq!(terminal, json!({"type":"complete"}));

    Ok(())
}

#[test]
fn ordinary_http_rejects_untrusted_origin_before_body_extraction() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    let response = ureq::post(&format!("{}/pools", server.local_url))
        .set("Origin", "https://untrusted.example")
        .set("Content-Type", "application/json")
        .send_string("{");
    assert!(matches!(response, Err(ureq::Error::Status(403, _))));
    Ok(())
}

#[test]
fn v2_live_reads_open_before_returning_and_fetch_is_finite() -> TestResult<()> {
    use plasmite::api::{Feed, Read, Since};

    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    let client = server.client()?;
    let name = PoolRef::name("v2");
    client.create_pool(&name, PoolOptions::new(65536))?;
    let pool = client.open_pool(&name, false)?;
    let first = pool.feed(&json!({"point":[1,2]}), Feed::new().tags(["gfx"]))?;
    let mut follow = pool.follow(Read::new().tags(["gfx"]))?;
    pool.feed(&json!({"ready":true}), Feed::new())?;
    let original = fetch_message(&pool, first.seq)?;
    let third = pool.feed(&original, Feed::new())?;
    let followed = follow.next_message()?.expect("next matching message");
    assert_eq!((followed.seq, followed.time), (third.seq, third.time));
    assert_eq!(followed.data()?, original.data()?);
    assert_eq!(followed.tags()?, original.tags()?);
    follow.close();

    let mut fetch = pool.fetch(Read::since(Since::Seq(2)))?;
    pool.feed(&json!({"later":true}), Feed::new())?;
    let frames = fetch.by_ref().collect::<Result<Vec<_>, _>>()?;
    let seqs: Vec<_> = frames.iter().map(|frame| frame.seq).collect();
    assert_eq!(seqs, [2, 3]);
    Ok(())
}

#[test]
fn v2_filtered_read_ends_with_a_structured_retention_gap() -> TestResult<()> {
    use plasmite::api::{Feed, Read, Since};
    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    let client = server.client()?;
    let name = PoolRef::name("gaps");
    client.create_pool(&name, PoolOptions::new(32768))?;
    let pool = client.open_pool(&name, false)?;
    let value = json!({"padding": "x".repeat(1024)});
    for _ in 0..24 {
        pool.feed(&value, Feed::new())?;
    }
    let oldest = pool.info()?.bounds.oldest_seq.expect("retained history");
    assert!(oldest > 1);
    let mut reader = pool.fetch(Read::since(Since::Seq(1)).tags(["no match"]))?;
    let error = reader
        .next_message()
        .expect_err("filter cannot conceal loss");
    assert_eq!(error.kind(), ErrorKind::RetentionGap);
    assert_eq!(error.missing(), Some(1));
    assert_eq!(error.next_seq(), Some(oldest));
    let repeated = reader
        .next_message()
        .expect_err("the failure remains visible");
    assert_eq!(repeated.kind(), ErrorKind::RetentionGap);
    assert_eq!(repeated.missing(), Some(1));
    assert_eq!(repeated.next_seq(), Some(oldest));
    Ok(())
}

#[test]
fn versioned_pool_routes_name_required_upgrade() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::try_start(temp.path())?;
    for path in [
        "/v0/pools",
        "/v0/pools/events/append",
        "/v0/ui/pools/stream",
        "/v2/pools",
        "/v2/pools/events/follow",
    ] {
        let url = format!("{}{path}", server.local_url);
        let Err(ureq::Error::Status(426, response)) = ureq::get(&url).call() else {
            panic!("expected upgrade error for {path}");
        };
        assert_eq!(response.header("plasmite-version"), Some("2"));
        let value: Value = response.into_json()?;
        assert_eq!(value["error"]["kind"], "Usage");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("HTTP API v2")
        );
    }
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn v2_cancels_a_blocked_https_reader() -> TestResult<()> {
    let temp = tempfile::tempdir()?;
    let server = TestServer::start_with_read_limits(
        temp.path(),
        "https",
        &[
            ("PLASMITE_TEST_READ_TIMEOUT_MS", "5000"),
            ("PLASMITE_TEST_LIVE_READ_LIMIT", "1"),
        ],
    );
    let client = server.client()?;
    let name = PoolRef::name("quiet");
    let pool = client.create_pool(&name, PoolOptions::new(65536))?;
    for _ in 0..2 {
        let cancel = Arc::new(AtomicBool::new(false));
        let options = ReadOptions::new().cancel(Arc::clone(&cancel));
        let (done, completed) = mpsc::channel();
        let mut reader = pool.follow(options)?;
        std::thread::spawn(move || {
            let _ = done.send(reader.next_message().map(|record| record.is_none()));
        });
        assert!(matches!(
            completed.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        cancel.store(true, Ordering::Release);
        assert!(completed.recv_timeout(Duration::from_secs(2))??);
        // The next iteration uses the same server slot.
        sleep(Duration::from_millis(120));
    }
    Ok(())
}
