//! Inspect checked JSON nodes and serialize their values.
use super::{ParsedJson, sys};
use crate::core::error::{Error, ErrorKind};
use serde::ser::{Error as _, Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::ser::{CharEscape, CompactFormatter, Formatter};
use std::collections::HashMap;

pub(crate) struct JsonValue<'a> {
    document: &'a ParsedJson,
    offset: usize,
}

impl<'a> JsonValue<'a> {
    pub(super) fn from_parsed(document: &'a ParsedJson) -> Self {
        Self {
            document,
            offset: document.root(),
        }
    }

    pub(crate) fn child(&self, offset: usize) -> Self {
        Self {
            document: self.document,
            offset,
        }
    }

    pub(crate) fn entries(&self) -> Result<Vec<sys::Entry>, Error> {
        let count = unsafe { sys::plasmite_json_count(self.offset) };
        if count > self.document.values {
            return Err(corrupt("invalid collection count"));
        }
        let mut entries = vec![sys::Entry::default(); count];
        self.read_entries(&mut entries)?;
        Ok(entries)
    }

    fn read_entries(&self, entries: &mut [sys::Entry]) -> Result<(), Error> {
        if unsafe { sys::plasmite_json_entries(self.offset, entries.as_mut_ptr(), entries.len()) }
            < 0
        {
            return Err(corrupt("invalid collection"));
        }
        Ok(())
    }

    pub(crate) fn duplicate_keys(&self) -> Result<Option<HashMap<String, usize>>, Error> {
        if self.kind() != sys::TYPE_OBJECT {
            return Ok(None);
        }
        let count = unsafe { sys::plasmite_json_count(self.offset) };
        if count < 2 {
            return Ok(None);
        }
        let mut small = [sys::Entry::default(); 4];
        let large;
        let entries: &[sys::Entry] = if count <= small.len() {
            let entries = &mut small[..count];
            self.read_entries(entries)?;
            // Four fields need at most six comparisons.
            if !entries.iter().enumerate().any(|(index, entry)| {
                entries[..index]
                    .iter()
                    .any(|prior| entry_key(prior) == entry_key(entry))
            }) {
                return Ok(None);
            }
            entries
        } else {
            large = self.entries()?;
            &large
        };
        let mut seen = HashMap::new();
        let mut duplicate = false;
        for entry in entries {
            duplicate |= seen.insert(entry_key(entry), entry.offset).is_some();
        }
        Ok(duplicate.then(|| {
            seen.into_iter()
                .map(|(key, offset)| (key.to_owned(), offset))
                .collect()
        }))
    }

    pub(crate) fn view(&self) -> sys::ValueView {
        let mut value = sys::ValueView::default();
        unsafe { sys::plasmite_json_value_view(self.offset, &mut value) };
        value
    }

    pub(crate) fn write_json(&self, out: &mut Vec<u8>) -> Result<(), serde_json::Error> {
        let value = self.view();
        match value.kind {
            sys::TYPE_STRING if value.text_len >= 1024 => {
                let bytes =
                    unsafe { std::slice::from_raw_parts(value.text.cast::<u8>(), value.text_len) };
                quote_long_string(out, bytes).map_err(serde_json::Error::io)
            }
            sys::TYPE_ARRAY => {
                out.push(b'[');
                for (index, entry) in self
                    .entries()
                    .map_err(serde_json::Error::custom)?
                    .into_iter()
                    .enumerate()
                {
                    if index > 0 {
                        out.push(b',');
                    }
                    self.child(entry.offset).write_json(out)?;
                }
                out.push(b']');
                Ok(())
            }
            sys::TYPE_OBJECT => {
                out.push(b'{');
                let mut entries = self.entries().map_err(serde_json::Error::custom)?;
                entries.sort_by(|a, b| entry_key(a).cmp(entry_key(b)));
                let mut first = true;
                for (index, entry) in entries.iter().enumerate() {
                    if entries
                        .get(index + 1)
                        .is_some_and(|next| entry_key(entry) == entry_key(next))
                    {
                        continue;
                    }
                    if !first {
                        out.push(b',');
                    }
                    first = false;
                    serde_json::to_writer(&mut *out, entry_key(entry))?;
                    out.push(b':');
                    self.child(entry.offset).write_json(out)?;
                }
                out.push(b'}');
                Ok(())
            }
            _ => serde_json::to_writer(out, self),
        }
    }

    // The parser checks Unicode and key names. Apply the message envelope's
    // depth and signed-integer rules without building a second encoding.
    pub(crate) fn check_text_data(&self) -> Result<bool, Error> {
        let status = unsafe { sys::plasmite_json_check_message(self.offset) };
        if status < 0 {
            return Err(corrupt("invalid text message shape, number or depth"));
        }
        Ok(status != 0)
    }

    pub(crate) fn kind(&self) -> u8 {
        self.view().kind
    }
}

impl Serialize for JsonValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The parsed document keeps these checked nodes alive.
        let value = self.view();
        match value.kind {
            sys::TYPE_NULL => serializer.serialize_unit(),
            sys::TYPE_BOOL => serializer.serialize_bool(value.integer != 0),
            sys::TYPE_I64 => serializer.serialize_i64(value.integer),
            sys::TYPE_U64 => serializer.serialize_u64(value.integer as u64),
            sys::TYPE_F64 => serializer.serialize_f64(value.real),
            sys::TYPE_STRING => {
                let text =
                    unsafe { std::slice::from_raw_parts(value.text.cast::<u8>(), value.text_len) };
                // Construction checked UTF-8 over these immutable bytes once.
                serializer.serialize_str(unsafe { std::str::from_utf8_unchecked(text) })
            }
            sys::TYPE_OBJECT | sys::TYPE_ARRAY => {
                let mut entries = self.entries().map_err(S::Error::custom)?;
                let count = entries.len();
                if value.kind == sys::TYPE_ARRAY {
                    let mut array = serializer.serialize_seq(Some(count))?;
                    for entry in entries {
                        array.serialize_element(&self.child(entry.offset))?;
                    }
                    array.end()
                } else {
                    // Stable sort retains native iteration order for duplicate
                    // keys; serde's Value parser keeps the last occurrence.
                    entries.sort_by(|a, b| entry_key(a).cmp(entry_key(b)));
                    let mut object = serializer.serialize_map(None)?;
                    for (index, entry) in entries.iter().enumerate() {
                        if entries
                            .get(index + 1)
                            .is_some_and(|next| entry_key(entry) == entry_key(next))
                        {
                            continue;
                        }
                        object.serialize_entry(entry_key(entry), &self.child(entry.offset))?;
                    }
                    object.end()
                }
            }
            _ => Err(S::Error::custom("invalid JSON value")),
        }
    }
}

// Find the first byte requiring a JSON escape. Word subtraction can mark an
// extra byte after a match, so only use the lowest marked byte in each word.
fn json_escape_offset(bytes: &[u8]) -> usize {
    const ONES: u64 = u64::MAX / 255;
    const HIGH: u64 = ONES << 7;
    let (chunks, tail) = bytes.as_chunks::<8>();
    for (index, chunk) in chunks.iter().enumerate() {
        let word = u64::from_le_bytes(*chunk);
        let quotes = word ^ (ONES * u64::from(b'"'));
        let slashes = word ^ (ONES * u64::from(b'\\'));
        let controls = word.wrapping_sub(ONES * 0x20) & !word;
        let matches = (controls
            | (quotes.wrapping_sub(ONES) & !quotes)
            | (slashes.wrapping_sub(ONES) & !slashes))
            & HIGH;
        if matches != 0 {
            return index * 8 + matches.trailing_zeros() as usize / 8;
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(|&byte| byte < 0x20 || matches!(byte, b'"' | b'\\'))
            .unwrap_or(tail.len())
}

pub(crate) fn quote_long_string(quoted: &mut Vec<u8>, bytes: &[u8]) -> std::io::Result<()> {
    let mut formatter = CompactFormatter;
    formatter.begin_string(quoted)?;
    let mut bytes = bytes;
    loop {
        let end = json_escape_offset(bytes);
        quoted.extend_from_slice(&bytes[..end]);
        let Some((&byte, rest)) = bytes[end..].split_first() else {
            break;
        };
        let escape = match byte {
            b'"' => CharEscape::Quote,
            b'\\' => CharEscape::ReverseSolidus,
            b'\x08' => CharEscape::Backspace,
            b'\x0c' => CharEscape::FormFeed,
            b'\n' => CharEscape::LineFeed,
            b'\r' => CharEscape::CarriageReturn,
            b'\t' => CharEscape::Tab,
            ctrl => CharEscape::AsciiControl(ctrl),
        };
        formatter.write_char_escape(quoted, escape)?;
        bytes = rest;
    }
    formatter.end_string(quoted)
}

fn corrupt(message: &'static str) -> Error {
    Error::new(ErrorKind::Corrupt).with_message(message)
}

fn entry_key(entry: &sys::Entry) -> &str {
    let bytes = unsafe { std::slice::from_raw_parts(entry.key.cast::<u8>(), entry.key_len) };
    // Both sources hold checked, immutable UTF-8 keys during traversal.
    unsafe { std::str::from_utf8_unchecked(bytes) }
}
