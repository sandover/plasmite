//! Append complete CLI messages through the same local and remote API paths.

use super::message_stream::{InputFormat, InputRecord, read_records};
use super::output::OutputMode;
use plasmite::api::internal::LocalPoolTransport;
use plasmite::api::{Durability, Error, ErrorKind, Feed, FeedReceipt, Pool, RemotePool};
use plasmite::view::MessageView;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};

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
    #[serde(default)]
    types: BTreeMap<String, String>,
}

// Reserve only the canonical output envelope. Partial envelopes and objects
// with application fields remain ordinary data, even when they contain `data`.
pub(super) fn is_message_shape(value: &Value) -> bool {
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
    types: BTreeMap<String, String>,
}

fn forwarded_tags(tags: &[String]) -> Result<(), Error> {
    if tags.is_empty() {
        return Ok(());
    }
    Err(Error::new(ErrorKind::Usage)
        .with_message("complete messages supply their own tags")
        .with_hint("Remove --tag to preserve the message's original tags."))
}

fn record_data(value: Value, tags: &[String], source: Option<&str>) -> Result<RecordData, Error> {
    if !is_message_shape(&value) {
        return Ok(RecordData {
            data: value,
            tags: tags.to_vec(),
            source: source.map(str::to_owned),
            types: BTreeMap::new(),
        });
    }
    forwarded_tags(tags)?;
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
        types: message.meta.types,
    })
}

fn prepare_record(
    record: InputRecord,
    tags: &[String],
    source: Option<&str>,
) -> Result<MessageView, Error> {
    match record {
        InputRecord::Forwarded(view) => {
            forwarded_tags(tags)?;
            Ok(view)
        }
        InputRecord::Json(value) => {
            let RecordData {
                data,
                tags,
                source,
                types,
            } = record_data(value, tags, source)?;
            if !data.is_object() {
                return Err(Error::new(ErrorKind::Usage)
                    .with_message("data must be object")
                    .with_hint("Put message contents in an object."));
            }
            MessageView::from_typed_json(&data, tags, source, types)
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
    pub(crate) output_mode: OutputMode,
    pub(crate) color_mode: crate::ColorMode,
    pub(crate) input: InputFormat,
    pub(crate) stop: Option<&'a AtomicBool>,
}

pub(crate) struct RemoteFeedIngestContext<'a> {
    pub(crate) tags: &'a [String],
    pub(crate) source: Option<&'a str>,
    pub(crate) durability: Durability,
    pub(crate) remote_pool: &'a RemotePool,
    pub(crate) output_mode: OutputMode,
    pub(crate) color_mode: crate::ColorMode,
    pub(crate) input: InputFormat,
    pub(crate) stop: Option<&'a AtomicBool>,
}

#[derive(Copy, Clone)]
struct IngestOptions<'a> {
    tags: &'a [String],
    source: Option<&'a str>,
    input: InputFormat,
    output: OutputMode,
    color: crate::ColorMode,
    emit: bool,
    stop: Option<&'a AtomicBool>,
}

fn ingest_with_append(
    reader: impl Read,
    options: IngestOptions<'_>,
    mut append: impl FnMut(&MessageView) -> Result<FeedReceipt, Error>,
) -> Result<u64, Error> {
    let count = read_records(reader, options.input, |record| {
        let view = prepare_record(record, options.tags, options.source)?;
        if options
            .stop
            .is_some_and(|stop| stop.load(Ordering::Acquire))
        {
            return Ok(());
        }
        let receipt = append(&view)?;
        if options.emit {
            emit_receipt_fields(
                receipt.seq,
                &receipt.time_rfc3339(),
                options.output,
                options.color,
            )?;
        }
        Ok(())
    })?;
    Ok(count)
}

fn emit_receipt_fields(
    seq: u64,
    time: &str,
    output: OutputMode,
    color: crate::ColorMode,
) -> Result<(), Error> {
    if output == OutputMode::Json {
        let line = format!("{{\"seq\":{seq},\"time\":\"{time}\"}}\n");
        return super::output::write_stdout(line.as_bytes());
    }
    super::output_support::emit_message(
        serde_json::json!({"seq": seq, "time": time}),
        output,
        color,
    )
}

pub(crate) fn ingest_from_stdin(
    reader: impl Read,
    ctx: FeedIngestContext<'_>,
    emit: bool,
) -> Result<u64, Error> {
    ingest_with_append(
        reader,
        IngestOptions {
            tags: ctx.tags,
            source: ctx.source,
            input: ctx.input,
            output: ctx.output_mode,
            color: ctx.color_mode,
            emit,
            stop: ctx.stop,
        },
        |view| {
            let stored = ctx.pool_handle.feed_received_view(
                view,
                Feed::new().durability(ctx.durability),
                None,
            )?;
            Ok(FeedReceipt {
                seq: stored.seq,
                time: stored.time,
            })
        },
    )
}

pub(crate) fn ingest_text_batches(
    ring_bytes: u64,
    tags: Vec<String>,
    source: Option<String>,
    input: InputFormat,
    output: OutputMode,
    color: crate::ColorMode,
    mut append: impl FnMut(&[MessageView]) -> Result<Vec<FeedReceipt>, Error>,
) -> Result<(), Error> {
    const MAX_RECORDS: usize = 32;
    let max_bytes = ring_bytes.min(64 * 1024) as usize;
    let (send, receive) = mpsc::sync_channel(MAX_RECORDS);
    let (received_large, wait_for_large) = mpsc::channel();

    // Stdin can remain open after a failure. The command can finish without
    // waiting for the producer, and dropping the receiver releases a blocked send.
    std::thread::Builder::new()
        .name("plasmite-feed-input".into())
        .spawn(move || {
            let result = read_records(std::io::stdin(), input, |record| {
                let view = prepare_record(record, &tags, source.as_deref())?;
                let width = view.text_feed_upper_width();
                let ended = || Error::new(ErrorKind::Io).with_message("feed ended");
                send.send(Ok((view, width))).map_err(|_| ended())?;
                // Let the consumer take a large record before preparing another.
                // The queue can fill one batch of small records without a timer.
                if width > max_bytes {
                    wait_for_large.recv().map_err(|_| ended())?;
                }
                Ok(())
            });
            if let Err(error) = result {
                let _ = send.send(Err(error));
            }
        })
        .map_err(|error| {
            Error::new(ErrorKind::Io)
                .with_message("could not start feed input reader")
                .with_source(error)
        })?;

    let mut batch = Vec::new();
    let mut bytes = 0usize;
    loop {
        // Wait for the first message, then collect only what the producer
        // already prepared. A caller can wait for a receipt before sending more.
        let next = if batch.is_empty() {
            receive.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            receive.try_recv()
        };
        let (view, width) = match next {
            Ok(Ok(record)) => record,
            Ok(Err(error)) => {
                emit_text_batch(&mut append, &mut batch, output, color)?;
                return Err(error);
            }
            Err(TryRecvError::Empty) => {
                emit_text_batch(&mut append, &mut batch, output, color)?;
                bytes = 0;
                continue;
            }
            Err(TryRecvError::Disconnected) => {
                return emit_text_batch(&mut append, &mut batch, output, color);
            }
        };
        if width > max_bytes {
            let _ = received_large.send(());
        }
        if !batch.is_empty() && bytes.saturating_add(width) > max_bytes {
            emit_text_batch(&mut append, &mut batch, output, color)?;
            bytes = 0;
        }
        batch.push(view);
        bytes = bytes.saturating_add(width);
        if batch.len() == MAX_RECORDS || bytes >= max_bytes {
            emit_text_batch(&mut append, &mut batch, output, color)?;
            bytes = 0;
        }
    }
}

fn emit_text_batch(
    append: &mut impl FnMut(&[MessageView]) -> Result<Vec<FeedReceipt>, Error>,
    batch: &mut Vec<MessageView>,
    output: OutputMode,
    color: crate::ColorMode,
) -> Result<(), Error> {
    if batch.is_empty() {
        return Ok(());
    }
    let result = write_text_batch(append, batch, output, color);
    batch.clear();
    result
}

fn write_text_batch(
    append: &mut impl FnMut(&[MessageView]) -> Result<Vec<FeedReceipt>, Error>,
    batch: &[MessageView],
    output: OutputMode,
    color: crate::ColorMode,
) -> Result<(), Error> {
    let receipts = match append(batch) {
        Ok(receipts) => receipts,
        Err(error) if error.is_request_body_too_large() && batch.len() > 1 => {
            let (first, rest) = batch.split_at(batch.len() / 2);
            write_text_batch(append, first, output, color)?;
            return write_text_batch(append, rest, output, color);
        }
        Err(error) => return Err(error),
    };
    if output != OutputMode::Json {
        for receipt in receipts {
            emit_receipt_fields(receipt.seq, &receipt.time_rfc3339(), output, color)?;
        }
        return Ok(());
    }
    let mut out = String::new();
    use std::fmt::Write as _;
    for receipt in receipts {
        writeln!(
            out,
            r#"{{"seq":{},"time":"{}"}}"#,
            receipt.seq,
            receipt.time_rfc3339()
        )
        .expect("writing to a String");
    }
    super::output::write_stdout(out.as_bytes())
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
    ingest_with_append(reader, options, |view| {
        ctx.remote_pool.feed_view_receipt(view, ctx.durability)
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
        let view = prepare_record(record, tags, source)?;
        if stop.is_some_and(|stop| stop.load(Ordering::Acquire)) {
            return Ok(());
        }
        pool.feed_prepared(&view, Durability::Fast)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
                prepare_record(InputRecord::Json(value), &[], None).is_ok(),
                "{time}"
            );
        }
        assert!(
            prepare_record(InputRecord::Json(message.clone()), &["outer".into()], None).is_err()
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
                prepare_record(InputRecord::Json(value), &[], None).is_err(),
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
            assert!(prepare_record(InputRecord::Json(value), &[], None).is_ok());
        }
    }

    #[test]
    fn forwarding_ignores_other_metadata() {
        let input = json!({"seq":7,"time":"2026-10-14T00:00:00Z",
            "meta":{"tags":["keep"],"sender":"old","custom":true},"data":{"value":1}});
        let message = prepare_record(InputRecord::Json(input), &[], None).unwrap();
        let wire: Value = serde_json::from_slice(&message.to_json().unwrap()).unwrap();
        assert_eq!(wire["meta"]["tags"], json!(["keep"]));
        assert_eq!(
            message.data().decode::<Value>().unwrap(),
            json!({"value":1})
        );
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
            color: crate::ColorMode::Never,
            emit: false,
            stop: Some(&stop),
        };
        ingest_with_append(&b"{\"data\":{}}\n{\"data\":{}}"[..], options, |_| {
            unreachable!("stopped sender appended");
        })
        .unwrap();
    }
}
