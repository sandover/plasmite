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
        cli(&source, &["pool", "create", "--text", "--size", "32K"])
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
    let sent = writer
        .feed(
            &json!({"station":"roof"}),
            Feed::default().tags(["weather"]),
        )
        .unwrap();
    let message = live.next_message().unwrap().unwrap();
    assert_eq!(message.seq, 181);
    assert_eq!(message.time, sent.time);

    let binary = temporary.path().join("binary.plasmite");
    let mut binary = Pool::create(&binary, PoolOptions::new(32768)).unwrap();
    let copy = binary.feed(&message, Feed::default()).unwrap();
    assert_eq!(copy.seq, 1);
    assert_eq!(copy.data().unwrap(), message.data().unwrap());
    assert_eq!(copy.tags().unwrap(), ["weather"]);
    let exported = copy.to_lite3().unwrap();
    let decoded =
        plasmite::api::MessageEnvelope::from_lite3(copy.seq, copy.time, exported).unwrap();
    assert_eq!(&decoded.data, copy.data().unwrap());
}

#[test]
fn a_lost_publication_record_cannot_roll_back_sequence_identity() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("events.plasmite");
    let mut writer = Pool::create(&path, PoolOptions::new(32768).with_plaintext()).unwrap();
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
    let mut fresh_pool = Pool::create(&fresh, PoolOptions::new(32768).with_plaintext()).unwrap();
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
        let mut pool = Pool::create(&path, PoolOptions::new(32768).with_plaintext()).unwrap();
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
                let pool = plasmite::open_pool(sample.as_path())?;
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
    let mut writer = Pool::create(&path, PoolOptions::new(32768).with_plaintext()).unwrap();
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
    let writer = plasmite::OpenOptions::new().open(path.as_path()).unwrap();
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
    drop(Pool::create(&path, PoolOptions::new(32768).with_plaintext()).unwrap());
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
fn migration_preserves_wrapped_sequences_times_and_bytes() {
    use plasmite::api::PoolDescription;
    use plasmite::view::MessageView;
    use serde::ser::{Serialize, SerializeMap};

    struct Native;
    impl Serialize for Native {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            struct Bytes;
            impl Serialize for Bytes {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    serializer.serialize_bytes(&[0, 1, 128, 255])
                }
            }
            let mut map = serializer.serialize_map(Some(3))?;
            map.serialize_entry("bytes", &Bytes)?;
            map.serialize_entry("integer", &i64::MAX)?;
            map.serialize_entry("signed_zero", &-0.0_f64)?;
            map.end()
        }
    }

    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("legacy.plasmite");
    let converted = temporary.path().join("converted.plasmite");
    let description = PoolDescription {
        about: Some("roof readers".into()),
        example: Some(json!({"n":10})),
    };
    let mut old = Pool::create(
        &source,
        PoolOptions::new(32768).with_description(description.clone()),
    )
    .unwrap();
    let payload = MessageView::encode(&Native, &["camera", "roof"])
        .unwrap()
        .with_source("roof-camera")
        .unwrap();
    for seq in 1..=220 {
        // Alternate forward and backward clock steps within the retained range.
        let time = 1_000_000_000 + seq % 11;
        assert_eq!(
            old.append_with_timestamp(payload.to_lite3().unwrap(), time)
                .unwrap(),
            seq
        );
    }
    let range = old.bounds().unwrap();
    let first = range.oldest_seq.unwrap();
    assert!(first > 1);
    let last = range.newest_seq.unwrap();
    let bytes = std::fs::read(&source).unwrap();
    let run = |size: &str| {
        Command::new(env!("CARGO_BIN_EXE_plasmite"))
            .args(["pool", "migrate", "--size", size])
            .arg(&source)
            .arg(&converted)
            .output()
            .unwrap()
    };
    let insufficient = run("32K");
    assert!(!insufficient.status.success());
    assert!(String::from_utf8_lossy(&insufficient.stderr).contains("larger --size"));
    assert!(!converted.exists());
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    let copied = run("256K");
    assert!(copied.status.success(), "{copied:?}");
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    let mut new = Pool::open(&converted).unwrap();
    assert!(new.stores_plaintext());
    assert_eq!(new.info().unwrap().description, description);
    let read = || Read::since(Since::Seq(first + 1));
    {
        let mut before = old.fetch(read()).unwrap();
        let mut after = new.fetch(read()).unwrap();
        for seq in first + 1..=last {
            let original = before.next_message().unwrap().unwrap();
            let actual = after.next_message().unwrap().unwrap();
            assert_eq!(actual.seq, seq);
            assert_eq!(actual.time, original.time);
            assert_eq!(actual.tags().unwrap(), original.tags().unwrap());
            assert_eq!(actual.source(), Some("roof-camera"));
            let exported =
                MessageView::from_bytes(actual.to_lite3().unwrap(), seq, actual.time).unwrap();
            assert_eq!(exported.source(), Some("roof-camera"));
            assert_eq!(actual.data().unwrap(), original.data().unwrap());
            assert_eq!(
                actual.field("bytes").unwrap().unwrap().span(),
                Some(&[0, 1, 128, 255][..])
            );
            assert_eq!(
                actual.field("integer").unwrap().unwrap().integer(),
                Some(i64::MAX)
            );
            assert!(
                actual
                    .field("signed_zero")
                    .unwrap()
                    .unwrap()
                    .real()
                    .unwrap()
                    .is_sign_negative()
            );
        }
        assert!(after.next_message().unwrap().is_none());
    }
    assert_eq!(
        new.feed(&json!({"next":true}), Feed::default())
            .unwrap()
            .seq,
        last + 1
    );
    let already_copied = std::fs::read(&converted).unwrap();
    assert!(!run("256K").status.success());
    assert_eq!(std::fs::read(&converted).unwrap(), already_copied);
}

#[test]
fn migration_reads_a_wrapped_v1_3_0_pool_file() {
    // The v1.3.0 CLI and Python API (04db8c0) created an 8 KiB pool and
    // appended the same typed fixture sixty times. It retained records 55–60.
    const FIXTURE: &[u8] = include_bytes!("fixtures/wrapped-v1.3.0.plasmite");
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("legacy.plasmite");
    let destination = temporary.path().join("text.plasmite");
    std::fs::write(&source, FIXTURE).unwrap();
    let copied = Command::new(env!("CARGO_BIN_EXE_plasmite"))
        .args(["pool", "migrate"])
        .arg(&source)
        .arg(&destination)
        .output()
        .unwrap();
    assert!(copied.status.success(), "{copied:?}");
    assert_eq!(std::fs::read(&source).unwrap(), FIXTURE);
    let old = Pool::open(source).unwrap();
    let mut new = Pool::open(destination).unwrap();
    assert!(new.stores_plaintext());
    assert_eq!(new.bounds().unwrap().oldest_seq, Some(55));
    assert_eq!(new.bounds().unwrap().newest_seq, Some(60));

    {
        let read = || Read::since(Since::Seq(55));
        let mut before = old.fetch(read()).unwrap();
        let mut after = new.fetch(read()).unwrap();
        for seq in 55..=60 {
            let original = before.next_message().unwrap().unwrap();
            let actual = after.next_message().unwrap().unwrap();
            assert_eq!(actual.seq, seq);
            assert_eq!(actual.time, original.time);
            if seq == 55 {
                assert_eq!(actual.time, 1_795_465_260_451_979_000);
            }
            assert_eq!(actual.tags().unwrap(), ["roof", "sensor"]);
            assert_eq!(actual.data().unwrap(), original.data().unwrap());

            let exported = plasmite::view::MessageView::from_bytes(
                actual.to_lite3().unwrap(),
                actual.seq,
                actual.time,
            )
            .unwrap();
            assert_eq!(
                exported.data().get("bytes").unwrap().unwrap().span(),
                Some(&[0, 1, 128, 255][..])
            );
            assert_eq!(
                exported.data().get("integer").unwrap().unwrap().integer(),
                Some(i64::MAX)
            );
            assert!(
                exported
                    .data()
                    .get("signed_zero")
                    .unwrap()
                    .unwrap()
                    .real()
                    .unwrap()
                    .is_sign_negative()
            );
        }
        assert!(before.next_message().unwrap().is_none());
        assert!(after.next_message().unwrap().is_none());
    }
    assert_eq!(
        new.feed(&json!({"next": true}), Feed::default())
            .unwrap()
            .seq,
        61
    );
}

#[test]
fn plaintext_source_survives_json_feed_forward_and_lite3_export() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32768).with_plaintext()).unwrap());
    let writer = plasmite::OpenOptions::new()
        .source("camera-west")
        .open(path)
        .unwrap();
    let first = writer
        .feed_json(br#"{"image":"preview"}"#)
        .unwrap()
        .unwrap();
    let second = writer.forward(&first).unwrap().unwrap();
    assert_eq!(first.source(), Some("camera-west"));
    assert_eq!(second.source(), first.source());
    assert_ne!(first.seq(), second.seq());
    let restored =
        plasmite::view::MessageView::from_bytes(second.to_binary().unwrap(), second.seq(), 0)
            .unwrap();
    assert_eq!(restored.source(), first.source());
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
    }

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("reading.plasmite");
    drop(Pool::create(&path, PoolOptions::new(32 * 1024).with_plaintext()).unwrap());
    let pool = plasmite::open_pool(path.as_path()).unwrap();
    let mut follow = pool.follow().unwrap();
    let payload = plasmite::view::MessageView::encode(
        &Sample {
            exact: i64::MAX,
            text: "line one\nline two 雪",
            zero: -0.0,
            bytes: &[0, 1, 128, 255],
        },
        &["fixture"],
    )
    .unwrap();
    let receipt = pool
        .feed_binary(payload.to_lite3().unwrap())
        .unwrap()
        .unwrap();
    let live = follow
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    let mut fetch = pool.reader().since(receipt.seq()).fetch().unwrap();
    let retained = fetch.recv().unwrap();

    for message in [live, retained] {
        assert_eq!(message.seq(), receipt.seq());
        assert_eq!(message.time(), receipt.time());
        assert_eq!(message.tags(), ["fixture"]);
        assert_eq!(message.json().unwrap(), receipt.json().unwrap());
        let reading: Reading = message.data().unwrap();
        assert_eq!(reading.exact, i64::MAX);
        assert_eq!(reading.text, "line one\nline two 雪");
        assert!(reading.zero.is_sign_negative());
        let exported =
            plasmite::view::MessageView::from_bytes(message.to_binary().unwrap(), 1, 0).unwrap();
        assert_eq!(
            exported.data().get("bytes").unwrap().unwrap().span(),
            Some(&[0, 1, 128, 255][..])
        );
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
