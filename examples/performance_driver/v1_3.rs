pub use plasmite::api::Pool;
use plasmite::api::{Durability, PoolApiExt, Tail, TailOptions};
use serde_json::Value;

pub fn open(path: &str) -> Result<Pool, String> {
    Pool::open(path).map_err(|error| error.to_string())
}

pub fn feed(pool: &mut Pool, data: &Value, flush: bool) -> Result<u64, String> {
    let durability = if flush { Durability::Flush } else { Durability::Fast };
    pool.append_json_now(data, &[], durability)
        .map(|message| message.seq)
        .map_err(|error| error.to_string())
}

pub fn follow(pool: &Pool) -> Tail<'_> {
    pool.tail(TailOptions { since_seq: Some(1), ..Default::default() })
}

pub fn next(reader: &mut Tail<'_>) -> Result<Option<(u64, Option<u64>)>, String> {
    reader
        .next_message()
        .map(|message| message.map(|message| (message.seq, crate::check_payload(&message.data))))
        .map_err(|error| error.to_string())
}
