use super::Fixture;
pub use plasmite::Pool;
use plasmite::{Durability, Message, Reader};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Visitor};
use serde_json::Value;
use std::fmt;
use std::path::Path;

pub fn open(path: &str) -> Result<Pool, String> {
    plasmite::Pool::open(Path::new(path)).map_err(|error| error.to_string())
}

pub fn feed(pool: &mut Pool, data: &impl Serialize, flush: bool) -> Result<u64, String> {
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

struct Bytes<'a>(&'a [u8]);

impl Serialize for Bytes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self.0)
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Bytes<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ByteVisitor<'a>(std::marker::PhantomData<Bytes<'a>>);

        impl<'de: 'a, 'a> Visitor<'de> for ByteVisitor<'a> {
            type Value = Bytes<'a>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("native bytes")
            }

            fn visit_borrowed_bytes<E: serde::de::Error>(
                self,
                bytes: &'de [u8],
            ) -> Result<Self::Value, E> {
                Ok(Bytes(bytes))
            }
        }

        deserializer.deserialize_bytes(ByteVisitor(std::marker::PhantomData))
    }
}

#[derive(Serialize)]
struct BinaryPayload<'a> {
    id: u64,
    bytes: Bytes<'a>,
}

pub fn feed_native(pool: &mut Pool, id: u64, bytes: &[u8], flush: bool) -> Result<u64, String> {
    feed(
        pool,
        &BinaryPayload {
            id,
            bytes: Bytes(bytes),
        },
        flush,
    )
}

pub fn feed_batch(pool: &Pool, ids: &[u64], bytes: &[u8], flush: bool) -> Result<Vec<u64>, String> {
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    let payloads: Vec<_> = ids
        .iter()
        .map(|&id| BinaryPayload {
            id,
            bytes: Bytes(bytes),
        })
        .collect();
    pool.writer()
        .durability(durability)
        .feed_many(&payloads)
        .map(|receipts| receipts.into_iter().map(|receipt| receipt.seq()).collect())
        .map_err(|error| error.to_string())
}

pub fn feed_json_batch(pool: &Pool, values: &[Value]) -> Result<Vec<u64>, String> {
    pool.feed_many(values)
        .map(|receipts| receipts.into_iter().map(|receipt| receipt.seq()).collect())
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BinaryRead<'a> {
    id: Option<u64>,
    #[serde(borrow)]
    bytes: Option<Bytes<'a>>,
    end: Option<bool>,
}

pub fn follow(pool: &Pool, _fixture: &Fixture) -> Reader {
    pool.follow().unwrap()
}

pub fn retained(pool: &Pool, _fixture: &Fixture, first: u64) -> Reader {
    pool.reader().since(first).fetch().unwrap()
}

pub fn next(reader: &mut Reader, fixture: &Fixture) -> Result<Option<(u64, Option<u64>)>, String> {
    reader
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .map(|message| check_message(&message, fixture))
        .transpose()
}

pub type Batch = Vec<Message>;

pub fn next_batch(reader: &mut Reader, buffer: &mut Batch) -> Result<usize, String> {
    reader
        .recv_many(buffer, 64)
        .map_err(|error| error.to_string())
}

pub fn check_message(message: &Message, fixture: &Fixture) -> Result<(u64, Option<u64>), String> {
    let id = match fixture {
        Fixture::Json(expected) => crate::check_payload(
            &message.data::<Value>().map_err(|err| err.to_string())?,
            expected,
        ),
        Fixture::NativeBytes(expected) => {
            let data = message
                .data::<BinaryRead<'_>>()
                .map_err(|err| err.to_string())?;
            match (data.id, data.bytes, data.end) {
                (None, None, Some(true)) => None,
                (Some(id), Some(Bytes(bytes)), None) if bytes == expected => Some(id),
                _ => panic!("invalid native bytes fixture payload"),
            }
        }
    };
    Ok((message.seq(), id))
}
