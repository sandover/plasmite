pub use plasmite::api::Pool;
use plasmite::api::{Durability, Feed, Follow, Read};
use serde_json::Value;

pub fn feed(pool: &mut Pool, data: &Value, flush: bool) -> Result<u64, String> {
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    pool.feed(data, Feed::default().durability(durability))
        .map(|message| message.seq)
        .map_err(|error| error.to_string())
}

pub fn follow(pool: &Pool) -> Follow<'_> {
    pool.follow(Read::default()).unwrap()
}

pub fn next(reader: &mut Follow<'_>) -> Result<Option<(u64, Option<u64>)>, String> {
    reader
        .next_message()
        .and_then(|message| {
            message
                .map(|message| Ok((message.seq, crate::check_payload(message.data()?))))
                .transpose()
        })
        .map_err(|error| error.to_string())
}
