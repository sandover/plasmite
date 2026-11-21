//! Translate the text pool's message body at the shared message boundary.

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::{MessageView, ValueRef, ser::copy_serialized};
use crate::core::error::{Error, ErrorKind};
use crate::core::lite3::{JsonValue, ParsedJson, builder::Builder, sys};

const BASE64: &str = "bytes/base64";

fn corrupt() -> Error {
    Error::new(ErrorKind::Corrupt).with_message("invalid text message body")
}

#[derive(Serialize)]
struct Metadata<'a> {
    tags: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sender: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    types: BTreeMap<String, &'static str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBody<'a> {
    #[serde(borrow)]
    data: &'a RawValue,
    meta: StoredMetadata,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMetadata {
    tags: Vec<String>,
    sender: Option<String>,
    #[serde(default)]
    types: BTreeMap<String, String>,
}

impl MessageView {
    /// Encode the text pool's checked message body. The record holds sequence and time.
    #[doc(hidden)]
    pub fn encode_text_body(&self) -> Result<Vec<u8>, Error> {
        let tags = self.root().get("meta")?.ok_or_else(corrupt)?;
        let tags = tags.get("tags")?.ok_or_else(corrupt)?;
        let tags = tags
            .iter()?
            .map(|entry| entry?.1.text().ok_or_else(corrupt))
            .collect::<Result<_, _>>()?;
        let mut types = BTreeMap::new();
        if !self.json_native_safe() {
            collect_types(self.data(), &mut String::from("/data"), &mut types)?;
        }
        let mut body = Vec::with_capacity(self.bytes().len());
        body.extend_from_slice(br#"{"meta":"#);
        serde_json::to_writer(
            &mut body,
            &Metadata {
                tags,
                sender: self.sender(),
                types,
            },
        )
        .map_err(|_| corrupt())?;
        body.extend_from_slice(br#","data":"#);
        // The view proved this subtree before publication. Store the same
        // canonical JSON used by the output path, including exact numbers.
        let data = unsafe { JsonValue::from_validated(self.doc(), self.data().offset) };
        data.write_json(&mut body).map_err(|_| corrupt())?;
        body.push(b'}');
        Ok(body)
    }

    /// Restore checked text into the current message representation.
    #[doc(hidden)]
    pub fn decode_text_body(input: &[u8], seq: u64, time: u64) -> Result<Self, Error> {
        let (mut meta, data) = text_parts(input)?;
        let tags: Vec<_> = meta.tags.iter().map(String::as_str).collect();
        let view = ParsedJson::parse_view(data)
            .and_then(|parsed| {
                parsed.encode_message_view_with_sender(&tags, meta.sender.as_deref())
            })
            .map_err(|_| corrupt())?;
        if meta.types.is_empty() {
            return Ok(view.with_identity(seq, time, 0));
        }

        let mut builder = Builder::new_with_sender(&tags, meta.sender.as_deref())?;
        copy_typed(
            &mut builder,
            0,
            Some("data"),
            view.data(),
            &mut String::from("/data"),
            &mut meta.types,
            1,
        )?;
        if !meta.types.is_empty() {
            return Err(corrupt());
        }
        Ok(builder.finish()?.with_identity(seq, time, 0))
    }
}

/// Render a stored text record through the same envelope formatter used for
/// binary pools. Byte markers take the full decoder so bad pointers can't
/// disappear from the output without being checked.
pub(crate) fn text_frame_json(
    frame: &crate::core::cursor::FrameRef,
    required: &[String],
    cli_order: bool,
) -> Result<Option<Vec<u8>>, Error> {
    let (meta, data) = text_parts(&frame.payload)?;
    let tags: Vec<_> = meta.tags.iter().map(String::as_str).collect();
    if !meta.types.is_empty() {
        let view = MessageView::decode_text_body(&frame.payload, frame.seq, frame.time)?;
        if !required.iter().all(|tag| tags.contains(&tag.as_str())) {
            return Ok(None);
        }
        let data = unsafe { JsonValue::from_validated(view.doc(), view.data().offset) };
        return crate::interface_wire::MessageWire::new(
            frame.seq,
            crate::api::format_ts(frame.time)?,
            tags,
            (),
        )
        .with_sender(meta.sender)
        .write_json_envelope(frame.payload.len(), cli_order, |output| {
            data.write_json(output)
        })
        .map(Some)
        .map_err(|_| corrupt());
    }
    let parsed = ParsedJson::parse_view(data).map_err(|_| corrupt())?;
    let value = parsed.value();
    value.check_text_data(1)?;
    if !required.iter().all(|tag| tags.contains(&tag.as_str())) {
        return Ok(None);
    }
    crate::interface_wire::MessageWire::new(frame.seq, crate::api::format_ts(frame.time)?, tags, ())
        .with_sender(meta.sender)
        .write_json_envelope(frame.payload.len(), cli_order, |output| {
            if frame.flags & crate::core::cursor::CANONICAL_TEXT == 0 {
                return value.write_json(output);
            }
            output.extend_from_slice(data);
            Ok(())
        })
        .map(Some)
        .map_err(|_| corrupt())
}

fn text_parts(input: &[u8]) -> Result<(StoredMetadata, &[u8]), Error> {
    // The writer puts the short metadata first. Stop after that JSON value
    // and hand the data bytes straight to the checked parser. A generic
    // envelope parse would scan the data first just to borrow its span.
    if let Some(rest) = input.strip_prefix(br#"{"meta":"#) {
        let mut metadata = serde_json::Deserializer::from_slice(rest).into_iter();
        let meta = metadata
            .next()
            .ok_or_else(corrupt)?
            .map_err(|_| corrupt())?;
        if let Some(data) = rest[metadata.byte_offset()..]
            .strip_prefix(br#","data":"#)
            .and_then(|data| data.strip_suffix(b"}"))
        {
            return Ok((meta, data));
        }
    }

    let StoredBody { data, meta } = serde_json::from_slice(input).map_err(|_| corrupt())?;
    Ok((meta, data.get().as_bytes()))
}

fn append_segment(path: &mut String, key: Option<&str>, index: usize) {
    use std::fmt::Write;
    path.push('/');
    match key {
        Some(key) => {
            for ch in key.chars() {
                match ch {
                    '~' => path.push_str("~0"),
                    '/' => path.push_str("~1"),
                    _ => path.push(ch),
                }
            }
        }
        None => write!(path, "{index}").expect("write to String"),
    }
}

fn collect_types(
    value: ValueRef<'_>,
    path: &mut String,
    types: &mut BTreeMap<String, &'static str>,
) -> Result<(), Error> {
    match value.kind() {
        sys::LITE3_TYPE_BYTES => {
            types.insert(path.clone(), BASE64);
        }
        sys::LITE3_TYPE_ARRAY | sys::LITE3_TYPE_OBJECT => {
            let len = path.len();
            for (index, entry) in value.iter()?.enumerate() {
                let (key, child) = entry?;
                append_segment(path, key, index);
                collect_types(child, path, types)?;
                path.truncate(len);
            }
        }
        _ => {}
    }
    Ok(())
}

fn copy_typed(
    builder: &mut Builder,
    parent: usize,
    key: Option<&str>,
    value: ValueRef<'_>,
    path: &mut String,
    types: &mut BTreeMap<String, String>,
    depth: usize,
) -> Result<(), Error> {
    if let Some(kind) = types.remove(path.as_str()) {
        if kind != BASE64 {
            return Err(corrupt());
        }
        let bytes = STANDARD
            .decode(value.text().ok_or_else(corrupt)?)
            .map_err(|_| corrupt())?;
        builder.put(
            parent,
            key,
            sys::ValueView {
                kind: sys::LITE3_TYPE_BYTES,
                text: bytes.as_ptr().cast(),
                text_len: bytes.len(),
                ..Default::default()
            },
        )?;
    } else if matches!(value.kind(), sys::LITE3_TYPE_ARRAY | sys::LITE3_TYPE_OBJECT) {
        let parent = builder.container(parent, key, value.kind() == sys::LITE3_TYPE_ARRAY)?;
        let len = path.len();
        for (index, entry) in value.iter()?.enumerate() {
            let (key, child) = entry?;
            append_segment(path, key, index);
            copy_typed(builder, parent, key, child, path, types, depth + 1)?;
            path.truncate(len);
        }
    } else {
        copy_serialized(builder, parent, key, &value, depth)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trip_keeps_sender_precision_and_native_bytes() {
        let input = br#"{"meta":{"tags":["handoff"],"sender":"reader","types":{"/data/a~1~0/0":"bytes/base64"}},"data":{"a/~":["AP8=","AP8="],"n":9223372036854775807,"zero":-0.0}}"#;
        let first = MessageView::decode_text_body(input, u64::MAX, 4).unwrap();
        let encoded = first.encode_text_body().unwrap();
        let second = MessageView::decode_text_body(&encoded, u64::MAX, 4).unwrap();
        let array = second.data().get("a/~").unwrap().unwrap();
        assert_eq!(
            array.index(0).unwrap().unwrap().kind(),
            sys::LITE3_TYPE_BYTES
        );
        assert_eq!(array.index(1).unwrap().unwrap().text(), Some("AP8="));
        assert_eq!(
            second.data().get("n").unwrap().unwrap().integer(),
            Some(i64::MAX)
        );
        assert_eq!(
            second
                .data()
                .get("zero")
                .unwrap()
                .unwrap()
                .real()
                .unwrap()
                .to_bits(),
            (-0.0f64).to_bits()
        );
        assert_eq!(second.sender(), Some("reader"));
        assert_eq!(second.seq, u64::MAX);
        assert_eq!(second.time, 4);
        assert_eq!(second.encode_text_body().unwrap(), encoded);
    }

    #[test]
    fn text_decode_rejects_wrong_shapes_and_invalid_byte_markers() {
        assert!(MessageView::decode_text_body(br#"{"data":{},"meta":{"tags":[]}}"#, 1, 1).is_ok());
        for input in [
            r#"{"meta":{"tags":[]},"data":42}"#,
            r#"{"meta":{"tags":[]},"data":{},"other":true}"#,
            r#"{"meta":{"tags":[]},"data":{"n":9223372036854775808}}"#,
            r#"{"meta":{"tags":[],"types":{"/data/a":"bytes/base64"}},"data":{"a":"AB=="}}"#,
            r#"{"meta":{"tags":[],"types":{"/data/absent":"bytes/base64"}},"data":{}}"#,
        ] {
            assert!(
                MessageView::decode_text_body(input.as_bytes(), 1, 1).is_err(),
                "{input}"
            );
        }
    }
}
