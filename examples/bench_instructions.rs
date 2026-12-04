//! Count instructions in local pool and JSON work, excluding fixture setup.
use base64::Engine;
use plasmite::view::MessageView;
use plasmite::{Client, PoolOptions};
use serde::Serialize;
use std::hint::black_box;

#[unsafe(no_mangle)]
#[inline(never)]
fn plasmite_counted_operation(operation: &mut dyn FnMut(), iterations: usize) {
    for _ in 0..iterations {
        black_box(&mut *operation)();
    }
}

struct ByteField(Vec<u8>);

impl Serialize for ByteField {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

#[derive(Serialize)]
struct BytesFixture {
    id: u64,
    encoding: &'static str,
    bytes: ByteField,
}

fn measure_pool(
    operation: &str,
    data: &impl Serialize,
    expected: &serde_json::Value,
    tags: &[&str],
    iterations: usize,
    fixture_len: usize,
) {
    let directory = tempfile::tempdir().expect("create scratch directory");
    let client = Client::new().with_pool_dir(directory.path());
    let capacity = ((fixture_len + 512) * iterations * 2).max(1 << 20);
    let pool = client
        .create_pool("instructions", PoolOptions::new(capacity as u64))
        .expect("create scratch pool");
    let writer = pool.writer().tags(tags.iter().copied());
    let mut messages = Vec::with_capacity(iterations);
    if operation == "append" {
        plasmite_counted_operation(
            &mut || {
                black_box(writer.feed(black_box(data)).unwrap().unwrap());
            },
            iterations,
        );
        let mut reader = pool.fetch().unwrap();
        for _ in 0..iterations {
            messages.push(reader.recv().unwrap());
        }
    } else {
        for _ in 0..iterations {
            writer.feed(data).unwrap().unwrap();
        }
        let mut reader = pool.fetch().unwrap();
        plasmite_counted_operation(
            &mut || messages.push(black_box(reader.recv().unwrap())),
            iterations,
        );
    }
    for (index, message) in messages.iter().enumerate() {
        let envelope: serde_json::Value = serde_json::from_slice(&message.json().unwrap()).unwrap();
        assert_eq!(&envelope["data"], expected);
        assert_eq!(message.seq(), index as u64 + 1);
        assert_eq!(message.tags(), tags);
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let [_, operation, fixture, iterations] = args.as_slice() else {
        panic!("usage: bench_instructions encode|decode|append|replay FIXTURE ITERATIONS");
    };
    let iterations = iterations.parse().expect("positive iteration count");
    assert!(iterations > 0);
    let json = std::fs::read(fixture).expect("read fixture");
    let name = std::path::Path::new(fixture)
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap();
    let tags: &[&str] = if name == "tagged-json" {
        &["handoff", "from:tests"]
    } else {
        &[]
    };
    let document = MessageView::from_json(&json, tags).expect("prepare fixture");
    let expected: serde_json::Value = serde_json::from_slice(&json).unwrap();
    let decoded: serde_json::Value =
        serde_json::from_slice(&document.data().to_json().unwrap()).unwrap();
    assert_eq!(decoded, expected);
    match operation.as_str() {
        "encode" => plasmite_counted_operation(
            &mut || {
                black_box(MessageView::from_json(black_box(&json), tags).unwrap());
            },
            iterations,
        ),
        "decode" => plasmite_counted_operation(
            &mut || {
                black_box(black_box(document.data()).to_json().unwrap());
            },
            iterations,
        ),
        "append" | "replay" if name == "small-binary" || name == "image" => {
            let fixture = BytesFixture {
                id: expected["id"].as_u64().unwrap(),
                encoding: "base64",
                bytes: ByteField(
                    base64::engine::general_purpose::STANDARD
                        .decode(expected["bytes"].as_str().unwrap())
                        .unwrap(),
                ),
            };
            measure_pool(operation, &fixture, &expected, tags, iterations, json.len());
        }
        "append" | "replay" => {
            measure_pool(
                operation,
                &expected,
                &expected,
                tags,
                iterations,
                json.len(),
            );
        }
        _ => panic!("unknown operation {operation}"),
    }
}
