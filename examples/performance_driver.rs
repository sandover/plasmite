//! A process-per-participant benchmark for local Rust feed and follow.
#[path = "performance_driver/local.rs"]
mod local;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use local::Pool;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{BufWriter, Write, stdin};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{TrySendError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WARMUP_ID: u64 = 9_007_199_254_740_991;

struct Clock {
    instant: Instant,
    epoch_ns: u64,
}

impl Clock {
    fn new() -> Self {
        let instant = Instant::now();
        let epoch_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        Self { instant, epoch_ns }
    }

    fn now(&self) -> u64 {
        self.epoch_ns + self.instant.elapsed().as_nanos() as u64
    }

    fn wait_for(&self, due: u64) {
        while let Some(delay) = due.checked_sub(self.now()) {
            if delay > 60_000 {
                std::thread::sleep(Duration::from_nanos(delay - 50_000));
            } else {
                std::hint::spin_loop();
            }
        }
    }
}

struct WriterSchedule {
    writer_id: u64,
    writers: u64,
    rate: u64,
    seconds: u64,
}

enum Fixture {
    Json(Value),
    NativeBytes(Vec<u8>),
}

impl Fixture {
    fn from_env() -> Self {
        let name = std::env::var("PLASMITE_BENCH_FIXTURE").unwrap_or_else(|_| "small-json".into());
        match name.as_str() {
            "small-json" => Self::Json(json!({"device":"roof","id":0,"reading":21})),
            "agent-diff" => {
                let diff = fs::read_to_string(std::env::var_os("PLASMITE_BENCH_DIFF").unwrap())
                    .expect("read the benchmark diff");
                Self::Json(json!({"id":0,"path":"service/checks.py","diff":diff}))
            }
            "small-binary" | "image" | "small-native-bytes" | "image-native-bytes"
            | "imu-native-bytes" | "image-192k" | "image-769k" => {
                let bytes = fs::read(std::env::var_os("PLASMITE_BENCH_BYTES").unwrap())
                    .expect("read the benchmark bytes");
                match name.as_str() {
                    "small-native-bytes" | "image-native-bytes" | "imu-native-bytes"
                    | "image-192k" | "image-769k" => Self::NativeBytes(bytes),
                    _ => Self::Json(
                        json!({"id":0,"encoding":"base64","bytes":STANDARD.encode(bytes)}),
                    ),
                }
            }
            _ => panic!("unknown benchmark fixture: {name}"),
        }
    }
}

fn writer(
    mut pool: Pool,
    schedule: WriterSchedule,
    ready: &Path,
    flush: bool,
    mut output: impl Write,
    mut fixture: Fixture,
) {
    let WriterSchedule {
        writer_id,
        writers,
        rate,
        seconds,
    } = schedule;
    let clock = Clock::new();
    let count = rate * seconds;
    let burst = std::env::var("PLASMITE_BENCH_BURST")
        .map(|value| value.parse::<u64>().expect("burst size"))
        .unwrap_or(1);
    assert!(burst > 0);
    let (tx, rx) = sync_channel(1024);
    let expected = (count + writers - writer_id - 1) / writers;
    let mut written = Vec::with_capacity(expected as usize);
    let mut schedule = Vec::with_capacity(expected as usize);
    fs::write(ready, "").unwrap();
    let start: u64 = stdin().lines().next().unwrap().unwrap().parse().unwrap();
    std::thread::scope(|scope| {
        let schedule_thread = scope.spawn(|| {
            for (sample, id) in (writer_id..count).step_by(writers as usize).enumerate() {
                let burst_start_id = id - sample as u64 % burst * writers;
                let due = start + burst_start_id * 1_000_000_000 / rate;
                clock.wait_for(due);
                let queued = clock.now();
                // Keep accounting for arrivals when the writer falls behind.
                let admitted = match tx.try_send(id) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_)) => false,
                    Err(TrySendError::Disconnected(_)) => panic!("writer exited"),
                };
                schedule.push((id, due, queued, admitted));
            }
            drop(tx);
        });
        for id in rx {
            let start = clock.now();
            let sequence = match &mut fixture {
                Fixture::Json(data) => {
                    data["id"] = id.into();
                    local::feed(&mut pool, data, flush)
                }
                Fixture::NativeBytes(bytes) => local::feed_native(&mut pool, id, bytes, flush),
            }
            .unwrap();
            written.push((id, sequence, start, clock.now()));
        }
        schedule_thread.join().unwrap();
    });
    serde_json::to_writer(
        &mut output,
        &json!({"scheduled":schedule,"written":written}),
    )
    .unwrap();
    output.flush().unwrap();
}

fn check_payload(data: &Value, expected: &Value) -> Option<u64> {
    let data = data.as_object().expect("expected an object");
    if data.len() == 1 && data.get("end").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = data.get("id").and_then(Value::as_u64).expect("missing id");
    if id == WARMUP_ID {
        assert!(data.len() == 3 && data["device"] == "roof" && data["reading"] == 21);
    } else {
        let expected = expected.as_object().unwrap();
        assert_eq!(data.len(), expected.len());
        for (key, value) in expected {
            if key != "id" {
                assert!(data.get(key) == Some(value), "invalid fixture field {key}");
            }
        }
    }
    Some(id)
}

fn reader(pool: Pool, ready: &Path, mut output: impl Write, expected: usize, fixture: &Fixture) {
    let clock = Clock::new();
    let mut follow = local::follow(&pool, fixture);
    let mut verified = Vec::with_capacity(expected);
    fs::write(ready, "").unwrap();
    let result = loop {
        let (sequence, id) = match local::next(&mut follow, fixture) {
            Ok(Some(pair)) => pair,
            Ok(None) => break "reader ended before sentinel".into(),
            Err(error) => break error,
        };
        let Some(id) = id else { break String::new() };
        if id != WARMUP_ID {
            verified.push((id, sequence, clock.now()));
        }
    };
    serde_json::to_writer(&mut output, &json!({"verified":verified,"error":result})).unwrap();
    output.flush().unwrap();
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mut pool = local::open(&args[2]).unwrap();
    if args[1] == "finish" {
        local::feed(&mut pool, &json!({"end":true}), false).unwrap();
        return;
    }
    let ready = PathBuf::from(&args[3]);
    let output = BufWriter::new(File::create(&args[4]).unwrap());
    let fixture = Fixture::from_env();
    match args[1].as_str() {
        "read" => reader(pool, &ready, output, args[5].parse().unwrap(), &fixture),
        "write" => writer(
            pool,
            WriterSchedule {
                writer_id: args[5].parse().unwrap(),
                writers: args[6].parse().unwrap(),
                rate: args[7].parse().unwrap(),
                seconds: args[8].parse().unwrap(),
            },
            &ready,
            args[9] == "flush",
            output,
            fixture,
        ),
        _ => panic!("unknown driver role"),
    }
}
