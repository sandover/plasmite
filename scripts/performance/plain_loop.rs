// Compare the public Rust loops in 1.3 and 2.0 with identical JSON fixtures.
use serde_json::Value;
use std::path::Path;
use std::time::Instant;

fn verify(seq: u64, data: Value, tags: &[&str], expected: &Value, expected_tags: &[&str]) {
    assert_eq!(Some(seq), expected["id"].as_u64());
    assert_eq!(&data, expected);
    assert_eq!(tags, expected_tags);
}

#[cfg(not(plain_legacy))]
fn run(path: &Path, items: &[Value], handoff: bool, tags: &[&str]) -> u128 {
    let pool = plasmite::Pool::open(path).unwrap();
    let mut reader = if handoff { pool.follow() } else { pool.fetch() }.unwrap();
    let writer = pool.writer().tags(tags.iter().copied());
    let started = Instant::now();
    if handoff {
        for expected in items {
            let receipt = writer.feed(expected).unwrap().unwrap();
            let message = reader.recv().unwrap();
            assert_eq!(receipt.seq, message.seq());
            verify(
                message.seq(),
                message.data().unwrap(),
                &message.tags(),
                expected,
                tags,
            );
        }
    } else {
        let mut count = 0;
        for message in reader {
            let message = message.unwrap();
            verify(
                message.seq(),
                message.data().unwrap(),
                &message.tags(),
                &items[count],
                tags,
            );
            count += 1;
        }
        assert_eq!(count, items.len());
    }
    started.elapsed().as_nanos()
}

#[cfg(plain_legacy)]
fn run(path: &Path, items: &[Value], handoff: bool, tags: &[&str]) -> u128 {
    use plasmite::api::{Durability, GapPolicy, Pool, PoolApiExt, TailOptions};
    use std::time::Duration;

    let mut writer = Pool::open(path).unwrap();
    let feed_tags: Vec<_> = tags.iter().map(|tag| (*tag).to_owned()).collect();
    let pool = Pool::open(path).unwrap();
    let mut reader = pool.tail(TailOptions {
        since_seq: Some(1),
        max_messages: Some(items.len()),
        timeout: Some(Duration::from_secs(3)),
        gap_policy: GapPolicy::Error,
        ..TailOptions::default()
    });
    let started = Instant::now();
    if handoff {
        for expected in items {
            let receipt = writer
                .append_json_now(expected, &feed_tags, Durability::Fast)
                .unwrap();
            let message = reader.next_message().unwrap().unwrap();
            assert_eq!(receipt.seq, message.seq);
            verify(
                message.seq,
                message.data,
                &message
                    .meta
                    .tags
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                expected,
                tags,
            );
        }
    } else {
        let mut count = 0;
        while let Some(message) = reader.next_message().unwrap() {
            verify(
                message.seq,
                message.data,
                &message
                    .meta
                    .tags
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                &items[count],
                tags,
            );
            count += 1;
        }
        assert_eq!(count, items.len());
    }
    started.elapsed().as_nanos()
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [operation, pool, fixture, tags @ ..] = args.as_slice() else {
        panic!("expected operation, pool file and fixture");
    };
    let fixture = std::fs::read_to_string(fixture).unwrap();
    let items: Vec<Value> = fixture
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let tags: Vec<_> = tags.iter().map(String::as_str).collect();
    let elapsed = run(Path::new(pool), &items, operation == "handoff", &tags);
    println!("{{\"verified\":{},\"elapsed_ns\":{elapsed}}}", items.len());
}
