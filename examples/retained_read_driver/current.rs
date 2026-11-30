use plasmite::{Pool, Reader};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

pub fn open(path: &Path) -> Pool {
    plasmite::Pool::open(path).unwrap()
}

pub fn read(pool: &Pool, lane: &str, first: u64, last: u64, instant: u64) -> Reader {
    let reader = pool.reader();
    match lane {
        "fetch-sequence" => reader.since(first).fetch(),
        "fetch-time" => reader
            .since_time(UNIX_EPOCH + Duration::from_nanos(instant))
            .unwrap()
            .fetch(),
        "follow-lookback" => reader.last(last - first + 1).follow(),
        _ => panic!("unknown retained-read lane"),
    }
    .unwrap()
}

pub fn next(reader: &mut Reader) -> Option<(u64, Value, bool)> {
    reader
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .map(|item| (item.seq(), item.data().unwrap(), item.tags().is_empty()))
}
