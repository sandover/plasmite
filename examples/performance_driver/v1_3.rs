use super::Fixture;
use plasmite::api::{
    Durability, Lite3DocRef, Lite3Tail, Pool as LibraryPool, PoolApiExt, Tail, TailOptions,
};
use serde_json::Value;

pub struct Pool {
    inner: LibraryPool,
    bytes: Vec<u64>,
}

pub fn open(path: &str) -> Result<Pool, String> {
    LibraryPool::open(path)
        .map(|inner| Pool {
            inner,
            bytes: Vec::new(),
        })
        .map_err(|error| error.to_string())
}

pub fn feed(pool: &mut Pool, data: &Value, flush: bool) -> Result<u64, String> {
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    pool.inner
        .append_json_now(data, &[], durability)
        .map(|message| message.seq)
        .map_err(|error| error.to_string())
}

pub enum Reader<'a> {
    Json(Tail<'a>),
    Native(Lite3Tail<'a>),
}

pub fn follow<'a>(pool: &'a Pool, fixture: &Fixture) -> Reader<'a> {
    retained(pool, fixture, 1)
}

pub fn retained<'a>(pool: &'a Pool, fixture: &Fixture, first: u64) -> Reader<'a> {
    let options = TailOptions {
        since_seq: Some(first),
        ..Default::default()
    };
    match fixture {
        Fixture::NativeBytes(_) => Reader::Native(pool.inner.tail_lite3(options)),
        Fixture::Json(_) => Reader::Json(pool.inner.tail(options)),
    }
}

unsafe extern "C" {
    fn benchmark_encode_reading(
        buffer: *mut u8,
        capacity: usize,
        length: *mut usize,
        id: i64,
        bytes: *const u8,
        count: usize,
    ) -> i32;
    fn benchmark_check_reading(
        buffer: *mut u8,
        length: usize,
        id: *mut i64,
        expected: *const u8,
        count: usize,
    ) -> i32;
}

pub fn feed_native(pool: &mut Pool, id: u64, bytes: &[u8], flush: bool) -> Result<u64, String> {
    let words = bytes.len().div_ceil(std::mem::size_of::<u64>()) + 128;
    if pool.bytes.len() < words {
        pool.bytes.resize(words, 0);
    }
    let mut length = 0;
    let buffer = pool.bytes.as_mut_ptr().cast();
    let status = unsafe {
        benchmark_encode_reading(
            buffer,
            std::mem::size_of_val(pool.bytes.as_slice()),
            &mut length,
            id.try_into().unwrap(),
            bytes.as_ptr(),
            bytes.len(),
        )
    };
    if status != 0 {
        return Err("1.3 could not encode the native reading".into());
    }
    let payload = unsafe { std::slice::from_raw_parts(buffer, length) };
    let durability = if flush {
        Durability::Flush
    } else {
        Durability::Fast
    };
    pool.inner
        .append_lite3_now(payload, durability)
        .map_err(|error| error.to_string())
}

pub fn next(
    reader: &mut Reader<'_>,
    fixture: &Fixture,
) -> Result<Option<(u64, Option<u64>)>, String> {
    match (reader, fixture) {
        (Reader::Json(reader), Fixture::Json(expected)) => reader
            .next_message()
            .map(|message| {
                message.map(|message| (message.seq, crate::check_payload(&message.data, expected)))
            })
            .map_err(|error| error.to_string()),
        (Reader::Native(reader), Fixture::NativeBytes(expected)) => {
            let Some(mut frame) = reader.next_frame().map_err(|error| error.to_string())? else {
                return Ok(None);
            };
            let doc = Lite3DocRef::new(&frame.payload);
            let data = doc.key_offset("data").map_err(|error| error.to_string())?;
            if doc.bool_at_key(data, "end").unwrap_or(false) {
                return Ok(Some((frame.seq, None)));
            }
            let mut id = 0;
            let status = unsafe {
                benchmark_check_reading(
                    frame.payload.as_mut_ptr(),
                    frame.payload.len(),
                    &mut id,
                    expected.as_ptr(),
                    expected.len(),
                )
            };
            if status != 0 || id < 0 {
                return Err("1.3 reader found an invalid native reading".into());
            }
            Ok(Some((frame.seq, Some(id as u64))))
        }
        _ => Err("reader and fixture disagree".into()),
    }
}

pub fn feed_batch(
    _pool: &Pool,
    _ids: &[u64],
    _bytes: &[u8],
    _flush: bool,
) -> Result<Vec<u64>, String> {
    Err("1.3 does not support batches".into())
}

pub fn feed_json_batch(_pool: &Pool, _values: &[Value]) -> Result<Vec<u64>, String> {
    Err("1.3 does not support batches".into())
}

pub type Batch = Vec<()>;

pub fn next_batch(_reader: &mut Reader<'_>, _buffer: &mut Batch) -> Result<usize, String> {
    Err("1.3 does not support batches".into())
}

pub fn check_message(_message: &(), _fixture: &Fixture) -> Result<(u64, Option<u64>), String> {
    Err("1.3 does not support batches".into())
}
