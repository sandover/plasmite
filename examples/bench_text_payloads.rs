//! Matched complete Rust feed/fetch jobs using the existing ring and two payload codecs.
use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use plasmite::api::internal::LocalPoolTransport;
use plasmite::api::{Feed, Pool, PoolOptions, Read, ReadStatus};
use serde_json::{Value, json};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let lane = args[1].as_str();
    let text = match args[2].as_str() {
        "lite3" => false,
        "text" => true,
        _ => panic!("codec must be lite3 or text"),
    };
    if let Some(readers) = lane.strip_prefix("live-") {
        return live(lane, text, readers.parse().unwrap());
    }
    if lane == "create-pool" || lane == "seed-json" {
        let mut options = PoolOptions::new(96 * 1024 * 1024);
        if text {
            options = options.with_text_payloads();
        }
        let mut pool = Pool::create(&args[3], options).unwrap();
        if lane == "create-pool" {
            return;
        }
        let data = json!({"value":21,"text":"x".repeat(16 * 1024)});
        for seq in 1..=4000 {
            assert_eq!(pool.feed(&data, Feed::default()).unwrap().seq, seq);
        }
        return;
    }
    let (count, data) = match lane {
        "publish" => (
            25_000,
            json!({"kind":"heartbeat","source":"sensor","value":21}),
        ),
        "telemetry" => (
            12_000,
            json!({"kind":"telemetry","value":21,"readings":(0..16).map(|i| json!({"sensor":i,"value":21.5})).collect::<Vec<_>>()}),
        ),
        "replay" | "selected" | "forward" | "json-one" | "json-batch" => {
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
    if matches!(
        lane,
        "replay" | "selected" | "forward" | "json-one" | "json-batch"
    ) {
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
    } else if matches!(lane, "json-one" | "json-batch") {
        let mut reader = pool.fetch_lite3(Read::default()).unwrap();
        let mut returned = 0;
        let mut digest = 0;
        loop {
            let rows = if lane == "json-batch" {
                reader
                    .poll_json_batch(Duration::ZERO, 32, 1024 * 1024, false)
                    .unwrap()
            } else {
                match reader.poll_json(Duration::ZERO).unwrap() {
                    ReadStatus::Message(line) => ReadStatus::Message(vec![line]),
                    ReadStatus::Complete => ReadStatus::Complete,
                    _ => panic!("finite replay must finish"),
                }
            };
            match rows {
                ReadStatus::Message(rows) => {
                    for line in rows {
                        returned += 1;
                        digest += line.len();
                        black_box(line);
                    }
                }
                ReadStatus::Complete => break,
                _ => panic!("finite replay must finish"),
            }
        }
        assert_eq!(returned, count);
        assert!(digest > data.to_string().len() * count as usize);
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

fn live(lane: &str, text: bool, readers: usize) {
    assert!(matches!(readers, 1 | 4));
    let count = 500;
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("live.plasmite");
    let mut options = PoolOptions::new(4 * 1024 * 1024);
    if text {
        options = options.with_text_payloads();
    }
    let mut writer = Pool::create(&path, options).unwrap();
    let ready = Arc::new(Barrier::new(readers + 1));
    let epoch = Instant::now();
    let payload = "x".repeat(1024);
    let mut longest = vec![0u64; count];
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..readers {
            let path = &path;
            let ready = &ready;
            let payload = &payload;
            handles.push(scope.spawn(move || {
                let pool = Pool::open(path).unwrap();
                let mut reader = pool.follow(Read::default()).unwrap();
                ready.wait();
                (1..=count)
                    .map(|seq| {
                        let message = reader.next_message().unwrap().unwrap();
                        let arrived = epoch.elapsed().as_nanos() as u64;
                        assert_eq!(message.seq, seq as u64);
                        let data = message.data().unwrap();
                        assert_eq!(data["payload"].as_str(), Some(payload.as_str()));
                        arrived - data["sent_ns"].as_u64().unwrap()
                    })
                    .collect::<Vec<_>>()
            }));
        }
        ready.wait();
        let start = Instant::now() + Duration::from_millis(50);
        let mut data = json!({"payload":payload,"sent_ns":0});
        for number in 0..count {
            let due = start + Duration::from_millis(number as u64 * 4);
            while let Some(remaining) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(remaining);
            }
            data["sent_ns"] = json!(epoch.elapsed().as_nanos() as u64);
            assert_eq!(
                writer.feed(&data, Feed::default()).unwrap().seq,
                number as u64 + 1
            );
        }
        for handle in handles {
            for (longest, latency) in longest.iter_mut().zip(handle.join().unwrap()) {
                *longest = (*longest).max(latency);
            }
        }
    });
    longest.sort_unstable();
    let p95 = longest[(95 * count).div_ceil(100) - 1] as f64 / 1e6;
    println!(
        "{}",
        json!({"lane":lane,"codec":if text {"text"} else {"lite3"},"count":count,"deliveries":count*readers,"p95_ms":p95})
    );
}
