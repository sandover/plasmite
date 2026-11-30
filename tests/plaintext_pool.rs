use plasmite::api::{Durability, ErrorKind, Feed, FeedInput, Pool, PoolOptions, Read, Since};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Output};

fn cli(path: &Path, command: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .args(command)
        .arg(path)
        .output()
        .unwrap()
}

fn guide(path: &Path) -> (Vec<u8>, Value) {
    let file = std::fs::read(path).unwrap();
    let newline = file.iter().position(|&byte| byte == b'\n').unwrap();
    let guide = serde_json::from_slice(&file[..newline]).unwrap();
    (file, guide)
}

fn offset(guide: &Value, field: &str) -> usize {
    guide[field].as_str().unwrap().parse().unwrap()
}

#[test]
fn follow_lookback_wrap_and_forward_share_the_same_sequence_contract() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("weather.plasmite");
    assert!(
        cli(&source, &["pool", "create", "--size", "32K"])
            .status
            .success()
    );
    let mut writer = Pool::open(&source).unwrap();
    for number in 1..=180 {
        let data = json!({"n": number, "exact": i64::MAX, "temp_c": -0.0, "station": "雪".repeat(number % 219)});
        assert_eq!(
            writer
                .feed(&data, Feed::default().tags(["weather"]))
                .unwrap()
                .seq,
            number as u64
        );
    }
    let (file, blocks) = guide(&source);
    assert_eq!(blocks["format"], "plasmite-text-2");
    assert!(std::str::from_utf8(&file).is_ok());
    assert!(file.iter().all(|&byte| byte >= 32 || byte == b'\n'));
    let oldest = writer.bounds().unwrap().oldest_seq.unwrap();
    assert!(oldest > 1);
    let fetched = cli(&source, &["--format", "json", "fetch"]);
    assert!(fetched.status.success());
    let disk_lines: std::collections::HashSet<_> =
        std::str::from_utf8(&file).unwrap().lines().collect();
    let fetched = std::str::from_utf8(&fetched.stdout).unwrap();
    assert_eq!(fetched.lines().count() as u64, 181 - oldest);
    assert!(fetched.lines().all(|line| disk_lines.contains(line)));

    let mut reader = writer.fetch(Read::since(Since::Seq(oldest + 3))).unwrap();
    for seq in oldest + 3..=180 {
        let message = reader.next_message().unwrap().unwrap();
        assert_eq!(message.seq, seq);
        assert_eq!(message.data().unwrap()["exact"], i64::MAX);
        assert!(
            message.data().unwrap()["temp_c"]
                .as_f64()
                .unwrap()
                .is_sign_negative()
        );
    }
    assert!(reader.next_message().unwrap().is_none());

    let listener = Pool::open(&source).unwrap();
    let mut live = listener.follow(Read::default()).unwrap();
    let reading = plasmite::api::Message::from_typed_json(
        &json!({"station":"roof","attachment":"AP8="}),
        vec!["weather".to_owned()],
        None,
        [("/data/attachment".to_owned(), "bytes/base64".to_owned())].into(),
    )
    .unwrap();
    let sent = writer.feed(&reading, Feed::default()).unwrap();
    let message = live.next_message().unwrap().unwrap();
    assert_eq!(message.seq, 181);
    assert_eq!(message.time, sent.time);

    let destination = temporary.path().join("forwarded.plasmite");
    let mut destination = Pool::create(&destination, PoolOptions::new(32768)).unwrap();
    let copy = destination.feed(&message, Feed::default()).unwrap();
    assert_eq!(copy.seq, 1);
    assert_eq!(copy.data().unwrap(), message.data().unwrap());
    assert_eq!(copy.tags().unwrap(), ["weather"]);
    let exported = copy.to_json().unwrap();
    let decoded: Value = serde_json::from_slice(&exported).unwrap();
    assert_eq!(&decoded["data"], copy.data().unwrap());
    assert_eq!(decoded["meta"]["types"]["/data/attachment"], "bytes/base64");
    assert_eq!(exported, destination.get(copy.seq).unwrap().payload);
    let attachment = copy.field("attachment").unwrap().unwrap();
    assert!(attachment.text().is_none());
    assert_eq!(attachment.span(), Some([0, 255].as_slice()));
}

#[test]
fn a_lost_publication_record_cannot_roll_back_sequence_identity() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("events.plasmite");
    let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
    for number in 1..=180 {
        writer
            .feed(&json!({"x": "q".repeat(172), "n": number}), Feed::default())
            .unwrap();
    }
    let (mut file, guide) = guide(&path);
    let start = offset(&guide, "control_at");
    let width = offset(&guide, "control_bytes");
    let first: Value = serde_json::from_slice(&file[start..start + width]).unwrap();
    let second: Value = serde_json::from_slice(&file[start + width..start + 2 * width]).unwrap();
    let slot = usize::from(offset(&first, "generation") < offset(&second, "generation"));
    file[start + slot * width] = b'X';
    let damaged = temporary.path().join("damaged.plasmite");
    std::fs::write(&damaged, &file).unwrap();
    assert!(matches!(Pool::open(&damaged), Err(err) if err.kind() == ErrorKind::Corrupt));
    assert!(
        !cli(&damaged, &["--format", "json", "fetch"])
            .status
            .success()
    );
    let denied = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .arg("feed")
        .arg(&damaged)
        .arg(r#"{"n":"must not reuse the newest sequence"}"#)
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert_eq!(std::fs::read(&damaged).unwrap(), file);

    let fresh = temporary.path().join("recovered.plasmite");
    let mut fresh_pool = Pool::create(&fresh, PoolOptions::new(32768)).unwrap();
    assert_ne!(self::guide(&fresh).1["pool_id"], guide["pool_id"]);
    assert_eq!(
        fresh_pool
            .feed(&json!({"n":1}), Feed::default())
            .unwrap()
            .seq,
        1
    );
}

#[test]
fn mixed_persisted_controls_and_records_cannot_return_unverified_data() {
    let temporary = tempfile::tempdir().unwrap();
    for durability in [Durability::Fast, Durability::Flush] {
        let case = temporary.path().join(format!("{durability:?}"));
        let path = case.join("intact.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        for seq in 1..=180 {
            pool.feed(&json!({"n": seq}), Feed::default()).unwrap();
        }
        let before_bounds = pool.bounds().unwrap();
        let (before, guide) = guide(&path);
        let control = offset(&guide, "control_at");
        let end_controls = control + 2 * offset(&guide, "control_bytes");
        let receipt = pool
            .feed(
                &json!({"n": 181, "text": "q".repeat(14_000)}),
                Feed::default().durability(durability),
            )
            .unwrap();
        assert_eq!(receipt.seq, 181);
        assert!(pool.bounds().unwrap().oldest_seq > before_bounds.oldest_seq);
        drop(pool);
        let after = std::fs::read(&path).unwrap();

        for (name, controls, frames) in [
            ("controls-first", &after, &before),
            ("frames-first", &before, &after),
        ] {
            let mut mixed = frames.clone();
            mixed[control..end_controls].copy_from_slice(&controls[control..end_controls]);
            let sample = case.join(format!("{name}.plasmite"));
            std::fs::write(&sample, mixed).unwrap();
            let read = (|| {
                let pool = plasmite::Pool::open(sample.as_path())?;
                let mut reader = pool.fetch()?;
                while let Some(message) =
                    reader.recv_timeout(std::time::Duration::from_millis(50))?
                {
                    assert!(message.seq() <= 180, "{durability:?} {name}");
                    assert_eq!(
                        message.data::<Value>().unwrap(),
                        json!({"n": message.seq()})
                    );
                }
                Ok::<_, plasmite::api::Error>(())
            })();
            assert_eq!(
                read.expect_err(&format!("{durability:?} {name} returned without an error"))
                    .kind(),
                ErrorKind::Corrupt,
                "{durability:?} {name}"
            );
        }
    }
}

#[test]
fn invalid_large_input_cannot_evict_retained_plaintext_records() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("events.plasmite");
    let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
    for number in 1..=180 {
        writer.feed(&json!({"n":number}), Feed::default()).unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let invalid = format!(r#"{{"large":"{}","broken":]}}"#, "x".repeat(10_000));
    let error = writer
        .feed(FeedInput::Json(invalid.as_bytes()), Feed::default())
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Usage);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let oldest = writer.bounds().unwrap().oldest_seq.unwrap();
    assert!(oldest > 1);
    drop(writer);
    let writer = plasmite::Pool::options().open(path.as_path()).unwrap();
    let text = "x".repeat(10_000);
    let overflow = format!(r#"{{"text":"{text}","late":9223372036854775808}}"#);
    assert_eq!(
        writer.feed_json(overflow.as_bytes()).unwrap_err().kind(),
        ErrorKind::Usage
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    #[derive(serde::Serialize)]
    struct NativeInput<'a> {
        text: &'a str,
        late: f64,
    }
    let rejected = NativeInput {
        text: &text,
        late: f64::INFINITY,
    };
    assert_eq!(writer.feed(&rejected).unwrap_err().kind(), ErrorKind::Usage);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // The same input size with a valid last field retires old messages.
    let valid = NativeInput {
        text: &text,
        late: 1.0,
    };
    assert_eq!(writer.feed(&valid).unwrap().unwrap().seq(), 181);
    assert!(
        Pool::open(path)
            .unwrap()
            .bounds()
            .unwrap()
            .oldest_seq
            .unwrap()
            > oldest
    );
}

#[test]
fn older_readers_ignore_advice_and_refuse_unknown_required_rules() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("events.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32768)).unwrap());
    let (mut file, mut guide) = guide(&path);
    let width = offset(&guide, "description_at");
    let write = |file: &mut [u8], guide: &mut Value| {
        guide["crc32c"] = json!("00000000");
        let rendered = serde_json::to_vec(guide).unwrap();
        assert!(rendered.len() < width);
        file[..width - 1].fill(b' ');
        file[..rendered.len()].copy_from_slice(&rendered);
        let crc = file[..width].iter().fold(!0u32, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0x82f6_3b78 & (0u32.wrapping_sub(crc & 1)))
            })
        });
        guide["crc32c"] = json!(format!("{:08x}", !crc));
        let rendered = serde_json::to_vec(guide).unwrap();
        file[..rendered.len()].copy_from_slice(&rendered);
        std::fs::write(&path, file).unwrap();
    };
    guide["advice"] = json!({"source": "roof weather station"});
    write(&mut file, &mut guide);
    assert!(Pool::open(&path).is_ok());
    guide["requires"] = json!(["new-record-meaning"]);
    write(&mut file, &mut guide);
    assert!(matches!(Pool::open(&path), Err(err) if err.kind() == ErrorKind::Usage));
}

#[test]
fn plaintext_source_survives_json_feed_and_forwarding() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32768)).unwrap());
    let writer = plasmite::Pool::options()
        .source("camera-west")
        .open(path)
        .unwrap();
    let first = writer
        .feed_json(br#"{"image":"preview"}"#)
        .unwrap()
        .unwrap();
    let first = writer
        .reader()
        .since(first.seq())
        .fetch()
        .unwrap()
        .recv()
        .unwrap();
    let second = writer.forward(&first).unwrap().unwrap();
    let second = writer
        .reader()
        .since(second.seq())
        .fetch()
        .unwrap()
        .recv()
        .unwrap();
    assert_eq!(first.source(), Some("camera-west"));
    assert_eq!(second.source(), first.source());
    assert_ne!(first.seq(), second.seq());
    let restored: serde_json::Value = serde_json::from_slice(&second.json().unwrap()).unwrap();
    assert_eq!(restored["meta"]["source"], "camera-west");
}

#[test]
fn public_plaintext_reads_preserve_typed_data_and_reject_damaged_records() {
    use serde::{Deserialize, Serialize, Serializer};
    use std::io::{Seek, SeekFrom, Write};
    use std::time::Duration;

    #[derive(Serialize)]
    struct Sample<'a> {
        exact: i64,
        text: &'a str,
        zero: f64,
        #[serde(serialize_with = "serialize_bytes")]
        bytes: &'a [u8],
    }

    fn serialize_bytes<S: Serializer>(value: &&[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(value)
    }

    #[derive(Deserialize)]
    struct Reading<'a> {
        exact: i64,
        text: &'a str,
        zero: f64,
        bytes: &'a [u8],
    }

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("reading.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32 * 1024)).unwrap());
    let pool = plasmite::Pool::open(path.as_path()).unwrap();
    let mut follow = pool.follow().unwrap();
    let receipt = pool
        .writer()
        .tags(["fixture"])
        .feed(&Sample {
            exact: i64::MAX,
            text: "line one\nline two 雪",
            zero: -0.0,
            bytes: &[0, 1, 128, 255],
        })
        .unwrap()
        .unwrap();
    let live = follow
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    let mut fetch = pool.reader().since(receipt.seq()).fetch().unwrap();
    let retained = fetch.recv().unwrap();

    assert_eq!(live.json().unwrap(), retained.json().unwrap());
    for message in [live, retained] {
        assert_eq!(message.seq(), receipt.seq());
        assert_eq!(message.time(), receipt.time());
        assert_eq!(message.tags(), ["fixture"]);
        let reading: Reading = message.data().unwrap();
        assert_eq!(reading.exact, i64::MAX);
        assert_eq!(reading.text, "line one\nline two 雪");
        assert!(reading.zero.is_sign_negative());
        assert_eq!(reading.bytes, [0, 1, 128, 255]);
    }
    assert!(fetch.next().is_none());

    pool.feed(&json!({"fault": "unique corruption"})).unwrap();
    let file = std::fs::read(&path).unwrap();
    let marker = b"unique corruption";
    let at = file
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap();
    let mut damaged = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    damaged.seek(SeekFrom::Start(at as u64)).unwrap();
    damaged.write_all(b"X").unwrap();
    assert_eq!(
        follow
            .recv_timeout(Duration::from_secs(2))
            .unwrap_err()
            .kind(),
        ErrorKind::Corrupt
    );
}

#[test]
fn batches_reject_invalid_values_and_read_retained_sequences_after_wrap() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("batches.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32768)).unwrap());
    let pool = plasmite::Pool::open(path.as_path()).unwrap();
    let writer = pool.writer().tags(["batch"]);
    for first in (1..=201).step_by(10) {
        let values = (first..first + 10)
            .map(|n| json!({"n": n}))
            .collect::<Vec<_>>();
        let receipts = writer.feed_many(&values).unwrap();
        assert_eq!(
            receipts
                .iter()
                .map(|receipt| receipt.seq())
                .collect::<Vec<_>>(),
            (first..first + 10).collect::<Vec<_>>()
        );
    }
    let before = std::fs::read(&path).unwrap();
    let invalid = [json!({"n":211}), json!(212), json!({"n":213})];
    assert_eq!(
        writer.feed_many(&invalid).unwrap_err().kind(),
        ErrorKind::Usage
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let oldest = pool.info().unwrap().bounds.oldest_seq.unwrap();
    assert!(oldest > 1);
    let mut reader = pool.reader().tags(["batch"]).fetch().unwrap();
    let mut messages = Vec::new();
    while reader.recv_many(&mut messages, 7).unwrap() > 0 {}
    assert_eq!(
        messages
            .iter()
            .map(|message| message.seq())
            .collect::<Vec<_>>(),
        (oldest..=210).collect::<Vec<_>>()
    );
    for message in messages {
        assert_eq!(
            message.data::<Value>().unwrap(),
            json!({"n": message.seq()})
        );
    }
    assert_eq!(writer.feed_many(&[json!({"n":211})]).unwrap()[0].seq(), 211);
}

#[test]
fn follow_pipe_preserves_typed_bytes() {
    use std::io::Write;
    use std::process::Stdio;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.plasmite");
    let destination = temp.path().join("destination.plasmite");
    for path in [&source, &destination] {
        assert!(cli(path, &["pool", "create"]).status.success());
    }

    let mut feed = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .arg("feed")
        .arg(&source)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    feed.stdin.take().unwrap().write_all(
        br#"{"seq":1,"time":"2026-11-30T18:00:00Z","meta":{"tags":["imu"],"types":{"/data/samples/0":"bytes/base64"}},"data":{"samples":["AID/"]}}"#,
    ).unwrap();
    assert!(feed.wait().unwrap().success());

    let output = cli(&source, &["--format", "json", "fetch"]);
    assert!(output.status.success());
    assert!(output.stdout.starts_with(b"{\"seq\":1,\"time\":"));
    let file = std::fs::read(&source).unwrap();
    assert!(
        file.split_inclusive(|&byte| byte == b'\n')
            .any(|line| line == output.stdout)
    );
    let mut follow = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .args(["--format", "json", "follow", "--since", "oldest", "--one"])
        .arg(&source)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let copied = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .arg("feed")
        .arg(&destination)
        .stdin(follow.stdout.take().unwrap())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(follow.wait().unwrap().success());
    assert!(copied.success());

    let pool = Pool::open(&destination).unwrap();
    let message = pool
        .fetch(Read::last(1))
        .unwrap()
        .next_message()
        .unwrap()
        .unwrap();
    let samples = message.field("samples").unwrap().unwrap();
    let (_, first) = samples.iter().unwrap().next().unwrap().unwrap();
    assert_eq!(first.span(), Some(&[0, 128, 255][..]));
    assert_eq!(message.tags().unwrap(), ["imu"]);
}

#[test]
fn piped_feed_releases_a_receipt_while_the_producer_keeps_stdin_open() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("piped.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32768)).unwrap());
    let mut feed = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .arg("feed")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (send, receive) = mpsc::channel();
    let output = feed.stdout.take().unwrap();
    let thread = std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut stdin = feed.stdin.take().unwrap();
    stdin.write_all(b"{\"id\":1}\n").unwrap();
    let first = match receive.recv_timeout(Duration::from_secs(3)) {
        Ok(line) => line,
        Err(error) => {
            let _ = feed.kill();
            let _ = feed.wait();
            panic!("receipt never arrived with stdin open: {error}");
        }
    };
    assert_eq!(serde_json::from_str::<Value>(&first).unwrap()["seq"], 1);
    stdin.write_all(b"[]\n{\"id\":2}\n").unwrap();
    let result = feed.wait_with_output().unwrap();
    drop(stdin);
    assert_eq!(result.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("JSON input requires message objects")
    );
    assert!(receive.try_recv().is_err());
    assert_eq!(
        Pool::open(&path).unwrap().bounds().unwrap().newest_seq,
        Some(1)
    );
    thread.join().unwrap();
}
