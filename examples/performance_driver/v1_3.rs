use super::Fixture;
pub use plasmite::api::Pool;
use plasmite::api::{Durability, PoolApiExt, Tail, TailOptions};
use serde_json::Value;

pub fn open(path: &str) -> Result<Pool, String> {
    Pool::open(path).map_err(|error| error.to_string())
}

pub fn feed(pool: &mut Pool, data: &Value, flush: bool) -> Result<u64, String> {
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    pool.append_json_now(data, &[], durability)
        .map(|message| message.seq)
        .map_err(|error| error.to_string())
}

pub fn follow(pool: &Pool) -> Tail<'_> {
    pool.tail(TailOptions {
        since_seq: Some(1),
        ..Default::default()
    })
}

pub fn feed_native(_pool: &mut Pool, _id: u64, _bytes: &[u8], _flush: bool) -> Result<u64, String> {
    Err("the 1.3 driver accepts JSON only".into())
}

pub fn next(
    reader: &mut Tail<'_>,
    fixture: &Fixture,
) -> Result<Option<(u64, Option<u64>)>, String> {
    let Fixture::Json(expected) = fixture else {
        return Err("the 1.3 driver accepts JSON only".into());
    };
    reader
        .next_message()
        .map(|message| {
            message.map(|message| (message.seq, crate::check_payload(&message.data, expected)))
        })
        .map_err(|error| error.to_string())
}
