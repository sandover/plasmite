//! Immutable JSON snapshots and borrowed node references.
#![allow(clippy::result_large_err)]
#[path = "view/de.rs"]
mod de;
#[path = "view/json.rs"]
mod json;
#[path = "view/owned.rs"]
mod owned;
#[path = "view/ser.rs"]
mod ser;
#[path = "view/text.rs"]
pub(crate) mod text;
use crate::core::error::{Error, ErrorKind};
use crate::core::json::sys;
pub use owned::OwnedValue;
pub(crate) use ser::copy_serialized;
pub(crate) use ser::{CodecError, JsonWriter, ValueWriter};
use std::collections::HashMap;

fn corrupt() -> Error {
    Error::new(ErrorKind::Corrupt).with_message("invalid JSON view")
}

/// A sealed snapshot; construction consumes private bytes or copies caller bytes.
#[derive(Clone)]
pub struct MessageView {
    snapshot: std::sync::Arc<Snapshot>,
    pub seq: u64,
    pub time: u64,
    pub flags: u32,
}

struct Snapshot {
    text: text::TextSnapshot,
    decoded_data: std::sync::OnceLock<Result<serde_json::Value, Box<Error>>>,
}

/// A cheap reference whose lifetime cannot outlive its snapshot.
#[derive(Clone, Copy)]
pub struct ValueRef<'a> {
    owner: &'a MessageView,
    offset: usize,
}

impl MessageView {
    /// Reserved encoded-storage bytes, excluding owner and lookup metadata.
    /// Shared children and forwarded messages retain the same backing storage.
    pub fn retained_bytes(&self) -> usize {
        self.snapshot.text.retained_bytes()
    }

    /// Whether JSON conversion preserves every native scalar in binary64 runtimes.
    pub fn json_native_safe(&self) -> bool {
        self.snapshot.text.v8_safe
    }

    /// Reuse immutable payload ownership with a new committed identity.
    pub(crate) fn with_identity(&self, seq: u64, time: u64, flags: u32) -> Self {
        Self {
            snapshot: self.snapshot.clone(),
            seq,
            time,
            flags,
        }
    }
    /// Preserve the original data, tags and source while assigning the destination sender.
    pub(crate) fn for_feed(&self, sender: Option<&str>) -> Result<Self, Error> {
        self.validate_feed_tags()?;
        let meta = self.root().get_key(c"meta").ok_or_else(corrupt)?;
        let source = meta
            .get_key(c"source")
            .map(|field| {
                field.text().ok_or_else(|| {
                    Error::new(ErrorKind::Usage).with_message("meta.source must be a string")
                })
            })
            .transpose()?;
        if let Some(source) = source {
            validate_source(source)?;
        }
        let sender_matches = match (sender, meta.get_key(c"sender")) {
            (None, None) => true,
            (Some(sender), Some(field)) => field.text() == Some(sender),
            _ => false,
        };
        if sender_matches && self.text_body().is_some() {
            return Ok(self.clone());
        }
        self.replace_text_metadata(sender, source)
    }

    pub(crate) fn validate_feed_tags(&self) -> Result<(), Error> {
        if self.text_snapshot().has_empty_tag {
            return Err(empty_tag());
        }
        Ok(())
    }

    #[doc(hidden)]
    pub fn with_source(&self, source: &str) -> Result<Self, Error> {
        validate_source(source)?;
        self.replace_text_metadata(self.sender(), Some(source))
    }

    pub fn source(&self) -> Option<&str> {
        self.root().get_key(c"meta")?.get_key(c"source")?.text()
    }

    pub fn sender(&self) -> Option<&str> {
        self.root().get_key(c"meta")?.get_key(c"sender")?.text()
    }

    fn text_snapshot(&self) -> &text::TextSnapshot {
        &self.snapshot.text
    }

    pub(crate) fn snapshot_bytes(&self) -> &[u8] {
        self.snapshot.text.body()
    }

    pub(crate) fn from_snapshot(bytes: Vec<u8>, seq: u64, time: u64) -> Result<Self, Error> {
        Self::from_text_body(bytes, seq, time, text::CANONICAL_TEXT)
    }

    pub(crate) fn shares_storage(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }

    pub(crate) fn same_payload(&self, other: &Self) -> bool {
        self.snapshot_bytes() == other.snapshot_bytes()
    }

    pub(crate) unsafe fn value_at(&self, offset: usize) -> ValueRef<'_> {
        ValueRef {
            owner: self,
            offset,
        }
    }
    pub fn root(&self) -> ValueRef<'_> {
        ValueRef {
            owner: self,
            offset: 0,
        }
    }
    pub fn data(&self) -> ValueRef<'_> {
        self.root().get_key(c"data").expect("checked data")
    }
    pub(crate) fn decoded_data(&self) -> Result<&serde_json::Value, Error> {
        self.snapshot
            .decoded_data
            .get_or_init(|| {
                serde_json::to_value(json::Ordered {
                    value: self.data(),
                    native_bytes: false,
                })
                .map_err(|_| Box::new(corrupt()))
            })
            .as_ref()
            .map_err(|error| (**error).clone())
    }

    pub(crate) fn tags(&self) -> Result<Vec<&str>, Error> {
        self.root()
            .get_key(c"meta")
            .ok_or_else(corrupt)?
            .get_key(c"tags")
            .ok_or_else(corrupt)?
            .iter()?
            .map(|entry| entry?.1.text().ok_or_else(corrupt))
            .collect()
    }

    fn text_duplicate_keys(&self, offset: usize) -> Result<Option<HashMap<String, usize>>, Error> {
        let text = self.text_snapshot();
        let node = text.parsed.root() + offset;
        if offset == 0 || node == text.meta {
            return Ok(None);
        }
        text.parsed.value().child(node).duplicate_keys()
    }

    fn node(&self, offset: usize) -> sys::ValueView {
        let text = self.text_snapshot();
        let offset = text.parsed.root() + offset;
        if let Some(bytes) = text.native_bytes.get(&offset) {
            return sys::ValueView {
                kind: sys::TYPE_BYTES,
                text: bytes.as_ptr().cast(),
                text_len: bytes.len(),
                ..Default::default()
            };
        }
        let mut node = text.parsed.value().child(offset).view();
        if node.kind == sys::TYPE_U64 {
            node.kind = sys::TYPE_I64;
        }
        node
    }
}
fn empty_tag() -> Error {
    Error::new(ErrorKind::Usage).with_message("tags must not contain an empty string")
}

fn validate_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Result<(), Error> {
    if tags.into_iter().any(str::is_empty) {
        return Err(empty_tag());
    }
    Ok(())
}

pub(crate) fn validate_source(source: &str) -> Result<(), Error> {
    if !(1..=64).contains(&source.len()) {
        return Err(Error::new(ErrorKind::Usage).with_message(format!(
            "source uses {} UTF-8 bytes; expected 1 to 64",
            source.len()
        )));
    }
    if source.chars().any(char::is_control) {
        return Err(
            Error::new(ErrorKind::Usage).with_message("source cannot contain control characters")
        );
    }
    Ok(())
}

impl<'a> ValueRef<'a> {
    fn get_key(self, key: &std::ffi::CStr) -> Option<Self> {
        self.get(key.to_str().ok()?).ok().flatten()
    }

    pub fn offset(self) -> usize {
        self.offset
    }
    pub fn kind(self) -> u8 {
        self.owner.node(self.offset).kind
    }

    pub fn get(self, key: &str) -> Result<Option<Self>, Error> {
        if self.kind() != sys::TYPE_OBJECT {
            return Err(Error::new(ErrorKind::Usage).with_message("value is not an object"));
        }
        if key.contains('\0') {
            return Ok(None);
        }
        let text = self.owner.text_snapshot();
        let root = text.parsed.root();
        let node = root + self.offset;
        Ok(text::find(node, key)
            .filter(|&child| node != text.meta || child != text.types)
            .map(|child| Self {
                owner: self.owner,
                offset: child - root,
            }))
    }

    pub fn index(self, index: u32) -> Result<Option<Self>, Error> {
        if self.kind() != sys::TYPE_ARRAY {
            return Err(Error::new(ErrorKind::Usage).with_message("value is not an array"));
        }
        let root = self.owner.text_snapshot().parsed.root();
        let node = unsafe { sys::plasmite_json_index(root + self.offset, index as usize) };
        Ok((node != 0).then(|| Self {
            owner: self.owner,
            offset: node - root,
        }))
    }

    pub fn len(self) -> Result<usize, Error> {
        if !matches!(self.kind(), sys::TYPE_ARRAY | sys::TYPE_OBJECT) {
            return Err(corrupt());
        }
        let text = self.owner.text_snapshot();
        let node = text.parsed.root() + self.offset;
        let count = unsafe { sys::plasmite_json_count(node) };
        if count > 1
            && let Some(keys) = self.owner.text_duplicate_keys(self.offset)?
        {
            return Ok(keys.len());
        }
        Ok(count - usize::from(node == text.meta && text.types != 0))
    }

    pub fn is_empty(self) -> Result<bool, Error> {
        self.len().map(|n| n == 0)
    }
    pub fn entries(self) -> Result<Vec<(Option<&'a str>, Self)>, Error> {
        self.iter()?.collect()
    }

    pub fn integer(self) -> Option<i64> {
        let node = self.owner.node(self.offset);
        matches!(node.kind, sys::TYPE_BOOL | sys::TYPE_I64).then_some(node.integer)
    }

    pub fn real(self) -> Option<f64> {
        let node = self.owner.node(self.offset);
        (node.kind == sys::TYPE_F64).then_some(node.real)
    }

    pub fn text(self) -> Option<&'a str> {
        (self.kind() == sys::TYPE_STRING)
            .then(|| unsafe { std::str::from_utf8_unchecked(self.span().expect("string span")) })
    }
    pub fn span(self) -> Option<&'a [u8]> {
        if !matches!(self.kind(), sys::TYPE_STRING | sys::TYPE_BYTES) {
            return None;
        }
        let node = self.owner.node(self.offset);
        Some(unsafe { std::slice::from_raw_parts(node.text.cast(), node.text_len) })
    }
    pub fn to_json(self) -> Result<Vec<u8>, Error> {
        let text = self.owner.text_snapshot();
        let offset = text.parsed.root() + self.offset;
        if self.offset == 0 || offset == text.meta {
            // The view hides the transport-only type annotations in metadata.
            return serde_json::to_vec(
                &serde_json::to_value(json::Ordered {
                    value: self,
                    native_bytes: false,
                })
                .map_err(|_| corrupt())?,
            )
            .map_err(|_| corrupt());
        }
        // Typed byte fields already have checked canonical Base64 in the JSON.
        let mut output = Vec::new();
        text.parsed
            .value()
            .child(offset)
            .write_json(&mut output)
            .map_err(|_| corrupt())?;
        Ok(output)
    }
}

/// Arrays use fixed-size cursor state. Objects scan keys at opening and
/// retain a last-value index when a key occurs more than once.
pub struct Entries<'a> {
    owner: &'a MessageView,
    cursor: NodeCursor,
}

pub(crate) type CursorEntry<'a> = (Option<&'a str>, usize);

pub(crate) struct NodeCursor {
    state: [u64; 32],
    offset: usize,
    text_duplicates: Option<HashMap<String, usize>>,
    done: bool,
}
impl NodeCursor {
    pub(crate) fn new(owner: &MessageView, offset: usize) -> Result<Self, Error> {
        let mut cursor = Self {
            state: [0; 32],
            offset,
            text_duplicates: owner.text_duplicate_keys(offset)?,
            done: false,
        };
        let state = cursor.state.as_mut_ptr().cast();
        let root = owner.text_snapshot().parsed.root();
        let result = unsafe { sys::plasmite_json_cursor_init(root + offset, state, 256) };
        if result < 0 {
            return Err(corrupt());
        }
        Ok(cursor)
    }
    pub(crate) fn next<'a>(
        &mut self,
        owner: &'a MessageView,
    ) -> Result<Option<CursorEntry<'a>>, Error> {
        if self.done {
            return Ok(None);
        }
        loop {
            let mut entry = sys::Entry::default();
            let state = self.state.as_mut_ptr().cast();
            let result = unsafe { sys::plasmite_json_cursor_next(state, &mut entry) };
            if result < 0 {
                self.done = true;
                return Err(corrupt());
            }
            if result == 0 {
                self.done = true;
                return Ok(None);
            }
            let text = owner.text_snapshot();
            let root = text.parsed.root();
            if root + self.offset == text.meta && entry.offset == text.types {
                continue;
            }
            let key = if entry.key.is_null() {
                None
            } else {
                Some(
                    std::str::from_utf8(unsafe {
                        std::slice::from_raw_parts(entry.key.cast(), entry.key_len)
                    })
                    .map_err(|_| corrupt())?,
                )
            };
            if let (Some(keys), Some(key)) = (&self.text_duplicates, key)
                && keys.get(key) != Some(&entry.offset)
            {
                continue;
            }
            return Ok(Some((key, entry.offset - root)));
        }
    }
}
impl<'a> ValueRef<'a> {
    pub fn iter(self) -> Result<Entries<'a>, Error> {
        Ok(Entries {
            owner: self.owner,
            cursor: NodeCursor::new(self.owner, self.offset)?,
        })
    }
}
impl<'a> Iterator for Entries<'a> {
    type Item = Result<(Option<&'a str>, ValueRef<'a>), Error>;
    fn next(&mut self) -> Option<Self::Item> {
        match self.cursor.next(self.owner) {
            Ok(Some((key, offset))) => Some(Ok((
                key,
                ValueRef {
                    owner: self.owner,
                    offset,
                },
            ))),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_objects_use_the_last_duplicate_value() {
        #[derive(serde::Deserialize)]
        struct Reading {
            temperature: i32,
        }
        let view = super::MessageView::from_text_body(
            br#"{"meta":{"tags":[]},"data":{"temperature":1,"temperature":2}}"#.to_vec(),
            1,
            0,
            crate::view::text::CANONICAL_TEXT,
        )
        .unwrap();
        let data = view.data();
        assert_eq!(data.len().unwrap(), 1);
        assert_eq!(data.iter().unwrap().count(), 1);
        assert_eq!(data.decode::<Reading>().unwrap().temperature, 2);
    }

    #[test]
    fn duplicate_detection_compares_decoded_keys_in_small_and_large_objects() {
        for (input, keys) in [
            (
                br#"{"meta":{"tags":[]},"data":{"a":1,"b":2,"\u0061":3}}"#.as_slice(),
                vec!["b", "a"],
            ),
            (
                br#"{"meta":{"tags":[]},"data":{"a":1,"b":2,"c":4,"\u0061":3,"d":5}}"#.as_slice(),
                vec!["b", "c", "a", "d"],
            ),
        ] {
            let view =
                MessageView::from_text_body(input.to_vec(), 1, 0, text::CANONICAL_TEXT).unwrap();
            let data = view.data();
            assert_eq!(data.len().unwrap(), keys.len());
            let entries = data.entries().unwrap();
            assert!(entries.iter().map(|(key, _)| key.unwrap()).eq(keys));
            assert_eq!(data.get("a").unwrap().unwrap().integer(), Some(3));
            assert_eq!(
                entries
                    .iter()
                    .find(|(key, _)| *key == Some("a"))
                    .unwrap()
                    .1
                    .integer(),
                Some(3)
            );
        }
    }

    #[test]
    fn metadata_iteration_hides_byte_types() {
        let view = MessageView::from_text_body(
            br#"{"meta":{"tags":[],"types":{"/data/b":"bytes/base64"},"sender":"device"},"data":{"b":"AP8="}}"#.to_vec(),
            1,
            0,
            text::CANONICAL_TEXT,
        )
        .unwrap();
        let meta = view.root().get("meta").unwrap().unwrap();
        assert_eq!(meta.len().unwrap(), 2);
        assert!(meta.get("types").unwrap().is_none());
        assert!(
            meta.entries()
                .unwrap()
                .into_iter()
                .map(|(key, _)| key.unwrap())
                .eq(["tags", "sender"])
        );
        assert_eq!(
            view.data().get("b").unwrap().unwrap().span(),
            Some(&[0, 255][..])
        );
    }

    use super::*;

    #[test]
    fn owned_json_handles_empty_unicode_and_long_keys() {
        let long = "é".repeat(1000);
        let data = serde_json::json!({"":1,"é":2,long.clone():3,"samples":[1,null,"x"]});
        let mut body = serde_json::to_vec(&data).unwrap();
        let owner = MessageView::from_json(&body, &[]).unwrap();
        body.fill(0);
        let data = owner.data();
        assert_eq!(data.get(&long).unwrap().unwrap().integer(), Some(3));
        assert_eq!(data.get("é").unwrap().unwrap().integer(), Some(2));
        assert_eq!(data.get("").unwrap().unwrap().integer(), Some(1));
        assert!(data.get("metrics\0extra").unwrap().is_none());
        let samples = data.get("samples").unwrap().unwrap();
        assert_eq!(samples.index(1).unwrap().unwrap().kind(), sys::TYPE_NULL);
        assert_eq!(samples.index(2).unwrap().unwrap().text(), Some("x"));
        assert!(samples.index(3).unwrap().is_none());
        assert_eq!(samples.to_json().unwrap(), br#"[1,null,"x"]"#);
        assert_eq!(samples.iter().unwrap().count(), 3);
        std::thread::spawn(move || assert_eq!(owner.data().len().unwrap(), 4))
            .join()
            .unwrap();
    }

    #[test]
    fn invalid_stored_envelopes_report_corruption() {
        for text in [
            "[]",
            r#"{"meta":1,"data":{}}"#,
            r#"{"meta":{"tags":[1]},"data":{}}"#,
            r#"{"meta":{"tags":[]},"data":[]}"#,
        ] {
            assert!(matches!(
                MessageView::from_text_body(text.as_bytes().to_vec(), 1, 2, 0),
                Err(e) if e.kind() == ErrorKind::Corrupt
            ));
        }
    }
}

#[cfg(test)]
mod read_into_tests {
    use super::*;
    use crate::core::{pool::Pool, pool::PoolOptions};
    #[test]
    fn read_into_reports_capacity_without_partial_payload() {
        let dir = tempfile::tempdir().unwrap();
        let mut pool = Pool::create(
            dir.path().join("test.plasmite"),
            PoolOptions::new(1024 * 1024),
        )
        .unwrap();
        let seq = pool
            .feed(&serde_json::json!({"x": 7}), crate::api::Feed::new())
            .unwrap()
            .seq;
        let expected = pool
            .fetch(crate::api::Read::default())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .to_json()
            .unwrap();
        let mut small = [0x55; 4];
        let (required, _, _) = pool.get_into(seq, &mut small).unwrap();
        assert_eq!(required, expected.len());
        assert_eq!(small, [0x55; 4]);
        let mut output = vec![0; required];
        let (len, time, flags) = pool.get_into(seq, &mut output).unwrap();
        drop(pool);
        assert_eq!(output, expected);
        let view = MessageView::from_text_line(output, seq, time, flags).unwrap();
        assert_eq!(len, expected.len());
        assert_eq!(view.data().get("x").unwrap().unwrap().integer(), Some(7));
    }
}
