//! Parse and inspect immutable JSON documents using yyjson.
use crate::core::error::{Error, ErrorKind};

pub(crate) mod sys;
pub(crate) mod text_base64;
mod value;
pub(crate) use value::JsonValue;

pub(crate) const MAX_JSON_BYTES: usize = 256 * 1024 * 1024;

// YYJSON_READ_NOFLAG gives the document its own storage; it borrows no input.
// The document is immutable after parsing and frees through the matching C allocator.
pub(crate) struct ParsedJson {
    pub(super) ptr: std::ptr::NonNull<std::ffi::c_void>,
    pub(super) source_len: usize,
    pub(super) values: usize,
}

// SAFETY: parsing finishes all mutations before returning. Reading nodes has
// no shared mutable state, and the last owner frees the private allocation.
unsafe impl Send for ParsedJson {}
unsafe impl Sync for ParsedJson {}

impl Drop for ParsedJson {
    fn drop(&mut self) {
        unsafe { sys::plasmite_json_doc_free(self.ptr.as_ptr()) };
    }
}

impl ParsedJson {
    pub(crate) fn parse(input: &[u8]) -> Result<Self, Error> {
        Self::parse_with(input, false)
    }
    pub(crate) fn parse_view(input: &[u8]) -> Result<Self, Error> {
        Self::parse_with(input, true)
    }
    fn parse_with(input: &[u8], strict: bool) -> Result<Self, Error> {
        #[cfg(test)]
        crate::core::lite3::record_json_parse();
        let mut values = 0;
        let ptr = std::ptr::NonNull::new(unsafe {
            if strict {
                sys::plasmite_json_parse_view(input.as_ptr().cast(), input.len(), &mut values)
            } else {
                sys::plasmite_json_parse(input.as_ptr().cast(), input.len(), &mut values)
            }
        })
        .ok_or_else(|| {
            // The pinned parser rejects unescaped control bytes in strings
            // and requires a complete document. Scan only to keep the
            // specific error for a raw NUL when parsing fails.
            if input.contains(&0) {
                Error::new(ErrorKind::Usage).with_message("json contains null")
            } else {
                Error::new(ErrorKind::Usage).with_message("invalid JSON")
            }
        })?;
        Ok(Self {
            ptr,
            source_len: input.len(),
            values,
        })
    }

    pub(crate) fn node_bytes(&self) -> usize {
        unsafe { sys::plasmite_json_node_count_bytes(self.ptr.as_ptr()) }
    }

    pub(crate) fn root(&self) -> usize {
        unsafe { sys::plasmite_json_root(self.ptr.as_ptr()) }
    }

    pub(crate) fn value(&self) -> JsonValue<'_> {
        JsonValue::from_parsed(self)
    }
}
