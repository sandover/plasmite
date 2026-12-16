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

#[cfg(unix)]
fn cpu_time_ns() -> Option<u64> {
    let mut clock = std::mem::MaybeUninit::uninit();
    if unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, clock.as_mut_ptr()) } != 0 {
        return None;
    }
    let clock = unsafe { clock.assume_init() };
    let seconds = u64::try_from(clock.tv_sec).ok()?;
    let nanos = u64::try_from(clock.tv_nsec).ok()?;
    Some(seconds * 1_000_000_000 + nanos)
}

#[cfg(windows)]
fn cpu_time_ns() -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Some((ticks(kernel) + ticks(user)) * 100)
}

fn elapsed_cpu_ns(start: Option<u64>) -> Option<u64> {
    cpu_time_ns()?.checked_sub(start?)
}

enum Clock {
    WallTime {
        instant: Instant,
        epoch_ns: u64,
    },
    #[cfg(windows)]
    WindowsQpc {
        frequency: u64,
    },
}

impl Clock {
    fn new() -> Self {
        #[cfg(windows)]
        if std::env::var("PLASMITE_BENCH_CLOCK").as_deref() == Ok("windows-qpc") {
            return Self::windows_qpc();
        }
        let instant = Instant::now();
        let epoch_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        Self::WallTime { instant, epoch_ns }
    }

    fn now(&self) -> u64 {
        match self {
            Self::WallTime { instant, epoch_ns } => *epoch_ns + instant.elapsed().as_nanos() as u64,
            #[cfg(windows)]
            Self::WindowsQpc { frequency } => {
                let mut count = 0;
                assert!(unsafe { QueryPerformanceCounter(&mut count) } != 0 && count >= 0);
                (count as u128 * 1_000_000_000 / u128::from(*frequency)) as u64
            }
        }
    }

    #[cfg(windows)]
    fn windows_qpc() -> Self {
        let mut frequency = 0;
        assert!(unsafe { QueryPerformanceFrequency(&mut frequency) } != 0 && frequency > 0);
        Self::WindowsQpc {
            frequency: frequency as u64,
        }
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

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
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
    let expected = (count + writers - writer_id - 1) / writers;
    let mut written = Vec::with_capacity(expected as usize);
    let mut schedule = Vec::with_capacity(expected as usize);
    fs::write(ready, "").unwrap();
    let start: u64 = stdin().lines().next().unwrap().unwrap().parse().unwrap();
    let batched = batch_enabled();
    let cpu_start = cpu_time_ns();
    std::thread::scope(|scope| {
        if batched {
            let Fixture::NativeBytes(bytes) = &fixture else {
                panic!("batch workload requires native byte fields");
            };
            let (batches, pending) = sync_channel(1024 / burst as usize);
            let schedule_thread = scope.spawn(|| {
                let ids: Vec<_> = (writer_id..count).step_by(writers as usize).collect();
                for batch in ids.chunks(burst as usize) {
                    let due = start + batch[0] * 1_000_000_000 / rate;
                    clock.wait_for(due);
                    let queued = clock.now();
                    let admitted = match batches.try_send(batch.to_vec()) {
                        Ok(()) => true,
                        Err(TrySendError::Full(_)) => false,
                        Err(TrySendError::Disconnected(_)) => panic!("writer exited"),
                    };
                    schedule.extend(batch.iter().map(|&id| (id, due, queued, admitted)));
                }
                drop(batches);
            });
            for batch in pending {
                let start = clock.now();
                let receipts = local::feed_batch(&pool, &batch, bytes, flush).unwrap();
                let committed = clock.now();
                assert_eq!(receipts.len(), batch.len());
                written.extend(
                    batch
                        .into_iter()
                        .zip(receipts)
                        .map(|(id, sequence)| (id, sequence, start, committed)),
                );
            }
            schedule_thread.join().unwrap();
            return;
        }
        let (tx, rx) = sync_channel(1024);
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
        &json!({"scheduled":schedule,"written":written,"cpu_ns":elapsed_cpu_ns(cpu_start)}),
    )
    .unwrap();
    output.flush().unwrap();
}

fn batch_enabled() -> bool {
    std::env::var_os("PLASMITE_BENCH_BATCH").is_some_and(|value| value == "1")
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
    let cpu_start = cpu_time_ns();
    let result = if batch_enabled() {
        let mut batch = local::Batch::new();
        'read: loop {
            if let Err(error) = local::next_batch(&mut follow, &mut batch) {
                break error;
            }
            if batch.is_empty() {
                break "reader ended before sentinel".into();
            }
            for message in batch.drain(..) {
                let (sequence, id) = local::check_message(&message, fixture).unwrap();
                let Some(id) = id else {
                    break 'read String::new();
                };
                verified.push((id, sequence, clock.now()));
            }
        }
    } else {
        loop {
            let (sequence, id) = match local::next(&mut follow, fixture) {
                Ok(Some(pair)) => pair,
                Ok(None) => break "reader ended before sentinel".into(),
                Err(error) => break error,
            };
            let Some(id) = id else { break String::new() };
            if id != WARMUP_ID {
                verified.push((id, sequence, clock.now()));
            }
        }
    };
    serde_json::to_writer(
        &mut output,
        &json!({"verified":verified,"error":result,"cpu_ns":elapsed_cpu_ns(cpu_start)}),
    )
    .unwrap();
    output.flush().unwrap();
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(windows)]
    if args.get(1).is_some_and(|arg| arg == "--sample-windows-qpc") {
        println!("{}", Clock::windows_qpc().now());
        return;
    }
    let mut pool = local::open(&args[2]).unwrap();
    if args[1] == "finish" {
        local::feed(&mut pool, &json!({"end":true}), false).unwrap();
        return;
    }
    if matches!(
        args[1].as_str(),
        "capacity-fill" | "capacity-check" | "bulk-fill"
    ) {
        let fixture = &Path::new(&args[4]);
        let bytes = fs::read(fixture).unwrap();
        let mut fixture = match args[3].as_str() {
            "json" => Fixture::Json(serde_json::from_slice(&bytes).unwrap()),
            "bytes" => Fixture::NativeBytes(bytes),
            _ => panic!("unknown capacity fixture format"),
        };
        let first: u64 = args[5].parse().unwrap();
        let last: u64 = args[6].parse().unwrap();
        if args[1] != "capacity-check" {
            if let Some(size) = args.get(7) {
                let size: usize = size.parse().unwrap();
                let Fixture::Json(data) = fixture else {
                    panic!("the throughput batch expects JSON");
                };
                for start in (first..=last).step_by(size) {
                    let end = last.min(start + size as u64 - 1);
                    let values: Vec<_> = (start..=end)
                        .map(|id| {
                            let mut value = data.clone();
                            value["id"] = id.into();
                            value
                        })
                        .collect();
                    let receipts = local::feed_json_batch(&pool, &values).unwrap();
                    assert!(receipts.into_iter().eq(start..=end));
                }
                return;
            }
            let start = cpu_time_ns();
            for id in first..=last {
                let sequence = match &mut fixture {
                    Fixture::Json(data) => {
                        data["id"] = id.into();
                        local::feed(&mut pool, data, false)
                    }
                    Fixture::NativeBytes(bytes) => local::feed_native(&mut pool, id, bytes, false),
                };
                assert_eq!(sequence.unwrap(), id);
            }
            if args[1] == "bulk-fill" {
                println!("{}", json!({"cpu_ns":elapsed_cpu_ns(start)}));
            }
        } else {
            let mut reader = local::retained(&pool, &fixture, first);
            for sequence in first..=last {
                assert_eq!(
                    local::next(&mut reader, &fixture).unwrap(),
                    Some((sequence, Some(sequence)))
                );
            }
        }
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
