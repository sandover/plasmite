use plasmite::api::{ErrorKind, Feed, FeedInput, Pool, PoolOptions, Read, Since};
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
    assert_eq!(blocks["format"], "plasmite-text-1");
    assert!(std::str::from_utf8(&file).is_ok());
    assert!(file.iter().all(|&byte| byte >= 32 || byte == b'\n'));
    let oldest = writer.bounds().unwrap().oldest_seq.unwrap();
    assert!(oldest > 1);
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
    assert_eq!(
        writer.feed(&json!({"n":181}), Feed::default()).unwrap().seq,
        181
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
