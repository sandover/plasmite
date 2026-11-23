//! Append complete CLI messages through the same local and remote API paths.

use super::message_stream::{InputFormat, InputRecord, read_records};
use super::output::OutputMode;
use super::output_support::{emit_lite3, emit_message};
use super::support::message_from_lite3;
use crate::ColorMode;
use plasmite::api::{
    Durability, Error, ErrorKind, Feed, FeedInput, Message, Pool, RemotePool, lite3,
};
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MessageInput {
    seq: u64,
    time: String,
    meta: MessageMeta,
    data: Value,
}

#[derive(Deserialize)]
struct MessageMeta {
    tags: Vec<String>,
    source: Option<String>,
}

// Reserve only the canonical output envelope. Partial envelopes and objects
// with application fields remain ordinary data, even when they contain `data`.
fn is_message_shape(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == 4
            && ["seq", "time", "meta", "data"]
                .iter()
                .all(|key| object.contains_key(*key))
            && object["meta"]
                .as_object()
                .is_some_and(|meta| meta.contains_key("tags"))
    })
}

struct RecordData {
    data: Value,
    tags: Vec<String>,
    source: Option<String>,
}

fn record_data(value: Value, tags: &[String], source: Option<&str>) -> Result<RecordData, Error> {
    if !is_message_shape(&value) {
        return Ok(RecordData {
            data: value,
            tags: tags.to_vec(),
            source: source.map(str::to_owned),
        });
    }
    if !tags.is_empty() {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("complete messages supply their own tags")
            .with_hint("Remove --tag to preserve the message's original tags."));
    }
    let message: MessageInput = serde_json::from_value(value).map_err(|err| {
        Error::new(ErrorKind::Usage)
            .with_message("invalid complete message")
            .with_hint("Expected seq, RFC 3339 time, meta.tags strings, and object data.")
            .with_source(err)
    })?;
    if message.seq == 0 {
        return Err(
            Error::new(ErrorKind::Usage).with_message("source message seq must be positive")
        );
    }
    // The time crate also accepts arbitrary date/time separators.
    if !matches!(message.time.as_bytes().get(10), Some(b'T' | b't')) {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("invalid source message time")
            .with_hint("Use an RFC 3339 timestamp."));
    }
    time::OffsetDateTime::parse(
        &message.time,
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|err| {
        Error::new(ErrorKind::Usage)
            .with_message("invalid source message time")
            .with_hint("Use an RFC 3339 timestamp.")
            .with_source(err)
    })?;
    Ok(RecordData {
        data: message.data,
        tags: message.meta.tags,
        source: message.meta.source,
    })
}

fn record_payload(
    record: InputRecord,
    tags: &[String],
    source: Option<&str>,
) -> Result<Vec<u8>, Error> {
    match record {
        InputRecord::Lite3 {
            seq,
            timestamp_ns,
            payload,
        } => {
            let _ = (seq, timestamp_ns);
            if !tags.is_empty() {
                return Err(Error::new(ErrorKind::Usage)
                    .with_message("Lite3 already contains a complete message")
                    .with_hint("Remove --tag for Lite3 input."));
            }
            Ok(payload)
        }
        InputRecord::Json(value) => {
            let RecordData { data, tags, source } = record_data(value, tags, source)?;
            let payload = lite3::encode_message(&tags, &data)
                .map_err(|err| err.with_hint("Put message contents in an object."))?;
            match source {
                Some(source) => Ok(plasmite::view::MessageView::from_feed_bytes(
                    payload.as_slice(),
                )?
                .with_source(&source)?
                .to_lite3()?
                .to_vec()),
                None => Ok(payload.as_slice().to_vec()),
            }
        }
    }
}

pub(crate) fn missing_feed_data_error() -> Error {
    Error::new(ErrorKind::Usage)
        .with_message("missing message input")
        .with_hint("Pipe messages to feed or provide a message argument.")
}

pub(crate) struct FeedIngestContext<'a> {
    pub(crate) tags: &'a [String],
    pub(crate) source: Option<&'a str>,
    pub(crate) durability: Durability,
    pub(crate) pool_handle: &'a mut Pool,
    pub(crate) color_mode: ColorMode,
    pub(crate) output_mode: OutputMode,
    pub(crate) input: InputFormat,
    pub(crate) stop: Option<&'a AtomicBool>,
}

pub(crate) struct RemoteFeedIngestContext<'a> {
    pub(crate) tags: &'a [String],
    pub(crate) source: Option<&'a str>,
    pub(crate) durability: Durability,
    pub(crate) remote_pool: &'a RemotePool,
    pub(crate) color_mode: ColorMode,
    pub(crate) output_mode: OutputMode,
    pub(crate) input: InputFormat,
    pub(crate) stop: Option<&'a AtomicBool>,
}

#[derive(Copy, Clone)]
struct IngestOptions<'a> {
    tags: &'a [String],
    source: Option<&'a str>,
    input: InputFormat,
    output: OutputMode,
    color: ColorMode,
    emit: bool,
    stop: Option<&'a AtomicBool>,
}

fn ingest_with_append(
    reader: impl Read,
    options: IngestOptions<'_>,
    mut append: impl FnMut(&[u8]) -> Result<Message, Error>,
) -> Result<u64, Error> {
    let count = read_records(reader, options.input, |record| {
        let payload = record_payload(record, options.tags, options.source)?;
        if options
            .stop
            .is_some_and(|stop| stop.load(Ordering::Acquire))
        {
            return Ok(());
        }
        let receipt = append(&payload)?;
        // A stdout error stops ingestion after the append has succeeded.
        if options.emit {
            if options.output.is_binary() {
                emit_lite3(
                    receipt.seq,
                    receipt.time,
                    receipt.to_lite3()?,
                    options.output,
                )?;
            } else {
                emit_message(
                    message_from_lite3(receipt.seq, receipt.time, receipt.to_lite3()?)?,
                    options.output,
                    options.color,
                )?;
            }
        }
        Ok(())
    })?;
    Ok(count)
}

fn emit_receipt(receipt: Message, output: OutputMode, color: ColorMode) -> Result<(), Error> {
    // A stdout error stops ingestion after the append has succeeded.
    match output {
        OutputMode::Json => {
            let mut json = receipt.to_cli_json()?;
            json.push(b'\n');
            super::output::write_stdout(&json)
        }
        mode if mode.is_binary() => {
            emit_lite3(receipt.seq, receipt.time, receipt.to_lite3()?, mode)
        }
        mode => super::output::emit_json_line(receipt.to_cli_json()?, mode, color),
    }
}

pub(crate) fn ingest_from_stdin(
    reader: impl Read,
    ctx: FeedIngestContext<'_>,
    emit: bool,
) -> Result<u64, Error> {
    read_records(reader, ctx.input, |record| {
        let feed = Feed::new().durability(ctx.durability);
        let receipt = match record {
            InputRecord::Json(value) => {
                let RecordData { data, tags, source } = record_data(value, ctx.tags, ctx.source)?;
                if ctx.stop.is_some_and(|stop| stop.load(Ordering::Acquire)) {
                    return Ok(());
                }
                if !data.is_object() {
                    return Err(Error::new(ErrorKind::Usage)
                        .with_message("data must be object")
                        .with_hint("Put message contents in an object."));
                }
                let feed = feed.tags(tags);
                let feed = match source {
                    Some(source) => feed.source(source),
                    None => feed,
                };
                ctx.pool_handle.feed(&data, feed)?
            }
            record => {
                let payload = record_payload(record, ctx.tags, ctx.source)?;
                if ctx.stop.is_some_and(|stop| stop.load(Ordering::Acquire)) {
                    return Ok(());
                }
                ctx.pool_handle.feed(FeedInput::Lite3(&payload), feed)?
            }
        };
        if emit {
            emit_receipt(receipt, ctx.output_mode, ctx.color_mode)?;
        }
        Ok(())
    })
}

pub(crate) fn ingest_from_stdin_remote(
    reader: impl Read,
    ctx: RemoteFeedIngestContext<'_>,
    emit_receipt: bool,
) -> Result<u64, Error> {
    let options = IngestOptions {
        tags: ctx.tags,
        source: ctx.source,
        input: ctx.input,
        output: ctx.output_mode,
        color: ctx.color_mode,
        emit: emit_receipt,
        stop: ctx.stop,
    };
    let feed = Feed::new().durability(ctx.durability);
    ingest_with_append(reader, options, |payload| {
        ctx.remote_pool
            .feed(FeedInput::Lite3(payload), feed.clone())
    })
}

pub(crate) fn ingest_from_stdin_udp(
    reader: impl Read,
    pool: &plasmite::api::UdpPool,
    tags: &[String],
    source: Option<&str>,
    input: InputFormat,
    stop: Option<&AtomicBool>,
) -> Result<u64, Error> {
    read_records(reader, input, |record| {
        let payload = record_payload(record, tags, source)?;
        if stop.is_some_and(|stop| stop.load(Ordering::Acquire)) {
            return Ok(());
        }
        pool.feed(FeedInput::Lite3(&payload), Feed::new())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn local_typed_feed_matches_legacy_bytes_and_cli_receipts() {
        let mut data = json!({
            "z": [1, -0.0, i64::MIN, i64::MAX, "é\n\u{0000}"],
            "a": {"nested": "x".repeat(16 * 1024), "empty": {}}
        });
        // Object keys cannot contain NUL, but JSON strings can.
        for options in [
            plasmite::api::PoolOptions::new(1024 * 1024),
            plasmite::api::PoolOptions::new(1024 * 1024).with_plaintext(),
        ] {
            let path = tempfile::tempdir().unwrap();
            let mut pool = Pool::create(path.path().join("events"), options).unwrap();
            for tags in [vec![], vec!["plain tag".into(), "🐍".into()]] {
                let expected =
                    record_payload(InputRecord::Json(data.clone()), &tags, None).unwrap();
                let receipt = pool.feed(&data, Feed::new().tags(tags)).unwrap();
                if pool.stores_plaintext() {
                    // Text pools export Lite3 from the stored canonical JSON.
                    let stored = pool
                        .fetch(plasmite::api::Read::last(1))
                        .unwrap()
                        .next_message()
                        .unwrap()
                        .unwrap();
                    assert_eq!(receipt.to_lite3().unwrap(), stored.to_lite3().unwrap());
                } else {
                    assert_eq!(receipt.to_lite3().unwrap(), expected);
                }
                let original = message_from_lite3(receipt.seq, receipt.time, &expected).unwrap();
                assert_eq!(
                    receipt.to_cli_json().unwrap(),
                    serde_json::to_vec(&original).unwrap()
                );
                data["z"][0] = json!(3);
            }
        }
    }

    #[test]
    fn only_full_output_shape_is_reserved_and_validated() {
        let message = json!({"seq": 7, "time": "2026-10-14T00:00:00Z",
            "meta": {"tags": ["source"]}, "data": {"x": 1}});
        for time in [
            "2026-10-14T00:00:00Z",
            "2026-10-14T05:30:00+05:30",
            "2026-10-14t00:00:00.123456789012z",
            "2016-12-31T23:59:60Z",
        ] {
            let mut value = message.clone();
            value["time"] = json!(time);
            assert!(
                record_payload(InputRecord::Json(value), &[], None).is_ok(),
                "{time}"
            );
        }
        assert!(
            record_payload(InputRecord::Json(message.clone()), &["outer".into()], None).is_err()
        );
        for (field, invalid) in [
            ("seq", Value::Null),
            ("seq", json!(0)),
            ("seq", json!(-1)),
            ("seq", json!(1.5)),
            ("time", Value::Null),
            ("time", json!("bad")),
            ("time", json!("2026-10-14X00:00:00Z")),
            ("time", json!("2026-10-14T00:00:00")),
            ("meta", json!({"tags": null})),
            ("meta", json!({"tags": [1]})),
            ("data", json!([])),
            ("data", Value::Null),
        ] {
            let mut value = message.clone();
            value[field] = invalid;
            assert!(
                record_payload(InputRecord::Json(value), &[], None).is_err(),
                "{field}"
            );
        }
        for value in [
            json!({"data": {}}),
            json!({"seq": null, "data": {}}),
            json!({"time": "bad", "data": {}}),
            json!({"seq": 7, "time": "bad", "meta": {}, "data": {}}),
        ] {
            assert!(!is_message_shape(&value));
            assert!(record_payload(InputRecord::Json(value), &[], None).is_ok());
        }
    }

    #[test]
    fn forwarding_ignores_other_metadata() {
        let input = json!({"seq":7,"time":"2026-10-14T00:00:00Z",
            "meta":{"tags":["keep"],"sender":"old","custom":true},"data":{"value":1}});
        let bytes = record_payload(InputRecord::Json(input), &[], None).unwrap();
        let message = Message::from_lite3(1, 1, &bytes).unwrap();
        assert_eq!(message.tags().unwrap(), ["keep"]);
        assert_eq!(message.data().unwrap(), &json!({"value":1}));
        assert_eq!(message.sender(), None);
    }

    #[test]
    fn stopped_session_does_not_append_buffered_messages() {
        let stop = AtomicBool::new(true);
        let options = IngestOptions {
            tags: &[],
            source: None,
            input: InputFormat::Auto,
            output: OutputMode::Json,
            color: ColorMode::Never,
            emit: false,
            stop: Some(&stop),
        };
        ingest_with_append(&b"{\"data\":{}}\n{\"data\":{}}"[..], options, |_| {
            unreachable!("stopped sender appended");
        })
        .unwrap();
    }
}
