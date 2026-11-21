use plasmite::api::{Feed, Pool, PoolOptions, Read, Since};
use serde_json::json;

#[test]
fn text_payloads_survive_reopen_and_forward_through_the_shared_message_api() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("text.plasmite");
    let mut pool = Pool::create(&path, PoolOptions::new(1 << 20).with_text_payloads()).unwrap();
    let data = json!({"sensor":"kitchen","text":"雪","n":i64::MAX});
    let feed = Feed::default().tags(["handoff"]);
    let published = pool.feed(&data, feed.clone()).unwrap();
    assert_eq!(published.seq, 1);
    drop(pool);

    let file = std::fs::read(&path).unwrap();
    assert!(
        file.windows(b"\"sensor\":\"kitchen\"".len())
            .any(|part| part == b"\"sensor\":\"kitchen\"")
    );
    let mut reopened = Pool::open(&path).unwrap();
    let mut reader = reopened.fetch(Read::since(Since::Seq(1))).unwrap();
    let fetched = reader.next_message().unwrap().unwrap();
    assert_eq!(fetched.data().unwrap(), &data);
    assert_eq!(fetched.tags().unwrap(), ["handoff"]);
    assert_eq!(fetched.time, published.time);
    assert!(reader.next_message().unwrap().is_none());
    drop(reader);

    let mut original = Pool::create(
        directory.path().join("binary.plasmite"),
        PoolOptions::new(1 << 20),
    )
    .unwrap();
    let first = original.feed(&fetched, Feed::default()).unwrap();
    let second = reopened.feed(&first, Feed::default()).unwrap();
    assert_eq!(second.seq, 2);
    assert_eq!(second.data().unwrap(), &data);
    assert_eq!(second.tags().unwrap(), ["handoff"]);

    let same_codec = reopened.feed(&fetched, Feed::default()).unwrap();
    assert_eq!(same_codec.seq, 3);
    assert_eq!(same_codec.data().unwrap(), &data);
    assert_eq!(same_codec.tags().unwrap(), ["handoff"]);
    let rejected = reopened.feed(&same_codec, Feed::default().tags(["other"]));
    assert_eq!(
        rejected.unwrap_err().kind(),
        plasmite::api::ErrorKind::Usage
    );
    assert_eq!(reopened.bounds().unwrap().newest_seq, Some(3));
}

#[test]
fn json_range_matches_the_one_message_formatter_after_wrap() {
    use plasmite::api::ReadStatus;
    use plasmite::api::internal::LocalPoolTransport;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("events.plasmite");
    let options = PoolOptions::new(16 * 1024)
        .with_index_capacity(0)
        .with_text_payloads();
    let mut writer = Pool::create(&path, options).unwrap();
    for seq in 1..=70 {
        let tag = if seq % 2 == 0 { "keep" } else { "skip" };
        let data = json!({"text":"雪".repeat(240),"n":i64::MAX,"seq":seq,"zero":-0.0});
        writer.feed(&data, Feed::default().tags([tag])).unwrap();
    }
    assert!(writer.bounds().unwrap().oldest_seq.unwrap() > 1);
    let options = Read::default().tags(["keep"]);
    let mut old = writer.fetch_lite3(options.clone()).unwrap();
    let mut batch = writer.fetch_lite3(options).unwrap();
    let mut expected = Vec::new();
    loop {
        match old.poll_json(Duration::ZERO).unwrap() {
            ReadStatus::Message(mut row) => {
                row.push(b'\n');
                expected.extend_from_slice(&row);
            }
            ReadStatus::Complete => break,
            _ => panic!("finite reader must finish"),
        }
    }
    let mut actual = Vec::new();
    loop {
        match batch
            .poll_json_batch(Duration::ZERO, 4, 4096, false)
            .unwrap()
        {
            ReadStatus::Message(rows) => {
                for mut row in rows {
                    row.push(b'\n');
                    actual.extend_from_slice(&row);
                }
            }
            ReadStatus::Complete => break,
            _ => panic!("finite reader must finish"),
        }
    }
    assert!(!expected.is_empty());
    assert_eq!(actual, expected);

    let cli = std::process::Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .args(["--format", "json", "fetch"])
        .arg(path)
        .args(["--tag", "keep"])
        .output()
        .unwrap();
    assert!(cli.status.success(), "{:?}", cli.stderr);
    let canonical_cli = expected
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .flat_map(|line| {
            let value: serde_json::Value = serde_json::from_slice(line).unwrap();
            let mut row = serde_json::to_vec(&value).unwrap();
            row.push(b'\n');
            row
        })
        .collect::<Vec<_>>();
    assert_eq!(cli.stdout, canonical_cli);
}

#[test]
fn json_range_delivers_valid_prefix_then_reports_corruption() {
    use plasmite::api::internal::LocalPoolTransport;
    use plasmite::api::{ErrorKind, ReadStatus};
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("events.plasmite");
    let mut pool = Pool::create(&path, PoolOptions::new(1 << 20).with_text_payloads()).unwrap();
    pool.feed(&json!({"value":1}), Feed::default().tags(["keep"]))
        .unwrap();
    pool.feed(&json!({"value":2}), Feed::default().tags(["skip"]))
        .unwrap();
    drop(pool);

    let mut bytes = std::fs::read(&path).unwrap();
    let needle = b"\"value\":2";
    let at = bytes
        .windows(needle.len())
        .position(|span| span == needle)
        .unwrap();
    bytes[at + needle.len() - 1] = b']';
    std::fs::write(&path, bytes).unwrap();
    let pool = Pool::open(&path).unwrap();
    let mut reader = pool.fetch_lite3(Read::default().tags(["keep"])).unwrap();
    let result = reader
        .poll_json_batch(Duration::ZERO, 32, 1024 * 1024, false)
        .unwrap();
    assert!(matches!(result, ReadStatus::Message(rows) if rows.len() == 1));
    let result = reader.poll_json_batch(Duration::ZERO, 32, 1024 * 1024, false);
    assert!(matches!(result, Err(error) if error.kind() == ErrorKind::Corrupt));
}

#[test]
fn json_follow_finishes_lookback_and_continues_on_the_same_reader() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("events.plasmite");
    for text in [false, true] {
        let path = path.with_extension(if text { "text" } else { "binary" });
        let mut options = PoolOptions::new(1 << 20);
        if text {
            options = options.with_text_payloads();
        }
        let mut writer = Pool::create(&path, options).unwrap();
        for seq in 1..=40 {
            writer.feed(&json!({"id":seq}), Feed::default()).unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_plasmite"))
            .args(["--format", "json", "follow"])
            .arg(&path)
            .args(["--last", "40"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let (send, receive) = mpsc::channel();
        let drain = std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let get = || {
            receive
                .recv_timeout(Duration::from_secs(5))
                .ok()
                .and_then(Result::ok)
        };
        let checked = (|| {
            for seq in 1..=41 {
                if seq == 41 {
                    writer.feed(&json!({"id":seq}), Feed::default()).ok()?;
                }
                let message: serde_json::Value = serde_json::from_str(&get()?).ok()?;
                if message["seq"] != seq || message["data"]["id"] != seq {
                    return None;
                }
            }
            Some(())
        })();
        let _ = child.kill();
        let _ = child.wait();
        drop(receive);
        drain.join().unwrap();
        assert_eq!(checked, Some(()));
    }
}
