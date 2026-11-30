//! Translate the text pool's message body at the shared message boundary.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::{MessageView, ValueRef, ser::copy_serialized};
use crate::core::error::{Error, ErrorKind};
use crate::core::lite3::{JsonValue, ParsedJson, builder::Builder, sys};

const BASE64: &str = "bytes/base64";
pub(crate) const CANONICAL_TEXT: u32 = 1 << 30;

fn corrupt() -> Error {
    Error::new(ErrorKind::Corrupt).with_message("invalid text message body")
}

#[derive(Serialize)]
struct Metadata<'a> {
    tags: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sender: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
    #[serde(
        serialize_with = "serialize_byte_types",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    types: ByteFields<'a>,
}

type ByteFields<'a> = BTreeMap<String, &'a [u8]>;

fn serialize_byte_types<S: serde::Serializer>(
    fields: &ByteFields<'_>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(fields.keys().map(|path| (path, BASE64)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBody<'a> {
    #[serde(borrow)]
    data: &'a RawValue,
    meta: StoredMetadata,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredMetadata {
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    types: BTreeMap<String, String>,
}

pub(super) struct TextSnapshot {
    pub(super) body: Vec<u8>,
    pub(super) json_data: Range<usize>,
    pub(super) native_json: bool,
    pub(super) v8_safe: bool,
    pub(super) parsed: ParsedJson,
    pub(super) meta: usize,
    pub(super) types: usize,
    pub(super) native_bytes: HashMap<usize, Vec<u8>>,
    lite3: OnceLock<Result<MessageView, Box<Error>>>,
}

pub(super) fn find(node: usize, key: &str) -> Option<usize> {
    let offset = unsafe { sys::plasmite_json_find(node, key.as_ptr().cast(), key.len()) };
    (offset != 0).then_some(offset)
}

fn parse_text_body(body: &[u8]) -> Result<(ParsedJson, usize, usize, bool), Error> {
    let parsed = ParsedJson::parse_view(body).map_err(|_| corrupt())?;
    if parsed.node_bytes() > u32::MAX as usize {
        return Err(corrupt());
    }
    let root = parsed.root();
    if unsafe { sys::plasmite_json_count(root) } != 2 {
        return Err(corrupt());
    }
    let data = find(root, "data").ok_or_else(corrupt)?;
    let v8_safe = parsed.value().child(data).check_text_data()?;
    let meta_offset = find(root, "meta").ok_or_else(corrupt)?;
    Ok((parsed, data, meta_offset, v8_safe))
}

fn visit_byte_fields(
    parsed: &ParsedJson,
    data: usize,
    types: &BTreeMap<String, String>,
    mut visit: impl FnMut(&str, usize, &[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    for (path, kind) in types {
        if kind != BASE64 {
            return Err(corrupt());
        }
        let mut offset = data;
        for segment in path.strip_prefix("/data/").ok_or_else(corrupt)?.split('/') {
            match parsed.value().child(offset).kind() {
                sys::LITE3_TYPE_ARRAY => {
                    if segment.is_empty()
                        || (segment.len() > 1 && segment.starts_with('0'))
                        || !segment.bytes().all(|byte| byte.is_ascii_digit())
                    {
                        return Err(corrupt());
                    }
                    let index = segment.parse().map_err(|_| corrupt())?;
                    offset = unsafe { sys::plasmite_json_index(offset, index) };
                    if offset == 0 {
                        return Err(corrupt());
                    }
                }
                sys::LITE3_TYPE_OBJECT if !segment.contains('~') => {
                    offset = find(offset, segment).ok_or_else(corrupt)?;
                }
                sys::LITE3_TYPE_OBJECT => {
                    let key = segment.replace("~1", "/").replace("~0", "~");
                    let mut canonical = String::new();
                    append_segment(&mut canonical, Some(&key), 0);
                    if canonical[1..] != *segment {
                        return Err(corrupt());
                    }
                    offset = find(offset, &key).ok_or_else(corrupt)?;
                }
                _ => return Err(corrupt()),
            }
        }
        let node = parsed.value().child(offset).view();
        if node.kind != sys::LITE3_TYPE_STRING {
            return Err(corrupt());
        }
        // The checked parser owns this string for the duration of the visit.
        let base64 = unsafe { std::slice::from_raw_parts(node.text.cast(), node.text_len) };
        visit(path, offset, base64)?;
    }
    Ok(())
}

impl TextSnapshot {
    fn new(body: Vec<u8>, source_bytes: Option<&ByteFields<'_>>) -> Result<Self, Error> {
        let (meta, json) = text_parts(&body)?;
        let json_start = json.as_ptr() as usize - body.as_ptr() as usize;
        let json_data = json_start..json_start + json.len();
        let (parsed, data, meta_offset, v8_safe) = parse_text_body(&body)?;
        let mut native_bytes = HashMap::new();
        visit_byte_fields(&parsed, data, &meta.types, |path, offset, encoded| {
            let bytes = if let Some(source_bytes) = source_bytes {
                // The producer just serialized these checked native bytes. The
                // stored-record reader still decodes and checks the Base64.
                let source = source_bytes.get(path).ok_or_else(corrupt)?;
                let mut bytes = Vec::new();
                bytes.try_reserve_exact(source.len()).map_err(|err| {
                    Error::new(ErrorKind::Internal)
                        .with_message("could not allocate decoded byte field")
                        .with_source(err)
                })?;
                bytes.extend_from_slice(source);
                bytes
            } else {
                crate::core::lite3::text_base64::decode(encoded)?
            };
            native_bytes.insert(offset, bytes);
            Ok(())
        })?;
        let types = find(meta_offset, "types").unwrap_or_default();
        // Runtime JSON parsing saves the per-node crossing on structured objects.
        // Walking already checked nodes is faster for tiny objects and text-heavy
        // payloads because the runtime otherwise scans the large string again.
        let nodes = unsafe { sys::plasmite_json_subtree_nodes(data) };
        let native_json =
            native_bytes.is_empty() && nodes >= 32 && json_data.len() <= nodes.saturating_mul(32);
        Ok(Self {
            body,
            json_data,
            native_json,
            v8_safe: native_bytes.is_empty() && v8_safe,
            parsed,
            meta: meta_offset,
            types,
            native_bytes,
            lite3: OnceLock::new(),
        })
    }

    pub(super) fn lite3_view(&self, view: &MessageView) -> Result<&MessageView, Error> {
        self.lite3
            .get_or_init(|| {
                let tags = view.tags().map_err(Box::new)?;
                if self.native_bytes.is_empty() {
                    let mut builder =
                        Builder::new_with_metadata(&tags, view.sender(), view.source())?;
                    builder.data = builder.container(0, Some("data"), false)?;
                    builder.copy_parsed(self.parsed.root() + view.data().offset)?;
                    // The parsed snapshot and builder checked the complete data.
                    return unsafe { builder.finish_proven() }.map_err(Box::new);
                }
                let mut builder = Builder::new_with_metadata(&tags, view.sender(), view.source())?;
                copy_serialized(&mut builder, 0, Some("data"), &view.data(), 1)?;
                builder.finish().map_err(Box::new)
            })
            .as_ref()
            .map_err(|err| (**err).clone())
    }
}

fn text_input_error(error: Error) -> Error {
    Error::new(ErrorKind::Usage).with_message(error.message().unwrap_or("invalid message body"))
}

impl MessageView {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_text_line(
        mut line: Vec<u8>,
        seq: u64,
        time: u64,
        flags: u32,
    ) -> Result<Self, Error> {
        let body = stored_line_body(&line).ok_or_else(corrupt)?;
        let body_len = body.len() + 1;
        let body_start = line.len() - body.len();
        line.copy_within(body_start.., 1);
        line[0] = b'{';
        line.truncate(body_len);
        Self::from_text_body(line, seq, time, flags)
    }

    pub(crate) fn from_text_body(
        body: Vec<u8>,
        seq: u64,
        time: u64,
        flags: u32,
    ) -> Result<Self, Error> {
        Self::from_text_body_with_bytes(body, seq, time, flags, None)
    }

    fn from_text_body_with_bytes(
        body: Vec<u8>,
        seq: u64,
        time: u64,
        flags: u32,
        source_bytes: Option<&ByteFields<'_>>,
    ) -> Result<Self, Error> {
        let text = TextSnapshot::new(body, source_bytes)?;
        let json_native_safe = text.v8_safe;
        Ok(Self {
            snapshot: Arc::new(super::Snapshot {
                storage: super::Storage::Text(Box::new(text)),
                decoded_data: OnceLock::new(),
                duplicates: HashMap::new(),
                json_native_safe,
            }),
            seq,
            time,
            flags,
        })
    }

    pub(crate) fn text_body(&self) -> Option<&[u8]> {
        let text = self.text_snapshot()?;
        (self.flags & CANONICAL_TEXT != 0).then_some(&text.body)
    }

    #[doc(hidden)]
    pub fn prepare_text_feed(self) -> Result<Self, Error> {
        let checked = self.for_feed(None)?;
        if checked.text_body().is_some() {
            return Ok(checked);
        }
        checked.text_receipt()
    }

    #[doc(hidden)]
    pub fn forwarded_json_line(line: &[u8]) -> Result<Option<Self>, Error> {
        // Fast path for the compact output format. Other input still goes
        // through the normal envelope rules.
        if !line.starts_with(br#"{"seq":"#) || memchr::memchr2(b'\r', b'\n', line).is_some() {
            return Ok(None);
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Envelope<'a> {
            seq: u64,
            time: &'a str,
            meta: StoredMetadata,
            #[serde(borrow)]
            data: &'a RawValue,
        }
        let Ok(mut message) = serde_json::from_slice::<Envelope<'_>>(line) else {
            return Ok(None);
        };
        let canonical_time = message.time.as_bytes();
        if message.seq == 0
            || canonical_time.len() != 30
            || canonical_time[10] != b'T'
            || canonical_time[19] != b'.'
            || canonical_time[29] != b'Z'
            || time::OffsetDateTime::parse(
                message.time,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
        {
            return Ok(None);
        }
        let raw_data = message.data.get().as_bytes();
        crate::api::feed_numbers::check_feed_integers(raw_data)?;
        message.meta.sender = None;
        if let Some(source) = &message.meta.source {
            super::validate_source(source)?;
        }
        let mut body = Vec::with_capacity(line.len());
        body.extend_from_slice(br#"{"meta":"#);
        serde_json::to_writer(&mut body, &message.meta).map_err(|_| corrupt())?;
        body.extend_from_slice(br#","data":"#);
        body.extend_from_slice(raw_data);
        body.push(b'}');
        Self::from_text_body(body, 0, 0, CANONICAL_TEXT)
            .map(Some)
            .map_err(text_input_error)
    }

    #[doc(hidden)]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn text_feed_upper_width(&self) -> usize {
        // Reserve room for the longest possible identity and alignment padding.
        crate::core::text_pool::record_len_for_body(
            self.text_body().expect("prepared plaintext message"),
            u64::MAX,
            u64::MAX,
        )
        .unwrap_or(usize::MAX)
    }

    pub(crate) fn stored_json_data(&self) -> Option<&[u8]> {
        let text = self.text_snapshot()?;
        (self.flags & CANONICAL_TEXT != 0).then(|| &text.body[text.json_data.clone()])
    }

    pub(crate) fn native_json_data(&self, v8_safe: bool) -> Option<&[u8]> {
        let text = self.text_snapshot()?;
        if !text.native_json || v8_safe && !text.v8_safe {
            return None;
        }
        self.stored_json_data()
    }

    pub(crate) fn from_text_json(
        data: &[u8],
        tags: &[&str],
        source: Option<&str>,
    ) -> Result<Self, Error> {
        let data: &RawValue = serde_json::from_slice(data)
            .map_err(|error| Error::new(ErrorKind::Usage).with_source(error))?;
        Self::from_typed_json_bytes(
            data,
            tags.iter().map(|tag| (*tag).to_owned()).collect(),
            source.map(str::to_owned),
            None,
            BTreeMap::new(),
        )
    }

    #[doc(hidden)]
    pub fn from_typed_json(
        data: &serde_json::Value,
        tags: Vec<String>,
        source: Option<String>,
        types: BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        let data = serde_json::value::to_raw_value(data).map_err(|_| corrupt())?;
        Self::from_typed_json_bytes(&data, tags, source, None, types)
    }

    #[doc(hidden)]
    pub fn from_typed_json_bytes(
        data: &RawValue,
        tags: Vec<String>,
        source: Option<String>,
        sender: Option<String>,
        types: BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        let raw = data.get().as_bytes();
        crate::api::feed_numbers::check_feed_integers(raw)?;
        if let Some(source) = &source {
            super::validate_source(source)?;
        }
        let meta = StoredMetadata {
            tags,
            sender,
            source,
            types,
        };
        let mut body = Vec::with_capacity(raw.len() + 64);
        body.extend_from_slice(br#"{"meta":"#);
        serde_json::to_writer(&mut body, &meta).map_err(|_| corrupt())?;
        body.extend_from_slice(br#","data":"#);
        if memchr::memchr2(b'\r', b'\n', raw).is_some() {
            // JSON strings cannot contain literal line breaks. Keep each
            // other byte, including key order and explicit float spelling.
            body.extend(
                raw.iter()
                    .copied()
                    .filter(|&byte| byte != b'\r' && byte != b'\n'),
            );
        } else {
            body.extend_from_slice(raw);
        }
        body.push(b'}');
        Self::from_text_body(body, 0, 0, CANONICAL_TEXT).map_err(text_input_error)
    }

    pub(crate) fn json_byte_types(&self) -> Result<BTreeMap<String, String>, Error> {
        if let Some(text) = self.text_snapshot() {
            if text.native_bytes.is_empty() {
                return Ok(BTreeMap::new());
            }
            return text_parts(&text.body).map(|(meta, _)| meta.types);
        }
        let mut types = BTreeMap::new();
        if !self.json_native_safe() {
            collect_types(self.data(), &mut String::from("/data"), &mut types)?;
        }
        Ok(types
            .into_keys()
            .map(|path| (path, BASE64.into()))
            .collect())
    }

    pub(crate) fn from_text_value(
        data: &serde_json::Value,
        tags: &[&str],
        sender: Option<&str>,
        source: Option<&str>,
    ) -> Result<Self, Error> {
        let data = serde_json::value::to_raw_value(data).map_err(|_| corrupt())?;
        Self::from_typed_json_bytes(
            &data,
            tags.iter().map(|tag| (*tag).to_owned()).collect(),
            source.map(str::to_owned),
            sender.map(str::to_owned),
            BTreeMap::new(),
        )
    }

    pub(super) fn replace_text_metadata(
        &self,
        sender: Option<&str>,
        source: Option<&str>,
    ) -> Result<Self, Error> {
        let text = self.text_snapshot().expect("text view");
        let (mut meta, data) = text_parts(&text.body)?;
        if meta.sender.as_deref() == sender && meta.source.as_deref() == source {
            return Ok(self.clone());
        }
        meta.sender = sender.map(str::to_owned);
        meta.source = source.map(str::to_owned);
        let mut body = Vec::with_capacity(text.body.len());
        body.extend_from_slice(br#"{"meta":"#);
        serde_json::to_writer(&mut body, &meta).map_err(|_| corrupt())?;
        body.extend_from_slice(br#","data":"#);
        body.extend_from_slice(data);
        body.push(b'}');
        Self::from_text_body(body, self.seq, self.time, self.flags)
    }

    /// Encode the text pool's checked message body. The record holds sequence and time.
    pub(crate) fn encode_text_body(&self) -> Result<Vec<u8>, Error> {
        if let Some(body) = self.text_body() {
            return Ok(body.to_vec());
        }
        self.encode_text_body_and_bytes().map(|(body, _)| body)
    }

    pub(crate) fn text_receipt(&self) -> Result<Self, Error> {
        let (body, source_bytes) = self.encode_text_body_and_bytes()?;
        Self::from_text_body_with_bytes(body, 0, 0, CANONICAL_TEXT, Some(&source_bytes))
    }

    fn encode_text_body_and_bytes(&self) -> Result<(Vec<u8>, ByteFields<'_>), Error> {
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
        let mut body = Vec::with_capacity(self.retained_bytes());
        body.extend_from_slice(br#"{"meta":"#);
        let meta = Metadata {
            tags,
            sender: self.sender(),
            source: self.source(),
            types,
        };
        serde_json::to_writer(&mut body, &meta).map_err(|_| corrupt())?;
        body.extend_from_slice(br#","data":"#);
        // The view proved this subtree before publication. Store the same
        // canonical JSON used by the output path, including exact numbers.
        if let Some(text) = self.text_snapshot() {
            text.parsed
                .value()
                .child(text.parsed.root() + self.data().offset)
                .write_json(&mut body)
                .map_err(|_| corrupt())?;
        } else {
            let data = unsafe { JsonValue::from_validated(self.doc(), self.data().offset) };
            data.write_json(&mut body).map_err(|err| {
                Error::new(ErrorKind::Internal)
                    .with_message("could not encode plaintext message")
                    .with_source(err)
            })?;
        }
        body.push(b'}');
        Ok((body, meta.types))
    }
}

// Scan writer-formatted tags without allocating strings. Escape sequences and
// other metadata shapes go through the full parser.
#[cfg(not(target_arch = "wasm32"))]
fn literal_tag_miss<'a>(body: &'a [u8], required: &str) -> Option<&'a [u8]> {
    let mut rest = body.strip_prefix(br#""meta":{"tags":["#)?;
    if !rest.starts_with(b"]") {
        loop {
            let (tag, after) = literal_string(rest)?;
            if tag == required {
                return None;
            }
            rest = after;
            match rest.strip_prefix(b",") {
                Some(next) => rest = next,
                None => break,
            }
        }
    }
    rest = rest.strip_prefix(b"]")?;
    for prefix in [br#","sender":"#.as_slice(), br#","source":"#] {
        if let Some(value) = rest.strip_prefix(prefix) {
            (_, rest) = literal_string(value)?;
        }
    }
    rest.strip_prefix(br#"},"data":"#)?.strip_suffix(b"}")
}

#[cfg(not(target_arch = "wasm32"))]
fn literal_string(bytes: &[u8]) -> Option<(&str, &[u8])> {
    let bytes = bytes.strip_prefix(b"\"")?;
    let end = memchr::memchr2(b'"', b'\\', bytes)?;
    if bytes[end] != b'"' || bytes[..end].iter().any(|&byte| byte < 32) {
        return None;
    }
    let value = std::str::from_utf8(&bytes[..end]).ok()?;
    Some((value, &bytes[end + 1..]))
}

// The storage read has already checked the sequence and timestamp prefix.
#[cfg(not(target_arch = "wasm32"))]
fn stored_line_body(line: &[u8]) -> Option<&[u8]> {
    let time = &line[memchr::memchr(b',', line)? + 1..];
    Some(&time[memchr::memchr(b',', time)? + 1..])
}

/// Check the message and any byte markers before applying the tag filter.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn text_frame_matches(
    frame: &crate::core::cursor::FrameRef,
    required: &[String],
) -> Result<bool, Error> {
    let body = stored_line_body(&frame.payload).ok_or_else(corrupt)?;
    if let [tag] = required
        && let Some(data) = literal_tag_miss(body, tag)
    {
        let parsed = ParsedJson::parse_view(data).map_err(|_| corrupt())?;
        parsed.value().check_text_data()?;
        return Ok(false);
    }

    let envelope;
    let (meta, data) = match canonical_text_parts(body)? {
        Some(parts) => parts,
        None => {
            envelope = [b"{", body].concat();
            text_parts(&envelope)?
        }
    };
    let parsed = ParsedJson::parse_view(data).map_err(|_| corrupt())?;
    parsed.value().check_text_data()?;
    visit_byte_fields(&parsed, parsed.root(), &meta.types, |_, _, encoded| {
        crate::core::lite3::text_base64::validate(encoded)
    })?;

    Ok(required.iter().all(|tag| meta.tags.contains(tag)))
}

pub(super) fn text_parts(input: &[u8]) -> Result<(StoredMetadata, &[u8]), Error> {
    // The writer puts the short metadata first. Stop after that JSON value
    // and hand the data bytes straight to the checked parser. A generic
    // envelope parse would scan the data first just to borrow its span.
    if let Some(body) = input.strip_prefix(b"{")
        && let Some(parts) = canonical_text_parts(body)?
    {
        return Ok(parts);
    }

    let StoredBody { data, meta } = serde_json::from_slice(input).map_err(|_| corrupt())?;
    Ok((meta, data.get().as_bytes()))
}

fn canonical_text_parts(input: &[u8]) -> Result<Option<(StoredMetadata, &[u8])>, Error> {
    let Some(rest) = input.strip_prefix(br#""meta":"#) else {
        return Ok(None);
    };
    let mut metadata = serde_json::Deserializer::from_slice(rest).into_iter();
    let meta = metadata
        .next()
        .ok_or_else(corrupt)?
        .map_err(|_| corrupt())?;
    let data = rest[metadata.byte_offset()..]
        .strip_prefix(br#","data":"#)
        .and_then(|data| data.strip_suffix(b"}"));
    Ok(data.map(|data| (meta, data)))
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

fn collect_types<'a>(
    value: ValueRef<'a>,
    path: &mut String,
    types: &mut ByteFields<'a>,
) -> Result<(), Error> {
    match value.kind() {
        sys::LITE3_TYPE_BYTES => {
            types.insert(path.clone(), value.span().ok_or_else(corrupt)?);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrow_stored_data_only_when_the_runtime_parser_preserves_it() {
        let feed = |data: serde_json::Value| {
            let body = serde_json::to_vec(&serde_json::json!({"meta": {"tags": []}, "data": data}))
                .unwrap();
            MessageView::from_text_body(body, 1, 2, CANONICAL_TEXT).unwrap()
        };
        let small = feed(serde_json::json!({"ready": true}));
        assert_eq!(
            small.stored_json_data(),
            Some(br#"{"ready":true}"#.as_slice())
        );
        assert!(small.native_json_data(false).is_none());
        let values: Vec<_> = (0..50).collect();
        let dense = feed(serde_json::json!({"values": values}));
        assert_eq!(dense.native_json_data(true), dense.stored_json_data());
        let text = feed(serde_json::json!({"text": "x".repeat(16 * 1024), "values": values}));
        assert!(text.native_json_data(false).is_none());
        let exact = feed(serde_json::json!({"key": i64::MAX, "values": values}));
        assert_eq!(exact.native_json_data(false), exact.stored_json_data());
        assert!(exact.native_json_data(true).is_none());
        let labeled_body = serde_json::to_vec(&serde_json::json!({
            "meta": {"tags": [], "types": {"/data/payload": "bytes/base64"}},
            "data": {"payload": "AA==", "values": values},
        }))
        .unwrap();
        let labeled = MessageView::from_text_body(labeled_body, 1, 2, CANONICAL_TEXT).unwrap();
        assert!(labeled.native_json_data(false).is_none());
        assert!(labeled.stored_json_data().is_some());
    }

    #[test]
    fn text_round_trip_keeps_sender_precision_and_native_bytes() {
        let input = br#"{"meta":{"tags":["handoff"],"sender":"reader","types":{"/data/a~1~0/0":"bytes/base64"}},"data":{"a/~":["AP8=","AP8="],"n":9223372036854775807,"zero":-0.0}}"#;
        let first = MessageView::from_text_body(input.to_vec(), u64::MAX, 4, 0).unwrap();
        let encoded = first.encode_text_body().unwrap();
        let second = MessageView::from_text_body(encoded.clone(), u64::MAX, 4, 0).unwrap();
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
        let text = second.text_snapshot().unwrap();
        assert!(
            text.lite3.get().is_none(),
            "field reads and text export must stay text-backed"
        );
        let exported = second.to_lite3().unwrap();
        let raw = MessageView::from_bytes(exported, second.seq, second.time).unwrap();
        assert_eq!(
            raw.data()
                .get("a/~")
                .unwrap()
                .unwrap()
                .index(0)
                .unwrap()
                .unwrap()
                .span(),
            Some(&[0, 255][..])
        );
        assert_eq!(raw.sender(), Some("reader"));
        let stored = raw.encode_text_body().unwrap();
        let decoded = MessageView::from_text_body(stored.clone(), 0, 0, CANONICAL_TEXT).unwrap();
        let receipt = raw.text_receipt().unwrap();
        assert_eq!(receipt.text_body(), Some(stored.as_slice()));
        assert_eq!(receipt.to_lite3().unwrap(), decoded.to_lite3().unwrap());
        assert_eq!(exported.as_ptr(), second.to_lite3().unwrap().as_ptr());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn typed_json_reads_match_native_views_and_validate_before_filtering() {
        use crate::core::cursor::FrameRef;
        let mut frame = FrameRef {
            seq: 7,
            time: 4,
            flags: CANONICAL_TEXT,
            payload: br#"{"meta":{"tags":["keep"],"sender":"reader","types":{"/data/a~1~0/0":"bytes/base64"}},"data":{"a/~":["AP8=","AP8="],"n":9223372036854775807,"zero":-0.0}}"#.to_vec(),
        };
        let prefix = crate::core::text_pool::line_prefix(frame.seq, frame.time).unwrap();
        frame.payload = [prefix.as_bytes(), &frame.payload[1..]].concat();
        let view =
            MessageView::from_text_line(frame.payload.clone(), frame.seq, frame.time, frame.flags)
                .unwrap();
        assert!(text_frame_matches(&frame, &["keep".to_owned()]).unwrap());
        assert!(!text_frame_matches(&frame, &["skip".to_owned()]).unwrap());
        assert_eq!(frame.payload, view.to_json().unwrap());
        for bad in [
            &br#"{"meta":{"tags":["different"],"source":"camera"},"data":{"bad":}}"#[..],
            &br#"{"meta":{"tags":["different"],"source":"camera"},"data":[]}"#[..],
            br#"{"meta":{"tags":[],"types":{"/data/a":"bytes/base64"}},"data":{"a":"AB=="}}"#
                .as_slice(),
            br#"{"meta":{"tags":[],"types":{"/data/missing":"bytes/base64"}},"data":{"a":"AP8="}}"#,
        ] {
            frame.payload = [prefix.as_bytes(), &bad[1..]].concat();
            assert_eq!(
                text_frame_matches(&frame, &["skip".to_owned()])
                    .unwrap_err()
                    .kind(),
                ErrorKind::Corrupt
            );
        }
    }

    #[test]
    fn text_decode_rejects_wrong_shapes_and_invalid_byte_markers() {
        assert!(
            MessageView::from_text_body(br#"{"data":{},"meta":{"tags":[]}}"#.to_vec(), 1, 1, 0)
                .is_ok()
        );
        for input in [
            r#"{"meta":{"tags":[]},"data":42}"#,
            r#"{"meta":{"tags":[]},"data":{},"other":true}"#,
            r#"{"meta":{"tags":[]},"data":{"n":9223372036854775808}}"#,
            r#"{"meta":{"tags":[],"types":{"/data/a":"bytes/base64"}},"data":{"a":"AB=="}}"#,
            r#"{"meta":{"tags":[],"types":{"/data/absent":"bytes/base64"}},"data":{}}"#,
        ] {
            assert!(
                MessageView::from_text_body(input.as_bytes().to_vec(), 1, 1, 0).is_err(),
                "{input}"
            );
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn literal_miss_never_drops_matches_or_unchecked_metadata() {
        let candidates = [
            "keep",
            "keeper",
            "🐍",
            "a\\b",
            "quote\"",
            "],\"data\":",
            "newline\n",
            "\0",
            "empty",
            "",
        ];
        for first in candidates {
            for second in candidates {
                let tags = [first, second];
                let body = serde_json::to_vec(&serde_json::json!({
                    "meta": {"tags": tags},
                    "data": {"known": 3},
                }))
                .unwrap();
                // serde_json Value uses sorted keys, which intentionally falls back.
                let canonical = format!(
                    r#"{{"meta":{{"tags":{}}},"data":{{"known":3}}}}"#,
                    serde_json::to_string(&tags).unwrap()
                );
                for tag in candidates {
                    for bytes in [&body[1..], &canonical.as_bytes()[1..]] {
                        if let Some(data) = literal_tag_miss(bytes, tag) {
                            assert!(!tags.contains(&tag));
                            assert_eq!(data, br#"{"known":3}"#);
                        }
                    }
                }
            }
        }
        assert!(literal_tag_miss(
            br#""meta":{"tags":["other"],"sender":"server-key","source":"camera"},"data":{"a":3}}"#,
            "keep",
        ).is_some());
        for complex in [
            &br#""meta":{"tags":["other"],"source":"camera \"west\""},"data":{"a":3}}"#[..],
            &br#""meta":{"tags":["other"],"types":{"/data/bytes":"bytes/base64"}},"data":{"a":"?"}}"#[..],
            &br#""meta":{"tags":["\u006beep"]},"data":{"a":3}}"#[..],
            b"\"meta\":{\"tags\":[\"bad\xff\"]},\"data\":{}}",
        ] {
            assert!(literal_tag_miss(complex, "keep").is_none());
        }
    }
}
