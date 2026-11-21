//! Matched complete Rust feed/fetch jobs using the existing ring and two payload codecs.
use std::hint::black_box;
use std::time::Instant;

use plasmite::api::{Feed, Pool, PoolOptions, Read};
use serde_json::{Value, json};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let lane = args[1].as_str();
    let text = match args[2].as_str() {
        "lite3" => false,
        "text" => true,
        _ => panic!("codec must be lite3 or text"),
    };
    let (count, data) = match lane {
        "publish" => (
            25_000,
            json!({"kind":"heartbeat","source":"sensor","value":21}),
        ),
        "telemetry" => (
            12_000,
            json!({"kind":"telemetry","value":21,"readings":(0..16).map(|i| json!({"sensor":i,"value":21.5})).collect::<Vec<_>>()}),
        ),
        "replay" | "selected" | "forward" => {
            (4_000, json!({"value":21,"text":"x".repeat(16 * 1024)}))
        }
        _ => panic!("unknown workload"),
    };
    run(lane, text, count, &data);
}

fn run(lane: &str, text: bool, count: u64, data: &Value) {
    let dir = tempfile::tempdir().unwrap();
    let size = 4 * 1024 * 1024 + (data.to_string().len() as u64 + 4096) * count;
    let options = || {
        let options = PoolOptions::new(size);
        if text {
            options.with_text_payloads()
        } else {
            options
        }
    };
    let mut pool = Pool::create(dir.path().join("source.plasmite"), options()).unwrap();
    let feed = Feed::default();
    if matches!(lane, "replay" | "selected" | "forward") {
        for _ in 0..count {
            pool.feed(data, feed.clone()).unwrap();
        }
    }
    let mut destination = (lane == "forward")
        .then(|| Pool::create(dir.path().join("destination.plasmite"), options()).unwrap());
    let start = Instant::now();
    if lane == "publish" {
        for seq in 1..=count {
            assert_eq!(black_box(pool.feed(data, feed.clone()).unwrap()).seq, seq);
        }
    } else if lane == "telemetry" {
        for seq in 1..=count {
            assert_eq!(pool.feed(data, feed.clone()).unwrap().seq, seq);
            let message = pool
                .fetch(Read::last(1))
                .unwrap()
                .next_message()
                .unwrap()
                .unwrap();
            assert_eq!(message.seq, seq);
            assert_eq!(black_box(message.data().unwrap()), data);
        }
    } else {
        let mut reader = pool.fetch(Read::default()).unwrap();
        for seq in 1..=count {
            let message = reader.next_message().unwrap().unwrap();
            assert_eq!(message.seq, seq);
            match lane {
                "replay" => assert_eq!(black_box(message.data().unwrap()), data),
                "selected" => assert_eq!(
                    black_box(message.field("value").unwrap().unwrap().integer()),
                    Some(21)
                ),
                "forward" => assert_eq!(
                    destination
                        .as_mut()
                        .unwrap()
                        .feed(&message, feed.clone())
                        .unwrap()
                        .seq,
                    seq
                ),
                _ => unreachable!(),
            }
        }
        assert!(reader.next_message().unwrap().is_none());
    }
    let seconds = start.elapsed().as_secs_f64();
    if let Some(destination) = destination {
        let last = destination
            .fetch(Read::last(1))
            .unwrap()
            .next_message()
            .unwrap()
            .unwrap();
        assert_eq!(last.data().unwrap(), data);
    }
    println!(
        "{}",
        json!({"lane":lane,"codec":if text {"text"} else {"lite3"},"count":count,"seconds":seconds,"messages_per_second": count as f64/seconds})
    );
}
