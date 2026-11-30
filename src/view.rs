//! Immutable, aligned Lite3 snapshots and borrowed node references.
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
use crate::core::json::{JsonValue, sys as json_sys};
use crate::core::lite3::{Lite3DocRef, sys};
pub use owned::OwnedValue;
pub(crate) use ser::copy_serialized;
pub(crate) use ser::{CodecError, JsonWriter, ValueWriter};
use std::collections::HashMap;

fn corrupt() -> Error {
    Error::new(ErrorKind::Corrupt).with_message("invalid Lite3 view")
}

enum Storage {
    Bytes(Vec<u8>),
    Aligned { words: Vec<u32>, len: usize },
    Text(Box<text::TextSnapshot>),
}
impl Storage {
    fn new(bytes: Vec<u8>) -> Self {
        if bytes.as_ptr().align_offset(4) == 0 {
            return Self::Bytes(bytes);
        }
        let mut words = vec![0u32; bytes.len().div_ceil(4)];
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), words.as_mut_ptr().cast(), bytes.len());
        }
        Self::Aligned {
            words,
            len: bytes.len(),
        }
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Text(_) => unreachable!("binary storage required"),
            Self::Aligned { words, len } => unsafe {
                std::slice::from_raw_parts(words.as_ptr().cast(), *len)
            },
        }
    }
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
    storage: Storage,
    json_native_safe: bool,
    decoded_data: std::sync::OnceLock<Result<serde_json::Value, Box<Error>>>,
    // Only objects containing duplicate names need a lookup correction.
    duplicates: HashMap<usize, HashMap<String, usize>>,
}

/// A cheap reference whose lifetime cannot outlive its snapshot.
#[derive(Clone, Copy)]
pub struct ValueRef<'a> {
    owner: &'a MessageView,
    offset: usize,
}

impl MessageView {
    pub fn from_bytes(bytes: &[u8], seq: u64, time: u64) -> Result<Self, Error> {
        Self::from_owned(bytes.to_vec(), seq, time, 0)
    }

    /// Check a complete message supplied as feed input, before assigning its identity.
    #[doc(hidden)]
    pub fn from_feed_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::check_owned(bytes.to_vec(), 0, 0, 0, ErrorKind::Usage)
    }

    pub(crate) fn from_owned(
        bytes: Vec<u8>,
        seq: u64,
        time: u64,
        flags: u32,
    ) -> Result<Self, Error> {
        Self::check_owned(bytes, seq, time, flags, ErrorKind::Corrupt)
    }

    fn check_owned(
        bytes: Vec<u8>,
        seq: u64,
        time: u64,
        flags: u32,
        data_kind: ErrorKind,
    ) -> Result<Self, Error> {
        let storage = Storage::new(bytes);
        let bytes = storage.bytes();
        let mut duplicates = Vec::<usize>::new();
        let mut json_native_safe = 0;
        unsafe extern "C" fn record_duplicate(
            context: *mut std::ffi::c_void,
            offset: usize,
        ) -> i32 {
            unsafe {
                (&mut *context.cast::<Vec<usize>>()).push(offset);
            }
            0
        }
        if unsafe {
            sys::plasmite_lite3_verify_view(
                bytes.as_ptr(),
                bytes.len(),
                record_duplicate,
                (&mut duplicates as *mut Vec<usize>).cast(),
                &mut json_native_safe,
            )
        } < 0
        {
            return Err(corrupt());
        }
        let mut owner = Self {
            snapshot: std::sync::Arc::new(Snapshot {
                storage,
                duplicates: HashMap::new(),
                decoded_data: Default::default(),
                json_native_safe: json_native_safe != 0,
            }),
            seq,
            time,
            flags,
        };
        for offset in duplicates {
            owner.collect_duplicates(offset)?;
        }
        // Shape follows canonical last-key lookup after all bytes are checked.
        if owner.root().kind() != sys::LITE3_TYPE_OBJECT {
            return Err(corrupt());
        }
        let meta = owner.root().get_key(c"meta").ok_or_else(corrupt)?;
        let data = owner.root().get_key(c"data").ok_or_else(corrupt)?;
        if meta.kind() != sys::LITE3_TYPE_OBJECT {
            return Err(corrupt());
        }
        if data.kind() != sys::LITE3_TYPE_OBJECT {
            return Err(Error::new(data_kind).with_message("data is not object"));
        }
        let tags = meta.get_key(c"tags").ok_or_else(corrupt)?;
        if tags.kind() != sys::LITE3_TYPE_ARRAY {
            return Err(corrupt());
        }
        let doc = owner.doc();
        for index in 0..doc.count_at(tags.offset)? {
            if doc.array_item_type(tags.offset, index)? != sys::LITE3_TYPE_STRING {
                return Err(corrupt());
            }
        }
        Ok(owner)
    }
    /// Retain a private checked builder allocation without copying or rescanning.
    ///
    /// # Safety
    /// The initialized prefix must be a complete readable message with canonical
    /// unique keys, valid UTF-8/finite numbers, and the common depth/shape limits.
    /// A true JSON property additionally requires safe-range integers and no bytes.
    pub(crate) unsafe fn from_encoded_words(
        words: Vec<u32>,
        len: usize,
        seq: u64,
        time: u64,
        flags: u32,
        json_native_safe: bool,
    ) -> Self {
        assert!(len <= words.len() * 4);
        Self {
            snapshot: std::sync::Arc::new(Snapshot {
                storage: Storage::Aligned { words, len },
                duplicates: HashMap::new(),
                decoded_data: Default::default(),
                json_native_safe,
            }),
            seq,
            time,
            flags,
        }
    }
    /// Reserved encoded-storage bytes, excluding owner and lookup metadata.
    /// Shared children and forwarded messages retain the same backing storage.
    pub fn retained_bytes(&self) -> usize {
        match &self.snapshot.storage {
            Storage::Bytes(bytes) => bytes.capacity(),
            Storage::Aligned { words, .. } => words.capacity() * std::mem::size_of::<u32>(),
            Storage::Text(text) => text.body.capacity(),
        }
    }
    /// Whether JSON conversion preserves every native scalar in binary64 runtimes.
    /// Private builders conservatively return false until they track this property.
    pub fn json_native_safe(&self) -> bool {
        self.snapshot.json_native_safe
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
        if self.is_text_backed() {
            let sender_matches = match (sender, meta.get_key(c"sender")) {
                (None, None) => true,
                (Some(sender), Some(field)) => field.text() == Some(sender),
                _ => false,
            };
            if sender_matches && self.text_body().is_some() {
                return Ok(self.clone());
            }
            return self.replace_text_metadata(sender, source);
        }
        if sender.is_none() && meta.len()? == 1 + usize::from(source.is_some()) {
            return Ok(self.clone());
        }
        self.replace_metadata(sender, source)
    }

    #[doc(hidden)]
    pub fn with_source(&self, source: &str) -> Result<Self, Error> {
        validate_source(source)?;
        if self.is_text_backed() {
            return self.replace_text_metadata(self.sender(), Some(source));
        }
        self.replace_metadata(self.sender(), Some(source))
    }

    fn replace_metadata(&self, sender: Option<&str>, source: Option<&str>) -> Result<Self, Error> {
        let meta = self.root().get_key(c"meta").ok_or_else(corrupt)?;
        let tags = meta.get_key(c"tags").ok_or_else(corrupt)?;
        let tags = tags
            .iter()?
            .map(|entry| entry?.1.text().ok_or_else(corrupt))
            .collect::<Result<Vec<_>, _>>()?;
        let mut builder =
            crate::core::lite3::builder::Builder::new_with_metadata(&tags, sender, source)?;
        copy_serialized(&mut builder, 0, Some("data"), &self.data(), 1)?;
        // The writer checks each node and the source snapshot has a valid envelope.
        unsafe { builder.finish_proven() }
    }

    pub fn source(&self) -> Option<&str> {
        self.root().get_key(c"meta")?.get_key(c"source")?.text()
    }

    pub fn sender(&self) -> Option<&str> {
        self.root().get_key(c"meta")?.get_key(c"sender")?.text()
    }

    fn text_snapshot(&self) -> Option<&text::TextSnapshot> {
        match &self.snapshot.storage {
            Storage::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn snapshot_bytes(&self) -> &[u8] {
        self.text_snapshot()
            .map_or_else(|| self.bytes(), |text| text.body.as_slice())
    }

    pub(crate) fn from_snapshot(bytes: Vec<u8>, seq: u64, time: u64) -> Result<Self, Error> {
        Self::from_text_body(bytes, seq, time, text::CANONICAL_TEXT)
    }

    /// Export a Lite3 payload. The view owns the returned bytes.
    pub fn to_lite3(&self) -> Result<&[u8], Error> {
        Ok(self.lite3_view()?.bytes())
    }

    pub(crate) fn lite3_view(&self) -> Result<&Self, Error> {
        match self.text_snapshot() {
            Some(text) => text.lite3_view(self),
            None => Ok(self),
        }
    }

    pub(crate) fn is_text_backed(&self) -> bool {
        self.text_snapshot().is_some()
    }

    pub(crate) fn shares_storage(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }

    pub(crate) fn same_payload(&self, other: &Self) -> bool {
        match (self.text_snapshot(), other.text_snapshot()) {
            (None, None) => self.bytes() == other.bytes(),
            (Some(left), Some(right)) => left.body == right.body,
            _ => false,
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.snapshot.storage.bytes()
    }
    fn doc(&self) -> Lite3DocRef<'_> {
        Lite3DocRef::new(self.bytes())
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
                if self.text_snapshot().is_some() {
                    return serde_json::to_value(json::Ordered {
                        value: self.data(),
                        native_bytes: false,
                    })
                    .map_err(|_| Box::new(corrupt()));
                }
                // Checked snapshots verify the subtree and its collection counts
                // on construction. Builders maintain the same proof as they write.
                unsafe { JsonValue::from_validated(self.doc(), self.data().offset) }
                    .to_owned_value()
                    .map_err(Box::new)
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

    fn raw_entries(&self, offset: usize) -> Result<Vec<sys::Entry>, Error> {
        if let Some(text) = self.text_snapshot() {
            let root = text.parsed.root();
            let node = root + offset;
            let mut entries = text.parsed.value().child(node).entries()?;
            if node == text.meta && text.types != 0 {
                entries.retain(|entry| entry.offset != text.types);
            }
            for entry in &mut entries {
                entry.offset -= root;
            }
            return Ok(entries);
        }
        let count = self.doc().count_at(offset)? as usize;
        if count > self.bytes().len() {
            return Err(corrupt());
        }
        let mut entries = vec![sys::Entry::default(); count];
        if unsafe {
            sys::plasmite_lite3_entries(
                self.bytes().as_ptr(),
                self.bytes().len(),
                offset,
                entries.as_mut_ptr(),
                count,
            )
        } < 0
        {
            return Err(corrupt());
        }
        Ok(entries)
    }
    fn find_duplicate_keys(&self, offset: usize) -> Result<Option<HashMap<String, usize>>, Error> {
        if self.node(offset).kind != sys::LITE3_TYPE_OBJECT {
            return Ok(None);
        }
        let entries = self.raw_entries(offset)?;
        if entries.len() < 2 {
            return Ok(None);
        }
        let mut seen = HashMap::new();
        let mut duplicate = false;
        for entry in entries {
            let key = unsafe {
                std::str::from_utf8_unchecked(std::slice::from_raw_parts(
                    entry.key.cast(),
                    entry.key_len,
                ))
            };
            duplicate |= seen.insert(key, entry.offset).is_some();
        }
        Ok(duplicate.then(|| {
            seen.into_iter()
                .map(|(key, offset)| (key.to_owned(), offset))
                .collect()
        }))
    }

    fn collect_duplicates(&mut self, offset: usize) -> Result<(), Error> {
        if let Some(keys) = self.find_duplicate_keys(offset)? {
            std::sync::Arc::get_mut(&mut self.snapshot)
                .expect("unpublished owner")
                .duplicates
                .insert(offset, keys);
        }
        Ok(())
    }

    fn text_duplicate_keys(&self, offset: usize) -> Result<Option<HashMap<String, usize>>, Error> {
        if let Some(text) = self.text_snapshot()
            && offset != 0
            && text.parsed.root() + offset != text.meta
        {
            return self.find_duplicate_keys(offset);
        }
        Ok(None)
    }
    fn node(&self, offset: usize) -> sys::ValueView {
        if let Some(text) = self.text_snapshot() {
            let offset = text.parsed.root() + offset;
            if let Some(bytes) = text.native_bytes.get(&offset) {
                return sys::ValueView {
                    kind: sys::LITE3_TYPE_BYTES,
                    text: bytes.as_ptr().cast(),
                    text_len: bytes.len(),
                    ..Default::default()
                };
            }
            let mut node = text.parsed.value().child(offset).view();
            if node.kind == crate::core::json::sys::TYPE_U64 {
                node.kind = sys::LITE3_TYPE_I64;
            }
            return node;
        }
        let mut v = sys::ValueView::default();
        unsafe {
            sys::plasmite_lite3_value_view(self.bytes().as_ptr(), offset, &mut v);
        }
        v
    }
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
        if self.kind() != sys::LITE3_TYPE_OBJECT {
            return None;
        }
        if self.owner.text_snapshot().is_some() {
            return self.get(key.to_str().ok()?).ok().flatten();
        }
        let offset = if let Some(keys) = self.owner.snapshot.duplicates.get(&self.offset) {
            *keys.get(key.to_str().ok()?)?
        } else {
            self.owner.doc().key_offset_cstr_at(self.offset, key).ok()?
        };
        Some(Self {
            owner: self.owner,
            offset,
        })
    }

    pub fn offset(self) -> usize {
        self.offset
    }
    pub fn kind(self) -> u8 {
        if self.owner.text_snapshot().is_some() {
            return self.owner.node(self.offset).kind;
        }
        self.owner.bytes()[self.offset]
    }
    pub fn get(self, key: &str) -> Result<Option<Self>, Error> {
        if self.kind() != sys::LITE3_TYPE_OBJECT {
            return Err(Error::new(ErrorKind::Usage).with_message("value is not an object"));
        }
        if key.contains('\0') {
            return Ok(None);
        }
        if let Some(text) = self.owner.text_snapshot() {
            let root = text.parsed.root();
            let node = root + self.offset;
            return Ok(text::find(node, key)
                .filter(|&child| node != text.meta || child != text.types)
                .map(|child| Self {
                    owner: self.owner,
                    offset: child - root,
                }));
        }
        if let Some(keys) = self.owner.snapshot.duplicates.get(&self.offset) {
            return Ok(keys.get(key).map(|&offset| Self {
                owner: self.owner,
                offset,
            }));
        }
        let mut offset = 0;
        let result = unsafe {
            sys::plasmite_lite3_lookup_span(
                self.owner.bytes().as_ptr(),
                self.owner.bytes().len(),
                self.offset,
                key.as_ptr().cast(),
                key.len(),
                &mut offset,
            )
        };
        if result == 0 {
            return Ok(Some(Self {
                owner: self.owner,
                offset,
            }));
        }
        if unsafe { sys::plasmite_lite3_last_errno() } == libc::ENOMEM {
            return Err(
                Error::new(ErrorKind::Internal).with_message("lookup key allocation failed")
            );
        }
        Ok(None)
    }
    pub fn index(self, index: u32) -> Result<Option<Self>, Error> {
        if self.kind() != sys::LITE3_TYPE_ARRAY {
            return Err(Error::new(ErrorKind::Usage).with_message("value is not an array"));
        }
        if let Some(text) = self.owner.text_snapshot() {
            let root = text.parsed.root();
            let node = unsafe { json_sys::plasmite_json_index(root + self.offset, index as usize) };
            return Ok((node != 0).then(|| Self {
                owner: self.owner,
                offset: node - root,
            }));
        }
        if index >= self.len()? as u32 {
            return Ok(None);
        }
        let mut offset = 0;
        if unsafe {
            sys::plasmite_lite3_arr_get_val_ofs(
                self.owner.bytes().as_ptr(),
                self.owner.bytes().len(),
                self.offset,
                index,
                &mut offset,
            )
        } < 0
        {
            return Err(corrupt());
        }
        Ok(Some(Self {
            owner: self.owner,
            offset,
        }))
    }
    pub fn len(self) -> Result<usize, Error> {
        if let Some(text) = self.owner.text_snapshot() {
            if !matches!(self.kind(), sys::LITE3_TYPE_ARRAY | sys::LITE3_TYPE_OBJECT) {
                return Err(corrupt());
            }
            let node = text.parsed.root() + self.offset;
            let count = unsafe { json_sys::plasmite_json_count(node) };
            if count > 1
                && let Some(keys) = self.owner.text_duplicate_keys(self.offset)?
            {
                return Ok(keys.len());
            }
            return Ok(count - usize::from(node == text.meta && text.types != 0));
        }
        if let Some(keys) = self.owner.snapshot.duplicates.get(&self.offset) {
            return Ok(keys.len());
        }
        self.owner.doc().count_at(self.offset).map(|v| v as usize)
    }
    pub fn is_empty(self) -> Result<bool, Error> {
        self.len().map(|n| n == 0)
    }
    pub fn entries(self) -> Result<Vec<(Option<&'a str>, Self)>, Error> {
        if self.owner.text_snapshot().is_some() {
            return self.iter()?.collect();
        }
        let entries = self.owner.raw_entries(self.offset)?;
        let object = self.kind() == sys::LITE3_TYPE_OBJECT;
        let duplicates = self.owner.snapshot.duplicates.get(&self.offset);
        Ok(entries
            .into_iter()
            .filter_map(|entry| {
                let key = object.then(|| unsafe {
                    std::str::from_utf8_unchecked(std::slice::from_raw_parts(
                        entry.key.cast(),
                        entry.key_len,
                    ))
                });
                if let (Some(keys), Some(key)) = (duplicates, key)
                    && keys.get(key) != Some(&entry.offset)
                {
                    return None;
                }
                Some((
                    key,
                    Self {
                        owner: self.owner,
                        offset: entry.offset,
                    },
                ))
            })
            .collect())
    }
    pub fn integer(self) -> Option<i64> {
        if self.owner.text_snapshot().is_some() {
            let node = self.owner.node(self.offset);
            return matches!(node.kind, sys::LITE3_TYPE_BOOL | sys::LITE3_TYPE_I64)
                .then_some(node.integer);
        }
        let bytes = &self.owner.bytes()[self.offset..];
        match bytes[0] {
            sys::LITE3_TYPE_I64 => Some(i64::from_ne_bytes(bytes[1..9].try_into().unwrap())),
            sys::LITE3_TYPE_BOOL => Some(i64::from(bytes[1] != 0)),
            _ => None,
        }
    }
    pub fn real(self) -> Option<f64> {
        if self.owner.text_snapshot().is_some() {
            let node = self.owner.node(self.offset);
            return (node.kind == sys::LITE3_TYPE_F64).then_some(node.real);
        }
        let bytes = &self.owner.bytes()[self.offset..];
        (bytes[0] == sys::LITE3_TYPE_F64)
            .then(|| f64::from_ne_bytes(bytes[1..9].try_into().unwrap()))
    }
    pub fn text(self) -> Option<&'a str> {
        (self.kind() == sys::LITE3_TYPE_STRING)
            .then(|| unsafe { std::str::from_utf8_unchecked(self.span().expect("string span")) })
    }
    pub fn span(self) -> Option<&'a [u8]> {
        if !matches!(self.kind(), sys::LITE3_TYPE_STRING | sys::LITE3_TYPE_BYTES) {
            return None;
        }
        let node = self.owner.node(self.offset);
        Some(unsafe { std::slice::from_raw_parts(node.text.cast(), node.text_len) })
    }
    pub fn to_json(self) -> Result<Vec<u8>, Error> {
        if self.owner.text_snapshot().is_some() {
            return serde_json::to_vec(
                &serde_json::to_value(json::Ordered {
                    value: self,
                    native_bytes: false,
                })
                .map_err(|_| corrupt())?,
            )
            .map_err(|_| corrupt());
        }
        serde_json::to_vec(&unsafe { JsonValue::from_validated(self.owner.doc(), self.offset) })
            .map_err(|_| corrupt())
    }
}

/// Sequential traversal with fixed-size native state, independent of collection size.
pub struct Entries<'a> {
    owner: &'a MessageView,
    cursor: NodeCursor,
}

pub(crate) type CursorEntry<'a> = (Option<&'a str>, usize, u32);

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
        let result = unsafe {
            if let Some(text) = owner.text_snapshot() {
                json_sys::plasmite_json_cursor_init(text.parsed.root() + offset, state, 256)
            } else {
                sys::plasmite_lite3_cursor_init(
                    owner.bytes().as_ptr(),
                    owner.bytes().len(),
                    offset,
                    state,
                    256,
                )
            }
        };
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
            let mut hash = 0;
            let state = self.state.as_mut_ptr().cast();
            let text = owner.text_snapshot();
            let result = unsafe {
                if text.is_some() {
                    json_sys::plasmite_json_cursor_next(state, &mut entry)
                } else {
                    sys::plasmite_lite3_cursor_next(
                        owner.bytes().as_ptr(),
                        owner.bytes().len(),
                        state,
                        &mut entry,
                        &mut hash,
                    )
                }
            };
            if result < 0 {
                self.done = true;
                return Err(corrupt());
            }
            if result == 0 {
                self.done = true;
                return Ok(None);
            }
            if let Some(text) = text {
                let root = text.parsed.root();
                if root + self.offset == text.meta && entry.offset == text.types {
                    continue;
                }
                entry.offset -= root;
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
            let duplicates = self
                .text_duplicates
                .as_ref()
                .or_else(|| owner.snapshot.duplicates.get(&self.offset));
            if let (Some(keys), Some(key)) = (duplicates, key)
                && keys.get(key) != Some(&entry.offset)
            {
                continue;
            }
            return Ok(Some((key, entry.offset, hash)));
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
            Ok(Some((key, offset, _))) => Some(Ok((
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

    use super::*;
    use crate::core::lite3::Lite3Buf;
    fn bytes() -> Vec<u8> {
        Lite3Buf::from_json_str(
            r#"{"meta":{"tags":[]},"data":{"metrics":{"power":7},"samples":[1,null,"x"]}}"#,
        )
        .unwrap()
        .as_slice()
        .to_vec()
    }
    #[test]
    fn json_native_capability_tracks_scalar_semantics_without_materializing() {
        for (scalar, expected) in [
            ("9007199254740991", true),
            ("-9007199254740991", true),
            ("9007199254740992", false),
            ("-9007199254740992", false),
            ("9223372036854775807", false),
            ("-0.0", true),
            ("1.25", true),
        ] {
            let encoded = Lite3Buf::from_json_str(&format!(
                r#"{{"meta":{{"tags":[]}},"data":{{"value":{scalar}}}}}"#
            ))
            .unwrap();
            let view = MessageView::from_bytes(encoded.as_slice(), 1, 2).unwrap();
            assert_eq!(view.json_native_safe(), expected, "{scalar}");
            assert_eq!(view.with_identity(2, 3, 0).json_native_safe(), expected);
        }
        let metadata = Lite3Buf::from_json_str(
            r#"{"meta":{"tags":[],"large":9223372036854775807},"data":{}}"#,
        )
        .unwrap();
        assert!(
            !MessageView::from_bytes(metadata.as_slice(), 1, 2)
                .unwrap()
                .json_native_safe()
        );
        let encoded =
            Lite3Buf::from_json_str(r#"{"meta":{"tags":[]},"data":{"value":"hello"}}"#).unwrap();
        let view = MessageView::from_bytes(encoded.as_slice(), 1, 2).unwrap();
        let offset = view.data().get("value").unwrap().unwrap().offset();
        let mut bytes = view.bytes().to_vec();
        bytes[offset] = sys::LITE3_TYPE_BYTES;
        assert!(
            !MessageView::from_owned(bytes, 1, 2, 0)
                .unwrap()
                .json_native_safe()
        );
        let mut words = vec![0u32; encoded.as_slice().len().div_ceil(4)];
        unsafe {
            std::ptr::copy_nonoverlapping(
                encoded.as_slice().as_ptr(),
                words.as_mut_ptr().cast(),
                encoded.as_slice().len(),
            );
            assert!(
                !MessageView::from_encoded_words(words, encoded.as_slice().len(), 1, 2, 0, false)
                    .json_native_safe()
            );
        }
    }
    #[test]
    fn views_keep_owned_bytes_and_natural_field_semantics() {
        let mut input = bytes();
        let view = MessageView::from_bytes(&input, 17, 22).unwrap();
        input.fill(0);
        assert_eq!(view.seq, 17);
        assert_eq!(view.bytes().as_ptr().align_offset(4), 0);
        let data = view.data();
        assert!(data.get("absent").unwrap().is_none());
        assert!(data.get("metrics\0extra").unwrap().is_none());
        assert_eq!(
            data.get("metrics")
                .unwrap()
                .unwrap()
                .get("power")
                .unwrap()
                .unwrap()
                .integer(),
            Some(7)
        );
        let samples = data.get("samples").unwrap().unwrap();
        assert_eq!(samples.len().unwrap(), 3);
        assert_eq!(
            samples.index(1).unwrap().unwrap().kind(),
            sys::LITE3_TYPE_NULL
        );
        assert_eq!(samples.index(2).unwrap().unwrap().text(), Some("x"));
        assert!(samples.index(3).unwrap().is_none());
        assert_eq!(samples.to_json().unwrap(), br#"[1,null,"x"]"#);
        assert_eq!(samples.entries().unwrap().len(), 3);
    }
    #[test]
    fn duplicate_keys_have_one_consistent_last_winner() {
        let encoded =
            Lite3Buf::from_json_str(r#"{"meta":{"tags":[]},"data":{"ab":1,"bA":2}}"#).unwrap();
        let initial = MessageView::from_bytes(encoded.as_slice(), 1, 1).unwrap();
        let entries = initial.raw_entries(initial.data().offset()).unwrap();
        let first = entries[0];
        let last = entries[1];
        let key = unsafe {
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(
                first.key.cast(),
                first.key_len,
            ))
        }
        .to_owned();
        let mut changed = initial.bytes().to_vec();
        let key_offset = last.key as usize - initial.bytes().as_ptr() as usize;
        changed[key_offset..key_offset + key.len()].copy_from_slice(key.as_bytes());
        let view = MessageView::from_owned(changed, 1, 1, 0).unwrap();
        let data = view.data();
        assert_eq!(data.len().unwrap(), 1);
        assert_eq!(data.entries().unwrap().len(), 1);
        assert_eq!(
            data.iter()
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .len(),
            1
        );
        let selected = data.get(&key).unwrap().unwrap().integer().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&data.to_json().unwrap()).unwrap();
        assert_eq!(json[&key].as_i64(), Some(selected));
        assert_eq!(*view.decoded_data().unwrap(), json);
        let message = crate::api::Message::from_view(view);
        assert_eq!(
            message.field(&key).unwrap().unwrap().integer(),
            Some(selected)
        );
        assert!(message.field("missing").unwrap().is_none());
        assert_eq!(selected, initial.node(last.offset).integer);
    }
    #[test]
    fn cursor_preserves_exact_empty_unicode_and_long_keys() {
        let long = "é".repeat(1000);
        let encoded = Lite3Buf::from_json_str(
            &serde_json::json!({"meta":{"tags":[]},"data":{"":1,"é":2,long.clone():3}}).to_string(),
        )
        .unwrap();
        let view = MessageView::from_bytes(encoded.as_slice(), 1, 2).unwrap();
        assert_eq!(view.data().get(&long).unwrap().unwrap().integer(), Some(3));
        assert_eq!(view.data().get("é").unwrap().unwrap().integer(), Some(2));
        assert_eq!(view.data().get("").unwrap().unwrap().integer(), Some(1));
        let mut keys = view
            .data()
            .iter()
            .unwrap()
            .map(|row| row.unwrap().0.unwrap().to_owned())
            .collect::<Vec<_>>();
        keys.sort();
        let mut expected = vec![String::new(), "é".to_owned(), long];
        expected.sort();
        assert_eq!(keys, expected);
    }
    #[test]
    fn canonical_duplicate_metadata_decides_message_shape() {
        // meta and mfSa share DJB2's base hash; changing the second name keeps
        // its valid quadratic-probe slot. The earlier scalar is readable but
        // the canonical final metadata object supplies the required tags.
        let encoded =
            Lite3Buf::from_json_str(r#"{"data":{},"meta":7,"mfSa":{"tags":[]}}"#).unwrap();
        let doc = Lite3DocRef::new(encoded.as_slice());
        let mut entries = vec![sys::Entry::default(); doc.count_at(0).unwrap() as usize];
        assert_eq!(
            unsafe {
                sys::plasmite_lite3_entries(
                    encoded.as_slice().as_ptr(),
                    encoded.len(),
                    0,
                    entries.as_mut_ptr(),
                    entries.len(),
                )
            },
            0
        );
        let entry = entries
            .iter()
            .find(
                |e| unsafe { std::slice::from_raw_parts(e.key.cast::<u8>(), e.key_len) } == b"mfSa",
            )
            .unwrap();
        let offset = entry.key as usize - encoded.as_slice().as_ptr() as usize;
        let mut bytes = encoded.as_slice().to_vec();
        bytes[offset..offset + 4].copy_from_slice(b"meta");
        let view = MessageView::from_owned(bytes, 1, 2, 0).unwrap();
        assert_eq!(
            view.root().get("meta").unwrap().unwrap().kind(),
            sys::LITE3_TYPE_OBJECT
        );
        assert!(view.data().is_empty().unwrap());
    }
    #[test]
    fn valid_native_collision_chains_remain_readable() {
        for prefix in ["", "sensor-", "é", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"] {
            let a = format!("{prefix}ab");
            let b = format!("{prefix}bA");
            let encoded = Lite3Buf::from_json_str(
                &serde_json::json!({"meta":{"tags":[]},"data":{a.clone():1,b.clone():2,"other":3}})
                    .to_string(),
            )
            .unwrap();
            let view = MessageView::from_bytes(encoded.as_slice(), 1, 2).unwrap();
            assert_eq!(view.data().get(&a).unwrap().unwrap().integer(), Some(1));
            assert_eq!(view.data().get(&b).unwrap().unwrap().integer(), Some(2));
            assert_eq!(view.data().len().unwrap(), 3);
        }
    }
    #[test]
    fn forged_key_index_is_corrupt_only_at_the_new_view_boundary() {
        let encoded =
            Lite3Buf::from_json_str(r#"{"meta":{"tags":[]},"data":{"a":1,"b":2}}"#).unwrap();
        let original = MessageView::from_bytes(encoded.as_slice(), 1, 2).unwrap();
        let entry = original.raw_entries(original.data().offset()).unwrap()[0];
        let mut bytes = encoded.as_slice().to_vec();
        bytes[entry.key as usize - original.bytes().as_ptr() as usize] = b'z';
        assert!(Lite3DocRef::new(&bytes).validate().is_ok());
        assert!(
            matches!(MessageView::from_owned(bytes,1,2,0),Err(e) if e.kind()==ErrorKind::Corrupt)
        );
    }
    #[test]
    fn forged_array_index_and_metadata_shape_are_corrupt() {
        let encoded = bytes();
        let original = MessageView::from_bytes(&encoded, 1, 2).unwrap();
        let samples = original.data().get("samples").unwrap().unwrap();
        let mut changed = encoded.clone();
        changed[samples.offset() + 4..samples.offset() + 8].copy_from_slice(&1u32.to_le_bytes());
        assert!(MessageView::from_owned(changed, 1, 2, 0).is_err());
        for text in [
            "[]",
            r#"{"meta":1,"data":{}}"#,
            r#"{"meta":{"tags":[1]},"data":{}}"#,
            r#"{"meta":{"tags":[]},"data":[]}"#,
        ] {
            let bad = Lite3Buf::from_json_str(text).unwrap();
            assert!(
                matches!(MessageView::from_bytes(bad.as_slice(),1,2),Err(e) if e.kind()==ErrorKind::Corrupt)
            );
        }
    }
    #[test]
    fn input_alignment_and_threaded_owner_are_explicit() {
        let encoded = bytes();
        let mut unaligned = vec![0];
        unaligned.extend_from_slice(&encoded);
        let owner = std::sync::Arc::new(MessageView::from_bytes(&unaligned[1..], 1, 2).unwrap());
        let child = owner.clone();
        drop(owner);
        std::thread::spawn(move || assert_eq!(child.data().len().unwrap(), 2))
            .join()
            .unwrap();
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
