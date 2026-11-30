//! Serialize once into the growing Lite3 writer, including custom Serde hooks.
use super::{MessageView, ValueRef};
use crate::core::{
    error::{Error, ErrorKind},
    lite3::{builder::Builder, sys},
};
use serde::ser::{self, Serialize, SerializeSeq};
use std::collections::BTreeMap;
use std::ops::Bound;

#[derive(Debug)]
pub(crate) enum CodecError {
    Other(String),
    Integer {
        value: String,
        segments: Vec<String>,
    },
}

impl CodecError {
    fn integer(value: impl ToString) -> Self {
        Self::Integer {
            value: value.to_string(),
            segments: Vec::new(),
        }
    }

    fn add_segment(&mut self, segment: &str) {
        if let Self::Integer { segments, .. } = self {
            segments.push(segment.to_owned());
        }
    }

    pub(crate) fn usage(self) -> Error {
        Error::new(ErrorKind::Usage).with_message(self.to_string())
    }
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Other(message) => f.write_str(message),
            Self::Integer { value, segments } => {
                let mut path = "/data".to_owned();
                for segment in segments.iter().rev() {
                    crate::api::feed_numbers::push_segment(&mut path, segment);
                }
                f.write_str(&crate::api::feed_numbers::integer_message(value, &path))
            }
        }
    }
}

impl std::error::Error for CodecError {}

impl ser::Error for CodecError {
    fn custom<T: std::fmt::Display>(message: T) -> Self {
        Self::Other(message.to_string())
    }
}

fn invalid(message: impl std::fmt::Display) -> CodecError {
    ser::Error::custom(message)
}
impl MessageView {
    /// Parse explicit JSON input once using the new exact integer contract.
    pub fn from_json(data: &[u8], tags: &[&str]) -> Result<Self, Error> {
        crate::api::feed_numbers::check_feed_integers(data)?;
        crate::core::lite3::ParsedJson::parse_view(data)?.encode_message_view(tags)
    }
    /// Encode native data once. Storage assigns sequence/time when appending.
    pub fn encode<T: Serialize + ?Sized>(data: &T, tags: &[&str]) -> Result<Self, Error> {
        // The writer checks shape, depth, and numbers. Text is UTF-8 and the
        // native setters preserve unique keys.
        unsafe { Self::build(data, tags)?.finish_proven() }
    }

    pub(crate) fn encode_text_value<T: Serialize + ?Sized>(
        data: &T,
        tags: &[&str],
        source: Option<&str>,
    ) -> Result<Self, Error> {
        let mut builder = JsonWriter::default();
        data.serialize(Writer {
            builder: &mut builder,
            parent: 0,
            key: Some("data"),
            depth: 1,
        })
        .map_err(CodecError::usage)?;
        builder.finish(tags, source)
    }

    pub(crate) fn encode_legacy_value(
        data: &serde_json::Value,
        tags: &[&str],
    ) -> Result<Self, Error> {
        // Use the same checked writer with the legacy generation convention.
        unsafe { Self::build(data, tags)?.finish_legacy() }
    }

    fn build<T: Serialize + ?Sized>(data: &T, tags: &[&str]) -> Result<Builder, Error> {
        let mut builder = Builder::new_without_data(tags)?;
        data.serialize(Writer {
            builder: &mut builder,
            parent: 0,
            key: Some("data"),
            depth: 1,
        })
        .map_err(CodecError::usage)?;
        Ok(builder)
    }
}
impl Serialize for ValueRef<'_> {
    fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Share the checked traversal; native bytes keep their Serde byte type.
        super::json::Ordered {
            value: *self,
            native_bytes: true,
        }
        .serialize(serializer)
    }
}
pub(crate) fn copy_serialized<T: Serialize + ?Sized>(
    builder: &mut impl ValueWriter,
    parent: usize,
    key: Option<&str>,
    value: &T,
    depth: usize,
) -> Result<(), Error> {
    value
        .serialize(Writer {
            builder,
            parent,
            key,
            depth,
        })
        .map_err(|mut error| {
            if let Some(key) = key {
                error.add_segment(key);
            }
            error.usage()
        })
}

pub(crate) trait ValueWriter {
    fn write_scalar(
        &mut self,
        parent: usize,
        key: Option<&str>,
        value: sys::ValueView,
    ) -> Result<(), CodecError>;
    fn open(&mut self, parent: usize, key: Option<&str>, array: bool) -> Result<usize, CodecError>;
    fn close(&mut self, _parent: usize) -> Result<(), CodecError> {
        Ok(())
    }
}

impl ValueWriter for Builder {
    fn write_scalar(
        &mut self,
        parent: usize,
        key: Option<&str>,
        value: sys::ValueView,
    ) -> Result<(), CodecError> {
        self.put(parent, key, value).map(|_| ()).map_err(invalid)
    }

    fn open(&mut self, parent: usize, key: Option<&str>, array: bool) -> Result<usize, CodecError> {
        self.container(parent, key, array).map_err(invalid)
    }
}

#[derive(Default)]
pub(crate) struct JsonWriter {
    data: Vec<u8>,
    path: String,
    types: BTreeMap<String, String>,
    containers: Vec<JsonContainer>,
}

struct JsonContainer {
    path_len: usize,
    count: usize,
    array: bool,
}

impl JsonWriter {
    pub(crate) fn finish(self, tags: &[&str], source: Option<&str>) -> Result<MessageView, Error> {
        let raw: &serde_json::value::RawValue = serde_json::from_slice(&self.data)
            .map_err(|error| Error::new(ErrorKind::Usage).with_source(error))?;
        MessageView::from_typed_json_bytes(
            raw,
            tags.iter().map(|tag| (*tag).to_owned()).collect(),
            source.map(str::to_owned),
            None,
            self.types,
        )
    }

    fn start_value(&mut self, parent: usize, key: Option<&str>) -> Result<usize, CodecError> {
        let path_len = self.path.len();
        if parent == 0 {
            self.path.push_str("/data");
            return Ok(path_len);
        }
        let container = &mut self.containers[parent - 1];
        if container.count > 0 {
            self.data.push(b',');
        }
        match key {
            Some(key) => {
                if key.contains('\0') {
                    return Err(invalid("key contains NUL"));
                }
                serde_json::to_writer(&mut self.data, key).map_err(invalid)?;
                self.data.push(b':');
                crate::api::feed_numbers::push_segment(&mut self.path, key);
                self.clear_replaced_types();
            }
            None => {
                use std::fmt::Write;
                write!(&mut self.path, "/{}", container.count).expect("write to String");
            }
        }
        self.containers[parent - 1].count += 1;
        Ok(path_len)
    }

    fn clear_replaced_types(&mut self) {
        if self.types.is_empty() {
            return;
        }
        self.types.remove(self.path.as_str());
        self.path.push('/');
        let prefix = self.path.as_str();
        if self
            .types
            .range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
            .next()
            .is_some_and(|(path, _)| path.starts_with(prefix))
        {
            self.types.retain(|path, _| !path.starts_with(prefix));
        }
        self.path.pop();
    }
}

impl ValueWriter for JsonWriter {
    fn write_scalar(
        &mut self,
        parent: usize,
        key: Option<&str>,
        value: sys::ValueView,
    ) -> Result<(), CodecError> {
        let path_len = self.start_value(parent, key)?;
        let output = &mut self.data;
        match value.kind {
            sys::LITE3_TYPE_NULL => output.extend_from_slice(b"null"),
            sys::LITE3_TYPE_BOOL => {
                serde_json::to_writer(output, &(value.integer != 0)).map_err(invalid)?;
            }
            sys::LITE3_TYPE_I64 => {
                serde_json::to_writer(output, &value.integer).map_err(invalid)?
            }
            sys::LITE3_TYPE_F64 => serde_json::to_writer(output, &value.real).map_err(invalid)?,
            sys::LITE3_TYPE_STRING | sys::LITE3_TYPE_BYTES => {
                // Writer borrows these bytes for the duration of this call.
                let bytes =
                    unsafe { std::slice::from_raw_parts(value.text.cast(), value.text_len) };
                if value.kind == sys::LITE3_TYPE_STRING {
                    let text = std::str::from_utf8(bytes).map_err(invalid)?;
                    serde_json::to_writer(output, text).map_err(invalid)?;
                } else {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    serde_json::to_writer(output, &STANDARD.encode(bytes)).map_err(invalid)?;
                    self.types
                        .insert(self.path.clone(), "bytes/base64".to_owned());
                }
            }
            _ => unreachable!("Writer only supplies scalar kinds"),
        }
        self.path.truncate(path_len);
        Ok(())
    }

    fn open(&mut self, parent: usize, key: Option<&str>, array: bool) -> Result<usize, CodecError> {
        let path_len = self.start_value(parent, key)?;
        self.data.push(if array { b'[' } else { b'{' });
        self.containers.push(JsonContainer {
            path_len,
            count: 0,
            array,
        });
        Ok(self.containers.len())
    }

    fn close(&mut self, parent: usize) -> Result<(), CodecError> {
        if parent != self.containers.len() {
            return Err(invalid("unclosed JSON container"));
        }
        let container = self.containers.pop().expect("open container");
        self.path.truncate(container.path_len);
        self.data.push(if container.array { b']' } else { b'}' });
        Ok(())
    }
}

struct Writer<'a, W> {
    builder: &'a mut W,
    parent: usize,
    key: Option<&'a str>,
    depth: usize,
}
impl<'a, W: ValueWriter> Writer<'a, W> {
    fn put(self, value: sys::ValueView) -> Result<(), CodecError> {
        if self.parent == 0 && self.key == Some("data") {
            return Err(invalid("data must be object"));
        }
        self.builder.write_scalar(self.parent, self.key, value)
    }
    fn container(self, array: bool) -> Result<Compound<'a, W>, CodecError> {
        if array && self.parent == 0 && self.key == Some("data") {
            return Err(invalid("data must be object"));
        }
        if self.depth >= 32 {
            return Err(invalid("container nesting exceeds limit"));
        }
        let parent = self.builder.open(self.parent, self.key, array)?;
        Ok(Compound {
            builder: self.builder,
            parent,
            depth: self.depth + 1,
            key: None,
            index: 0,
            variant: None,
            outer: None,
        })
    }
    fn variant(self, variant: &'static str, array: bool) -> Result<Compound<'a, W>, CodecError> {
        let mut outer = self.container(false)?;
        let depth = outer.depth;
        if depth >= 32 {
            return Err(invalid("container nesting exceeds limit"));
        }
        let parent = outer.builder.open(outer.parent, Some(variant), array)?;
        outer.outer = Some(outer.parent);
        outer.parent = parent;
        outer.depth += 1;
        outer.variant = Some(variant);
        Ok(outer)
    }
}
struct Compound<'a, W> {
    builder: &'a mut W,
    parent: usize,
    depth: usize,
    key: Option<MapKey>,
    index: usize,
    variant: Option<&'static str>,
    outer: Option<usize>,
}
impl<W: ValueWriter> Compound<'_, W> {
    fn finish(self) -> Result<(), CodecError> {
        if self.key.is_some() {
            return Err(invalid("map key has no value"));
        }
        self.builder.close(self.parent)?;
        if let Some(outer) = self.outer {
            self.builder.close(outer)?;
        }
        Ok(())
    }

    fn child<T: Serialize + ?Sized>(
        &mut self,
        key: Option<&str>,
        value: &T,
    ) -> Result<(), CodecError> {
        let result = value.serialize(Writer {
            builder: self.builder,
            parent: self.parent,
            key,
            depth: self.depth,
        });
        let result = result.map_err(|mut error| {
            if let Some(key) = key {
                error.add_segment(key);
            } else if matches!(error, CodecError::Integer { .. }) {
                error.add_segment(&self.index.to_string());
            }
            if let Some(variant) = self.variant {
                error.add_segment(variant);
            }
            error
        });
        if key.is_none() {
            self.index += 1;
        }
        result
    }
}
impl<'a, W: ValueWriter> ser::Serializer for Writer<'a, W> {
    type Ok = ();
    type Error = CodecError;
    type SerializeSeq = Compound<'a, W>;
    type SerializeTuple = Compound<'a, W>;
    type SerializeTupleStruct = Compound<'a, W>;
    type SerializeTupleVariant = Compound<'a, W>;
    type SerializeMap = Compound<'a, W>;
    type SerializeStruct = Compound<'a, W>;
    type SerializeStructVariant = Compound<'a, W>;
    fn serialize_bool(self, value: bool) -> Result<(), CodecError> {
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_BOOL,
            integer: i64::from(value),
            ..Default::default()
        })
    }
    fn serialize_i8(self, value: i8) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_i16(self, value: i16) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_i32(self, value: i32) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_i64(self, value: i64) -> Result<(), CodecError> {
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_I64,
            integer: value,
            ..Default::default()
        })
    }
    fn serialize_i128(self, value: i128) -> Result<(), CodecError> {
        self.serialize_i64(value.try_into().map_err(|_| CodecError::integer(value))?)
    }
    fn serialize_u8(self, value: u8) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_u16(self, value: u16) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_u32(self, value: u32) -> Result<(), CodecError> {
        self.serialize_i64(value.into())
    }
    fn serialize_u64(self, value: u64) -> Result<(), CodecError> {
        self.serialize_i64(value.try_into().map_err(|_| CodecError::integer(value))?)
    }
    fn serialize_u128(self, value: u128) -> Result<(), CodecError> {
        self.serialize_i64(value.try_into().map_err(|_| CodecError::integer(value))?)
    }
    fn serialize_f32(self, value: f32) -> Result<(), CodecError> {
        self.serialize_f64(value.into())
    }
    fn serialize_f64(self, value: f64) -> Result<(), CodecError> {
        if !value.is_finite() {
            return Err(invalid("number must be finite"));
        }
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_F64,
            real: value,
            ..Default::default()
        })
    }
    fn serialize_char(self, value: char) -> Result<(), CodecError> {
        self.serialize_str(value.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, value: &str) -> Result<(), CodecError> {
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_STRING,
            text: value.as_ptr().cast(),
            text_len: value.len(),
            ..Default::default()
        })
    }
    fn serialize_bytes(self, value: &[u8]) -> Result<(), CodecError> {
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_BYTES,
            text: value.as_ptr().cast(),
            text_len: value.len(),
            ..Default::default()
        })
    }
    fn serialize_none(self) -> Result<(), CodecError> {
        self.serialize_unit()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), CodecError> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), CodecError> {
        self.put(sys::ValueView {
            kind: sys::LITE3_TYPE_NULL,
            ..Default::default()
        })
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), CodecError> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), CodecError> {
        self.serialize_str(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), CodecError> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), CodecError> {
        let mut object = self.container(false)?;
        object.child(Some(variant), value)?;
        object.finish()
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, CodecError> {
        self.container(true)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, CodecError> {
        self.container(true)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, CodecError> {
        self.container(true)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, CodecError> {
        self.variant(variant, true)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, CodecError> {
        self.container(false)
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, CodecError> {
        self.container(false)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, CodecError> {
        self.variant(variant, false)
    }
}
impl<W: ValueWriter> ser::SerializeSeq for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), CodecError> {
        self.child(None, value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeTuple for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), CodecError> {
        SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeTupleStruct for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), CodecError> {
        self.child(None, value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeTupleVariant for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), CodecError> {
        self.child(None, value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeMap for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), CodecError> {
        if self.key.is_some() {
            return Err(invalid("map key has no value"));
        }
        self.key = Some(key.serialize(KeySerializer)?);
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), CodecError> {
        let key = self
            .key
            .take()
            .ok_or_else(|| invalid("map value has no key"))?;
        self.child(Some(key.as_str()), value)
    }
    fn serialize_entry<K: Serialize + ?Sized, V: Serialize + ?Sized>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), CodecError> {
        let key = key.serialize(KeySerializer)?;
        self.child(Some(key.as_str()), value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeStruct for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), CodecError> {
        self.child(Some(key), value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}
impl<W: ValueWriter> ser::SerializeStructVariant for Compound<'_, W> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), CodecError> {
        self.child(Some(key), value)
    }
    fn end(self) -> Result<(), CodecError> {
        self.finish()
    }
}

// Keep short serialized map keys owned until their hook returns, without
// allocating. This preserves key-hook/value-hook ordering for custom types.
enum MapKey {
    Inline { bytes: [u8; 64], len: u8 },
    Heap(String),
}
impl MapKey {
    fn text(value: &str) -> Self {
        if value.len() < 64 {
            let mut bytes = [0; 64];
            bytes[..value.len()].copy_from_slice(value.as_bytes());
            Self::Inline {
                bytes,
                len: value.len() as u8,
            }
        } else {
            Self::Heap(value.to_owned())
        }
    }
    fn as_str(&self) -> &str {
        match self {
            // Only complete UTF-8 strings enter the inline buffer.
            Self::Inline { bytes, len } => unsafe {
                std::str::from_utf8_unchecked(&bytes[..usize::from(*len)])
            },
            Self::Heap(value) => value,
        }
    }
    fn formatted<T: std::fmt::Display + ?Sized>(value: &T) -> Result<Self, CodecError> {
        use std::fmt::Write as _;
        let mut key = Self::text("");
        write!(&mut key, "{value}").map_err(invalid)?;
        Ok(key)
    }
}
impl std::fmt::Write for MapKey {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        match self {
            Self::Inline { bytes, len } if value.len() < 64 - usize::from(*len) => {
                let start = usize::from(*len);
                bytes[start..start + value.len()].copy_from_slice(value.as_bytes());
                *len += value.len() as u8;
            }
            Self::Inline { .. } => {
                let mut buffer = String::with_capacity(self.as_str().len() + value.len());
                buffer.push_str(self.as_str());
                buffer.push_str(value);
                *self = Self::Heap(buffer);
            }
            Self::Heap(buffer) => buffer.push_str(value),
        }
        Ok(())
    }
}
struct KeySerializer;
macro_rules! key_number {
    ($($name:ident: $kind:ty),* $(,)?) => { $(fn $name(self, value: $kind) -> Result<MapKey, CodecError> { MapKey::formatted(&value) })* };
}
macro_rules! invalid_key {
    ($name:ident($($arg:ident: $ty:ty),* $(,)?) -> $out:ty) => {
        fn $name(self, $(_: $ty),*) -> Result<$out, CodecError> { Err(invalid("map key must be a string or scalar")) }
    };
}
impl ser::Serializer for KeySerializer {
    type Ok = MapKey;
    type Error = CodecError;
    type SerializeSeq = ser::Impossible<MapKey, CodecError>;
    type SerializeTuple = Self::SerializeSeq;
    type SerializeTupleStruct = Self::SerializeSeq;
    type SerializeTupleVariant = Self::SerializeSeq;
    type SerializeMap = Self::SerializeSeq;
    type SerializeStruct = Self::SerializeSeq;
    type SerializeStructVariant = Self::SerializeSeq;
    key_number!(serialize_bool: bool, serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64, serialize_i128: i128, serialize_u8: u8, serialize_u16: u16, serialize_u32: u32, serialize_u64: u64, serialize_u128: u128, serialize_char: char);
    fn serialize_f32(self, value: f32) -> Result<MapKey, CodecError> {
        if value.is_finite() {
            serde_json::to_string(&value)
                .map(MapKey::Heap)
                .map_err(invalid)
        } else {
            Err(invalid("map key must be finite"))
        }
    }
    fn serialize_f64(self, value: f64) -> Result<MapKey, CodecError> {
        if value.is_finite() {
            serde_json::to_string(&value)
                .map(MapKey::Heap)
                .map_err(invalid)
        } else {
            Err(invalid("map key must be finite"))
        }
    }
    fn collect_str<T: std::fmt::Display + ?Sized>(self, value: &T) -> Result<MapKey, CodecError> {
        MapKey::formatted(value)
    }
    fn serialize_str(self, value: &str) -> Result<MapKey, CodecError> {
        Ok(MapKey::text(value))
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<MapKey, CodecError> {
        Ok(MapKey::text(variant))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<MapKey, CodecError> {
        value.serialize(self)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<MapKey, CodecError> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<MapKey, CodecError> {
        Err(invalid("enum map key is unsupported"))
    }
    invalid_key!(serialize_bytes(value: &[u8]) -> MapKey);
    invalid_key!(serialize_none() -> MapKey);
    invalid_key!(serialize_unit() -> MapKey);
    invalid_key!(serialize_unit_struct(name: &'static str) -> MapKey);
    invalid_key!(serialize_seq(len: Option<usize>) -> Self::SerializeSeq);
    invalid_key!(serialize_tuple(len: usize) -> Self::SerializeTuple);
    invalid_key!(
        serialize_tuple_struct(name: &'static str, len: usize) -> Self::SerializeTupleStruct
    );
    invalid_key!(
        serialize_tuple_variant(
            name: &'static str,
            index: u32,
            variant: &'static str,
            len: usize,
        ) -> Self::SerializeTupleVariant
    );
    invalid_key!(serialize_map(len: Option<usize>) -> Self::SerializeMap);
    invalid_key!(serialize_struct(name: &'static str, len: usize) -> Self::SerializeStruct);
    invalid_key!(
        serialize_struct_variant(
            name: &'static str,
            index: u32,
            variant: &'static str,
            len: usize,
        ) -> Self::SerializeStructVariant
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, collections::BTreeMap};
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    enum Mode {
        Idle,
        Active { count: i64 },
        Pair(i16, i16),
        Label(String),
    }
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Record {
        name: String,
        values: Vec<i64>,
        optional: Option<bool>,
        mode: Mode,
        keys: BTreeMap<i32, String>,
    }
    #[test]
    fn typed_roundtrips_and_json_shapes_match() {
        for mode in [
            Mode::Idle,
            Mode::Active { count: i64::MIN },
            Mode::Pair(-2, 3),
            Mode::Label("a\0b".into()),
        ] {
            let record = Record {
                name: "sensor".into(),
                values: vec![i64::MIN, 0, i64::MAX],
                optional: None,
                mode,
                keys: BTreeMap::from([(7, "seven".into())]),
            };
            for view in [
                MessageView::encode(&record, &["sensor\0tag"]).unwrap(),
                MessageView::encode_text_value(&record, &["sensor\0tag"], None).unwrap(),
            ] {
                assert_eq!(view.data().decode::<Record>().unwrap(), record);
                assert_eq!(
                    view.data().decode::<serde_json::Value>().unwrap(),
                    serde_json::to_value(&record).unwrap()
                );
            }
        }
    }
    #[test]
    fn short_and_long_keys_keep_the_same_values() {
        let input = BTreeMap::from([
            (String::new(), 0),
            ("x".repeat(63), 1),
            ("x".repeat(64), 2),
            ("é".repeat(31), 3),
            ("é".repeat(32), 4),
            ("long".repeat(5000), 5),
        ]);
        let view = MessageView::encode(&input, &[]).unwrap();
        assert_eq!(
            view.data().decode::<BTreeMap<String, i64>>().unwrap(),
            input
        );
    }
    #[test]
    fn key_hook_finishes_before_value_hook() {
        use serde::ser::SerializeMap as _;
        use std::cell::RefCell;
        struct KeyHook<'a>(&'a RefCell<Vec<&'static str>>);
        impl Serialize for KeyHook<'_> {
            fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.borrow_mut().push("key-start");
                let result = serializer.serialize_str("name");
                self.0.borrow_mut().push("key-end");
                result
            }
        }
        struct ValueHook<'a>(&'a RefCell<Vec<&'static str>>);
        impl Serialize for ValueHook<'_> {
            fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.borrow_mut().push("value");
                serializer.serialize_i64(7)
            }
        }
        struct Input<'a>(&'a RefCell<Vec<&'static str>>);
        impl Serialize for Input<'_> {
            fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(&KeyHook(self.0), &ValueHook(self.0))?;
                map.end()
            }
        }
        let events = RefCell::new(Vec::new());
        let view = MessageView::encode(&Input(&events), &[]).unwrap();
        assert_eq!(*events.borrow(), ["key-start", "key-end", "value"]);
        assert_eq!(view.data().get("name").unwrap().unwrap().integer(), Some(7));
    }
    #[test]
    fn explicit_json_records_safe_conversion_during_encoding() {
        for (number, safe) in [
            ("9007199254740991", true),
            ("9007199254740992", false),
            ("-9007199254740992", false),
            ("9223372036854775807", false),
            ("1e20", true),
            ("-0.0", true),
        ] {
            let json = format!("{{\"n\":{number}}}");
            let view = MessageView::from_json(json.as_bytes(), &[]).unwrap();
            assert_eq!(view.json_native_safe(), safe, "{number}");
            assert!(view.retained_bytes() >= view.bytes().len());
            let forwarded = view.with_identity(2, 3, 0);
            assert_eq!(forwarded.retained_bytes(), view.retained_bytes());
            assert_eq!(forwarded.bytes().as_ptr(), view.bytes().as_ptr());
        }
        assert_eq!(
            unsafe { crate::abi_views::pls_view_retained_bytes(std::ptr::null()) },
            0
        );
    }
    struct Counted<'a> {
        calls: &'a Cell<usize>,
        text: &'a str,
    }
    impl Serialize for Counted<'_> {
        fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            self.calls.set(self.calls.get() + 1);
            serializer.serialize_str(self.text)
        }
    }
    #[test]
    fn growth_does_not_replay_hooks() {
        let text = "x".repeat(128 * 1024);
        let calls = Cell::new(0);
        let map = BTreeMap::from([
            (
                "first",
                Counted {
                    calls: &calls,
                    text: &text,
                },
            ),
            (
                "second",
                Counted {
                    calls: &calls,
                    text: &text,
                },
            ),
        ]);
        let view = MessageView::encode(&map, &[]).unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(
            view.data().get("second").unwrap().unwrap().text(),
            Some(text.as_str())
        );
    }
    #[test]
    fn invalid_native_values_and_nesting_fail() {
        assert!(MessageView::encode(&BTreeMap::from([("n", f64::INFINITY)]), &[]).is_err());
        assert!(MessageView::encode(&BTreeMap::from([("n", u64::MAX)]), &[]).is_err());
        assert!(MessageView::encode(&BTreeMap::from([("bad\0key", 1)]), &[]).is_err());
        assert_eq!(
            MessageView::encode(&vec![1, 2], &[]).err().unwrap().kind(),
            ErrorKind::Usage
        );
        let mut value = serde_json::json!(0);
        for _ in 0..32 {
            value = serde_json::json!({"x":value});
        }
        assert!(MessageView::encode(&value, &[]).is_err());
        let view = MessageView::encode(&BTreeMap::from([("zero", -0.0_f64)]), &[]).unwrap();
        assert_eq!(
            view.data()
                .get("zero")
                .unwrap()
                .unwrap()
                .real()
                .unwrap()
                .to_bits(),
            (-0.0_f64).to_bits()
        );
    }
    struct Blob<'a>(&'a [u8]);
    impl Serialize for Blob<'_> {
        fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_bytes(self.0)
        }
    }
    #[test]
    fn native_bytes_remain_bytes() {
        let bytes = b"\0raw\xff";
        let view = MessageView::encode(&BTreeMap::from([("blob", Blob(bytes))]), &[]).unwrap();
        let decoded: &[u8] = view.data().get("blob").unwrap().unwrap().decode().unwrap();
        assert_eq!(decoded, bytes);
    }

    #[test]
    fn native_json_byte_markers_follow_the_final_value_and_escaping() {
        use serde::ser::SerializeMap;
        struct Repeated;
        impl Serialize for Repeated {
            fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("a", &BTreeMap::from([("old", Blob(b"old"))]))?;
                map.serialize_entry("a-", &vec![BTreeMap::from([("/~", Blob(b"kept"))])])?;
                map.serialize_entry("a", &"replacement")?;
                map.end()
            }
        }
        let view = MessageView::encode_text_value(&Repeated, &["sensor"], Some("source")).unwrap();
        assert_eq!(
            view.data().get("a").unwrap().unwrap().text(),
            Some("replacement")
        );
        assert_eq!(view.source(), Some("source"));
        let byte_field = view
            .data()
            .get("a-")
            .unwrap()
            .unwrap()
            .index(0)
            .unwrap()
            .unwrap()
            .get("/~")
            .unwrap()
            .unwrap();
        assert_eq!(byte_field.span().unwrap(), b"kept");
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;
    use crate::api::{AppendOptions, Durability, Pool, PoolApiExt, PoolOptions};
    #[test]
    fn native_append_and_forward_share_an_independent_encoding() {
        let temp = tempfile::tempdir().unwrap();
        let mut pool = Pool::create(
            temp.path().join("typed.plasmite"),
            PoolOptions::new(1024 * 1024),
        )
        .unwrap();
        let options = AppendOptions::new(19, Durability::Fast);
        let first = pool
            .append_value(
                &serde_json::json!({"n":7,"text":"sensor"}),
                &["first"],
                options,
            )
            .unwrap();
        assert_eq!(first.seq, 1);
        assert_eq!(first.time, 19);
        assert!(first.json_native_safe());
        let second = pool
            .append_view(&first, AppendOptions::new(23, Durability::Fast))
            .unwrap();
        assert_eq!(second.seq, 2);
        assert_eq!(second.time, 23);
        assert_eq!(first.bytes().as_ptr(), second.bytes().as_ptr());
        let read = pool.get_view(2).unwrap();
        assert_eq!(
            read.data()
                .get("n")
                .unwrap()
                .unwrap()
                .decode::<i64>()
                .unwrap(),
            7
        );
        let changed = MessageView::encode(&first.data(), &["changed"]).unwrap();
        assert_eq!(
            changed.data().to_json().unwrap(),
            first.data().to_json().unwrap()
        );
        assert_eq!(
            changed
                .root()
                .get("meta")
                .unwrap()
                .unwrap()
                .get("tags")
                .unwrap()
                .unwrap()
                .index(0)
                .unwrap()
                .unwrap()
                .text(),
            Some("changed")
        );
        let count = pool.bounds().unwrap().newest_seq;
        assert!(
            pool.append_value(&serde_json::json!({"bad\0key":1}), &[], options)
                .is_err()
        );
        assert_eq!(pool.bounds().unwrap().newest_seq, count);
        drop(pool);
        assert_eq!(
            first.data().get("text").unwrap().unwrap().text(),
            Some("sensor")
        );
    }
}
