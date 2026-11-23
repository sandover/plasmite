use plasmite::api::{GapPolicy, Pool, PoolApiExt, Tail, TailOptions};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub fn open(path: &Path) -> Pool {
    Pool::open(path).unwrap()
}

pub fn read<'a>(pool: &'a Pool, lane: &str, first: u64, last: u64, _: u64) -> Tail<'a> {
    assert!(matches!(lane, "fetch-sequence" | "follow-lookback"));
    pool.tail(TailOptions {
        since_seq: Some(first),
        max_messages: (lane == "fetch-sequence").then_some((last - first + 1) as usize),
        timeout: Some(Duration::from_secs(5)),
        gap_policy: GapPolicy::Error,
        ..Default::default()
    })
}

pub fn next(reader: &mut Tail<'_>) -> Option<(u64, Value, bool)> {
    reader.next_message().unwrap().map(|item| {
        (item.seq, item.data, item.meta.tags.is_empty())
    })
}
