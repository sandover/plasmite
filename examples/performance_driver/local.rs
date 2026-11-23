pub use plasmite::Pool;
use plasmite::{Durability, Reader, open_pool};
use serde_json::Value;
use std::path::Path;

pub fn open(path: &str) -> Result<Pool, String> {
    open_pool(Path::new(path)).map_err(|error| error.to_string())
}

pub fn feed(pool: &mut Pool, data: &Value, flush: bool) -> Result<u64, String> {
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    pool.writer()
        .durability(durability)
        .feed(data)
        .map(|message| message.expect("local feed returns a receipt").seq())
        .map_err(|error| error.to_string())
}

pub fn follow(pool: &Pool) -> Reader {
    pool.follow().unwrap()
}

pub fn next(reader: &mut Reader) -> Result<Option<(u64, Option<u64>)>, String> {
    reader
        .next()
        .transpose()
        .and_then(|message| {
            message
                .map(|message| {
                    let data = message.data::<Value>()?;
                    Ok((message.seq(), crate::check_payload(&data)))
                })
                .transpose()
        })
        .map_err(|error| error.to_string())
}
