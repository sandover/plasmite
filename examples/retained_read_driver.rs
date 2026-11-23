//! Check retained and live records through the public Rust API.
#[path = "retained_read_driver/current.rs"]
mod backend;

use serde_json::{Value, json};
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

fn verify(seq: u64, data: &Value, tags_empty: bool, expected: u64, text: &str) {
    assert_eq!(seq, expected);
    assert!(tags_empty);
    assert_eq!(data.as_object().unwrap().len(), 3);
    assert_eq!(data["id"].as_u64(), Some(expected));
    assert_eq!(data["log"].as_str(), Some(text));
    assert_eq!(data["status"].as_str(), Some("ok"));
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, lane, first, last, instant, fixture] = args.as_slice() else {
        panic!("expected pool, lane, first, last, instant, and fixture");
    };
    let first = first.parse().unwrap();
    let last = last.parse().unwrap();
    let instant = instant.parse().unwrap();
    let text = std::fs::read_to_string(fixture).unwrap();
    let following = lane == "follow-lookback";
    let began = Instant::now();
    let pool = backend::open(Path::new(path));
    let mut reader = backend::read(&pool, lane, first, last, instant);
    let mut first_ns = 0;
    for seq in first..=last {
        let (sequence, value, tags_empty) = backend::next(&mut reader).unwrap();
        verify(sequence, &value, tags_empty, seq, &text);
        if seq == first {
            first_ns = began.elapsed().as_nanos();
        }
    }
    println!(
        "{}",
        json!({"first_ns": first_ns, "history_ns": began.elapsed().as_nanos()})
    );
    if following {
        io::stdout().flush().unwrap();
        let (sequence, value, tags_empty) = backend::next(&mut reader).unwrap();
        verify(sequence, &value, tags_empty, last + 1, &text);
        println!("{}", json!({"live_seq": sequence}));
    } else {
        assert!(backend::next(&mut reader).is_none());
    }
}
