//! Build a JSON message from the C ABI and binding input descriptors.
#![allow(clippy::result_large_err)] // Keep the shared structured Error ABI.
#[cfg(not(target_arch = "wasm32"))]
use crate::abi::{borrow_pool, pls_pool};
use crate::abi::{fail, pls_error};
#[cfg(not(target_arch = "wasm32"))]
use crate::abi::{pls_feed_options, pls_feed_receipt};
#[cfg(not(target_arch = "wasm32"))]
use crate::abi_remote::PoolHandle;
#[cfg(not(target_arch = "wasm32"))]
use crate::abi_views::{pls_message_view, publish};
#[cfg(not(target_arch = "wasm32"))]
use crate::api::{Durability, FeedReceipt};
use crate::core::error::{Error, ErrorKind};
use crate::core::json::sys;
use crate::view::{CodecError, JsonWriter, MessageView, ValueWriter};
use std::collections::HashMap;
use std::sync::Arc;

#[allow(non_camel_case_types)]
pub struct pls_builder {
    value: Option<Builder>,
    #[cfg(not(target_arch = "wasm32"))]
    prepared: Option<PreparedInput>,
}
impl pls_builder {
    pub(crate) fn take_view(&mut self) -> Result<crate::view::MessageView, Error> {
        self.take()?.finish()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn prepared(input: PreparedInput) -> Self {
        Self {
            value: None,
            prepared: Some(input),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn take_prepared(&mut self) -> Result<PreparedInput, Error> {
        if let Some(input) = self.prepared.take() {
            return Ok(input);
        }
        let builder = self.take()?;
        Ok(PreparedInput::Writer(builder.serialize()?, builder.tags))
    }

    fn take(&mut self) -> Result<Builder, Error> {
        self.value
            .take()
            .ok_or_else(|| usage("builder already finished"))
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum PreparedInput {
    Writer(JsonWriter, Vec<String>),
    View(MessageView),
}

#[cfg(not(target_arch = "wasm32"))]
impl PreparedInput {
    fn finish_body(self, source: Option<&str>) -> Result<Vec<u8>, Error> {
        match self {
            Self::Writer(writer, tags) => writer.finish_builder_body(tags, source),
            Self::View(view) => {
                let view = Self::apply_source(view, source)?;
                view.encode_text_body()
            }
        }
    }

    fn finish_view(self, source: Option<&str>) -> Result<MessageView, Error> {
        match self {
            Self::Writer(writer, tags) => {
                let tags = tags.iter().map(String::as_str).collect::<Vec<_>>();
                writer.finish(&tags, source)
            }
            Self::View(view) => Self::apply_source(view, source),
        }
    }

    fn apply_source(view: MessageView, source: Option<&str>) -> Result<MessageView, Error> {
        if let Some(source) = source {
            view.with_source(source)
        } else {
            Ok(view)
        }
    }
}

#[repr(C)]
pub struct Text {
    pub(crate) data: *const u8,
    pub(crate) len: usize,
}
#[repr(C)]
pub struct Input {
    pub(crate) kind: u32,
    pub(crate) integer: i64,
    pub(crate) real: f64,
    pub(crate) bytes: *const u8,
    pub(crate) len: usize,
}
fn usage(message: &str) -> Error {
    Error::new(ErrorKind::Usage).with_message(message)
}
enum Entry {
    Scalar(Scalar),
    Container(usize),
}

struct Scalar {
    kind: u8,
    integer: i64,
    real: f64,
    text: Vec<u8>,
}

struct Container {
    depth: usize,
    array: bool,
    values: Vec<(Option<Arc<str>>, Entry)>,
    keys: HashMap<Arc<str>, usize>,
}

impl Container {
    fn new(depth: usize, array: bool) -> Self {
        Self {
            depth,
            array,
            values: Vec::new(),
            keys: HashMap::new(),
        }
    }

    fn insert(&mut self, key: Option<&str>, value: Entry) -> Result<(), CodecError> {
        if key.is_some_and(|key| key.contains('\0')) {
            return Err(CodecError::Other("key contains NUL".into()));
        }
        match key {
            None if self.array => self.values.push((None, value)),
            Some(key) if !self.array => {
                if let Some(&index) = self.keys.get(key) {
                    self.values[index].1 = value;
                } else {
                    let key: Arc<str> = key.into();
                    self.keys.insert(key.clone(), self.values.len());
                    self.values.push((Some(key), value));
                }
            }
            _ => return Err(CodecError::Other("invalid key for parent container".into())),
        }
        Ok(())
    }
}

struct Builder {
    tags: Vec<String>,
    containers: Vec<Container>,
}

impl Builder {
    const DATA: usize = 1;

    fn new(tags: Vec<String>) -> Self {
        Self {
            tags,
            containers: vec![Container::new(1, false)],
        }
    }

    fn container(&self, parent: usize) -> Result<&Container, CodecError> {
        self.containers
            .get(parent.wrapping_sub(1))
            .ok_or_else(|| CodecError::Other("invalid parent node".into()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn fits_inline(&self) -> bool {
        const BUDGET: usize = 4 * 1024;
        if self.containers.len() > BUDGET / 32 {
            return false;
        }
        let tags = self.tags.iter().map(|tag| tag.len().saturating_add(8));
        // A shallow text payload can be copied and checked inline without
        // raising the budget for walking many values or encoding byte fields.
        let mut text_allowance = if self.containers.len() == 1 {
            16 * 1024
        } else {
            0
        };
        let entries = self
            .containers
            .iter()
            .flat_map(|container| container.values.iter())
            .map(|(key, entry)| {
                let text = match entry {
                    Entry::Scalar(value) if value.kind == sys::TYPE_STRING => {
                        let covered = text_allowance.min(value.text.len());
                        text_allowance -= covered;
                        value.text.len() - covered
                    }
                    Entry::Scalar(value) => value.text.len(),
                    Entry::Container(_) => 0,
                };
                32_usize
                    .saturating_add(key.as_ref().map_or(0, |key| key.len()))
                    .saturating_add(text)
            });
        tags.chain(entries)
            .try_fold(0, |used, charge| {
                (charge <= BUDGET - used).then(|| used + charge)
            })
            .is_some()
    }

    fn finish(self) -> Result<MessageView, Error> {
        let output = self.serialize()?;
        let tags = self.tags.iter().map(String::as_str).collect::<Vec<_>>();
        output.finish(&tags, None)
    }

    fn serialize(&self) -> Result<JsonWriter, Error> {
        let mut output = JsonWriter::default();
        let data = output
            .open(0, Some("data"), false)
            .map_err(CodecError::usage)?;
        self.write_children(Self::DATA, &mut output, data)
            .map_err(CodecError::usage)?;
        output.close(data).map_err(CodecError::usage)?;
        Ok(output)
    }

    fn write_children(
        &self,
        parent: usize,
        output: &mut JsonWriter,
        target: usize,
    ) -> Result<(), CodecError> {
        for (key, value) in &self.container(parent)?.values {
            match value {
                Entry::Scalar(value) => output.write_scalar(
                    target,
                    key.as_deref(),
                    sys::ValueView {
                        kind: value.kind,
                        integer: value.integer,
                        real: value.real,
                        text: value.text.as_ptr().cast(),
                        text_len: value.text.len(),
                    },
                )?,
                Entry::Container(child) => {
                    let node =
                        output.open(target, key.as_deref(), self.container(*child)?.array)?;
                    self.write_children(*child, output, node)?;
                    output.close(node)?;
                }
            }
        }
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
        self.container(parent)?;
        let text = if matches!(value.kind, sys::TYPE_STRING | sys::TYPE_BYTES) {
            // The writing API borrows a checked slice for this call.
            unsafe { std::slice::from_raw_parts(value.text.cast(), value.text_len) }.to_vec()
        } else {
            Vec::new()
        };
        self.containers[parent - 1].insert(
            key,
            Entry::Scalar(Scalar {
                kind: value.kind,
                integer: value.integer,
                real: value.real,
                text,
            }),
        )
    }

    fn open(&mut self, parent: usize, key: Option<&str>, array: bool) -> Result<usize, CodecError> {
        let depth = self.container(parent)?.depth + 1;
        if depth >= 32 {
            return Err(CodecError::Other("container nesting exceeds limit".into()));
        }
        let child = self.containers.len() + 1;
        self.containers[parent - 1].insert(key, Entry::Container(child))?;
        self.containers.push(Container::new(depth, array));
        Ok(child)
    }
}

unsafe fn span<'a>(data: *const u8, len: usize) -> Result<&'a [u8], Error> {
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() || len > isize::MAX as usize {
        return Err(usage("invalid input span"));
    }
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}
fn text(bytes: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(bytes).map_err(|_| usage("input is not UTF-8"))
}
fn finish(result: Result<(), Error>, err: *mut *mut pls_error) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => fail(err, e),
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_builder_new(
    tags: *const Text,
    count: usize,
    out: *mut *mut pls_builder,
    data_node: *mut usize,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            if out.is_null()
                || data_node.is_null()
                || (count > 0 && tags.is_null())
                || count > isize::MAX as usize / size_of::<Text>()
            {
                return Err(usage("null builder argument"));
            }
            let tags = if count == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(tags, count) }
            };
            let tags = tags
                .iter()
                .map(|s| text(unsafe { span(s.data, s.len) }?).map(str::to_owned))
                .collect::<Result<Vec<_>, _>>()?;
            let builder = Builder::new(tags);
            unsafe {
                *data_node = Builder::DATA;
                *out = Box::into_raw(Box::new(pls_builder {
                    value: Some(builder),
                    #[cfg(not(target_arch = "wasm32"))]
                    prepared: None,
                }));
            }
            Ok(())
        })(),
        err,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn pls_builder_put(
    builder: *mut pls_builder,
    parent: usize,
    key: *const u8,
    key_len: usize,
    value: *const Input,
    child: *mut usize,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let builder = unsafe { builder.as_mut() }
                .and_then(|b| b.value.as_mut())
                .ok_or_else(|| usage("builder is finished or null"))?;
            let value = unsafe { value.as_ref() }.ok_or_else(|| usage("null input value"))?;
            let key = if key.is_null() {
                if key_len != 0 {
                    return Err(usage("null key span"));
                }
                None
            } else {
                Some(text(unsafe { span(key, key_len) }?)?)
            };
            let kind = match value.kind {
                1 => sys::TYPE_NULL,
                2 => sys::TYPE_BOOL,
                3 => sys::TYPE_I64,
                4 => sys::TYPE_F64,
                5 => sys::TYPE_STRING,
                6 => sys::TYPE_BYTES,
                7 => sys::TYPE_OBJECT,
                8 => sys::TYPE_ARRAY,
                _ => return Err(usage("unsupported input kind")),
            };
            let container = matches!(kind, sys::TYPE_OBJECT | sys::TYPE_ARRAY);
            if kind == sys::TYPE_F64 && !value.real.is_finite() {
                return Err(usage("number must be finite"));
            }
            let bytes = if kind == sys::TYPE_STRING || kind == sys::TYPE_BYTES {
                unsafe { span(value.bytes, value.len) }?
            } else {
                &[]
            };
            if kind == sys::TYPE_STRING {
                text(bytes)?;
            }
            let child_node = if container {
                builder
                    .open(parent, key, kind == sys::TYPE_ARRAY)
                    .map_err(CodecError::usage)?
            } else {
                builder
                    .write_scalar(
                        parent,
                        key,
                        sys::ValueView {
                            kind,
                            integer: value.integer,
                            real: value.real,
                            text: bytes.as_ptr().cast(),
                            text_len: bytes.len(),
                        },
                    )
                    .map_err(CodecError::usage)?;
                0
            };
            if !child.is_null() {
                unsafe { *child = child_node };
            }
            Ok(())
        })(),
        err,
    )
}
/// Copy one checked subtree without converting its scalars in the host runtime.
#[unsafe(no_mangle)]
pub extern "C" fn pls_builder_copy_value(
    builder: *mut pls_builder,
    parent: usize,
    key: *const u8,
    key_len: usize,
    source: crate::abi_views::pls_value_ref,
    err: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let builder = unsafe { builder.as_mut() }
                .and_then(|b| b.value.as_mut())
                .ok_or_else(|| usage("builder is finished or null"))?;
            let source = unsafe { crate::abi_views::value(source) }?;
            if parent == usize::MAX {
                if !key.is_null() || key_len != 0 {
                    return Err(usage("root copy takes no key"));
                }
                if source.kind() != sys::TYPE_OBJECT
                    || !builder
                        .container(Builder::DATA)
                        .map_err(CodecError::usage)?
                        .values
                        .is_empty()
                {
                    return Err(usage(
                        "root copy requires an object and empty data destination",
                    ));
                }
                let parent = Builder::DATA;
                for entry in source.iter()? {
                    let (key, value) = entry?;
                    crate::view::copy_serialized(builder, parent, key, &value, 2)?;
                }
                return Ok(());
            }
            let depth = builder.container(parent).map_err(CodecError::usage)?.depth;
            let key = if key.is_null() {
                if key_len != 0 {
                    return Err(usage("null key span"));
                }
                None
            } else {
                Some(text(unsafe { span(key, key_len) }?)?)
            };
            crate::view::copy_serialized(builder, parent, key, &source, depth + 1)
        })(),
        err,
    )
}
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(export_name = "pls_internal_pool_feed_builder_view")]
pub extern "C" fn pls_pool_feed_builder_view(
    pool: *mut pls_pool,
    builder: *mut pls_builder,
    options: *const crate::abi::pls_feed_options,
    out: *mut *const pls_message_view,
    err: *mut *mut pls_error,
) -> i32 {
    if out.is_null() || builder.is_null() {
        return fail(err, usage("null append argument"));
    }
    let pool = match borrow_pool(pool, err) {
        Ok(p) => p,
        Err(e) => return e,
    };
    finish(
        (|| {
            let feed = crate::abi::parse_feed(options)?;
            let durability = feed.encoded_durability()?;
            let view = unsafe { &mut *builder }.take_view()?;
            publish(pool.pool.feed_prepared_view(view, durability)?, out)
        })(),
        err,
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn commit_builder_receipt(
    pool: &mut PoolHandle,
    writer: JsonWriter,
    tags: Vec<String>,
    durability: Durability,
    try_only: bool,
) -> Result<Option<FeedReceipt>, Error> {
    match pool {
        PoolHandle::Local(pool) => {
            let body = writer.finish_builder_body(tags, pool.source.as_deref())?;
            if try_only {
                pool.try_append_prepared_text(&body)
            } else {
                pool.append_prepared_text(&body, durability).map(Some)
            }
        }
        PoolHandle::Remote(_) if try_only => Ok(None),
        PoolHandle::Remote(pool) => {
            let tags = tags.iter().map(String::as_str).collect::<Vec<_>>();
            let view = writer.finish(&tags, pool.source.as_deref())?;
            pool.feed_view_receipt(&view, durability).map(Some)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_feed_builder_receipt(
    pool: *mut pls_pool,
    builder: *mut pls_builder,
    options: *const pls_feed_options,
    out: *mut pls_feed_receipt,
    err: *mut *mut pls_error,
    try_only: bool,
) -> i32 {
    if out.is_null() || builder.is_null() {
        return fail(err, usage("null append argument"));
    }
    let pool = match borrow_pool(pool, err) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    (|| {
        let feed = crate::abi::parse_feed(options)?;
        let durability = feed.encoded_durability()?;
        let builder = unsafe { &mut *builder };
        // Status 1 delegates without consuming the caller's input.
        let (writer, tags) = if try_only {
            let Some(value) = builder.value.as_ref() else {
                return Err(usage("builder already finished"));
            };
            if !matches!(pool.pool, PoolHandle::Local(_))
                || durability != Durability::Fast
                || !value.fits_inline()
            {
                return Ok(1);
            }
            (value.serialize()?, value.tags.clone())
        } else {
            let value = builder.take()?;
            (value.serialize()?, value.tags)
        };
        let Some(receipt) =
            commit_builder_receipt(&mut pool.pool, writer, tags, durability, try_only)?
        else {
            return Ok(1);
        };
        builder.value = None;
        unsafe {
            out.write(pls_feed_receipt {
                seq: receipt.seq,
                time: receipt.time,
            })
        };
        Ok(0)
    })()
    .unwrap_or_else(|error| fail(err, error))
}

#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_pool_feed_many_builders(
    pool: *mut pls_pool,
    builders: *const *mut pls_builder,
    count: usize,
    options: *const pls_feed_options,
    receipts: *mut pls_feed_receipt,
    err: *mut *mut pls_error,
) -> i32 {
    let pool = match borrow_pool(pool, err) {
        Ok(pool) => pool,
        Err(code) => return code,
    };
    finish(
        (|| {
            if count == 0 {
                return Ok(());
            }
            if builders.is_null()
                || receipts.is_null()
                || count > isize::MAX as usize / std::mem::size_of::<*mut pls_builder>()
            {
                return Err(usage("invalid builder batch"));
            }
            let durability = crate::abi::parse_feed(options)?.encoded_durability()?;
            let inputs = unsafe { std::slice::from_raw_parts(builders, count) };
            let input = |pointer: *mut pls_builder| {
                unsafe { pointer.as_mut() }
                    .ok_or_else(|| usage("missing batch builder"))?
                    .take_prepared()
            };
            let result = match &mut pool.pool {
                PoolHandle::Local(pool) => {
                    let bodies = inputs
                        .iter()
                        .map(|&pointer| input(pointer)?.finish_body(pool.source.as_deref()))
                        .collect::<Result<Vec<_>, Error>>()?;
                    pool.append_prepared_text_batch(&bodies, durability)?
                }
                PoolHandle::Remote(pool) => {
                    let views = inputs
                        .iter()
                        .map(|&pointer| input(pointer)?.finish_view(pool.source.as_deref()))
                        .collect::<Result<Vec<_>, Error>>()?;
                    pool.feed_many_views(&views, durability)?
                }
            };
            for (index, receipt) in result.into_iter().enumerate() {
                unsafe {
                    receipts.add(index).write(pls_feed_receipt {
                        seq: receipt.seq,
                        time: receipt.time,
                    })
                };
            }
            Ok(())
        })(),
        err,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn pls_internal_builder_finish(
    builder: *mut pls_builder,
    out: *mut *const pls_message_view,
    err: *mut *mut pls_error,
) -> i32 {
    if out.is_null() || builder.is_null() {
        return fail(err, usage("null builder finish argument"));
    }
    finish(
        unsafe { &mut *builder }
            .take_view()
            .and_then(|view| publish(view, out)),
        err,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_builder_free(builder: *mut pls_builder) {
    if !builder.is_null() {
        drop(unsafe { Box::from_raw(builder) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi_views::{owner_view, pls_message_release, pls_message_seq};
    use crate::core::pool::{Pool, PoolOptions};
    #[test]
    fn copy_checked_subtrees_keeps_exact_values_without_source_owner() {
        let source = crate::view::MessageView::encode(
            &serde_json::json!({"n":i64::MAX,"zero":-0.0,"text":"a\u{0000}b"}),
            &[],
        )
        .unwrap();
        let mut owner = std::ptr::null();
        publish(source, &mut owner).unwrap();
        let reference = unsafe { crate::abi_views::pls_message_data(owner) };
        let mut builder = std::ptr::null_mut();
        let mut data = 0;
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(std::ptr::null(), 0, &mut builder, &mut data, &mut err),
            0
        );
        assert_eq!(
            pls_builder_copy_value(
                builder,
                usize::MAX,
                std::ptr::null(),
                0,
                reference,
                &mut err
            ),
            0
        );
        assert_eq!(
            pls_builder_put(
                builder,
                data,
                b"extra".as_ptr(),
                5,
                &Input {
                    kind: 3,
                    integer: 42,
                    ..input(3)
                },
                std::ptr::null_mut(),
                &mut err
            ),
            0
        );
        unsafe {
            pls_message_release(owner);
        }
        let encoded = unsafe { &mut *builder }
            .value
            .take()
            .unwrap()
            .finish()
            .unwrap();
        unsafe {
            pls_builder_free(builder);
        }
        assert_eq!(
            encoded.data().get("n").unwrap().unwrap().integer(),
            Some(i64::MAX)
        );
        assert_eq!(
            encoded.data().get("text").unwrap().unwrap().text(),
            Some("a\u{0000}b")
        );
        assert_eq!(
            encoded
                .data()
                .get("zero")
                .unwrap()
                .unwrap()
                .real()
                .unwrap()
                .to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(
            encoded.data().get("extra").unwrap().unwrap().integer(),
            Some(42)
        );
        assert!(!encoded.json_native_safe());
    }
    #[test]
    fn depth_handles_reject_a_container_at_32_but_allow_a_leaf() {
        let mut builder = std::ptr::null_mut();
        let mut parent = 0;
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(std::ptr::null(), 0, &mut builder, &mut parent, &mut err),
            0
        );
        for _ in 2..=31 {
            let mut child = 0;
            assert_eq!(
                pls_builder_put(
                    builder,
                    parent,
                    b"next".as_ptr(),
                    4,
                    &input(7),
                    &mut child,
                    &mut err
                ),
                0
            );
            parent = child;
        }
        assert_eq!(
            pls_builder_put(
                builder,
                parent,
                b"bad".as_ptr(),
                3,
                &input(8),
                std::ptr::null_mut(),
                &mut err
            ),
            -1
        );
        crate::abi::pls_error_free(err);
        err = std::ptr::null_mut();
        let number = Input {
            integer: 7,
            ..input(3)
        };
        assert_eq!(
            pls_builder_put(
                builder,
                parent,
                b"leaf".as_ptr(),
                4,
                &number,
                std::ptr::null_mut(),
                &mut err
            ),
            0
        );
        let encoded = unsafe { (&mut *builder).take_view() }.unwrap();
        unsafe {
            pls_builder_free(builder);
        }
        crate::view::MessageView::from_snapshot(encoded.snapshot_bytes().to_vec(), 0, 0).unwrap();
    }
    #[test]
    fn subtree_copy_checks_absolute_destination_depth() {
        let mut source = serde_json::json!({"leaf":7});
        for _ in 0..30 {
            source = serde_json::json!({"next":source});
        }
        let source = crate::view::MessageView::encode(&source, &[]).unwrap();
        let mut owner = std::ptr::null();
        publish(source, &mut owner).unwrap();
        let source = unsafe { crate::abi_views::pls_message_data(owner) };
        let mut builder = std::ptr::null_mut();
        let mut data = 0;
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(std::ptr::null(), 0, &mut builder, &mut data, &mut err),
            0
        );
        assert_eq!(
            pls_builder_copy_value(builder, data, b"nested".as_ptr(), 6, source, &mut err),
            -1
        );
        crate::abi::pls_error_free(err);
        unsafe {
            pls_builder_free(builder);
        }
        err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(std::ptr::null(), 0, &mut builder, &mut data, &mut err),
            0
        );
        assert_eq!(
            pls_builder_copy_value(builder, usize::MAX, std::ptr::null(), 0, source, &mut err),
            0
        );
        let copied = unsafe { (&mut *builder).take_view() }.unwrap();
        crate::view::MessageView::from_snapshot(copied.snapshot_bytes().to_vec(), 0, 0).unwrap();
        unsafe {
            pls_builder_free(builder);
            pls_message_release(owner);
        }
    }
    #[test]
    fn child_handles_can_be_used_after_a_sibling_is_written() {
        let mut builder = Builder::new(Vec::new());
        let array = builder.open(Builder::DATA, Some("array"), true).unwrap();
        let object = builder.open(Builder::DATA, Some("object"), false).unwrap();
        builder
            .write_scalar(
                array,
                None,
                sys::ValueView {
                    kind: sys::TYPE_I64,
                    integer: 3,
                    ..Default::default()
                },
            )
            .unwrap();
        builder
            .write_scalar(
                object,
                Some("ok"),
                sys::ValueView {
                    kind: sys::TYPE_BOOL,
                    integer: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        let view = builder.finish().unwrap();
        assert_eq!(
            view.data().decode::<serde_json::Value>().unwrap(),
            serde_json::json!({"array":[3],"object":{"ok":true}})
        );
    }
    fn input(kind: u32) -> Input {
        Input {
            kind,
            integer: 0,
            real: 0.0,
            bytes: std::ptr::null(),
            len: 0,
        }
    }
    #[test]
    fn native_builder_copies_inputs_and_returns_retained_committed_view() {
        let temp = tempfile::tempdir().unwrap();
        let pool = Box::into_raw(Box::new(pls_pool {
            pool: Pool::create(
                temp.path().join("native.plasmite"),
                PoolOptions::new(1024 * 1024),
            )
            .unwrap()
            .into(),
        }));
        let mut tag = b"sensor\0a".to_vec();
        let tags = Text {
            data: tag.as_ptr(),
            len: tag.len(),
        };
        let mut builder = std::ptr::null_mut();
        let mut data = 0;
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(&tags, 1, &mut builder, &mut data, &mut err),
            0
        );
        tag[0] = b'X';
        let mut number = input(3);
        number.integer = 7;
        assert_eq!(
            pls_builder_put(
                builder,
                data,
                b"count".as_ptr(),
                5,
                &number,
                std::ptr::null_mut(),
                &mut err
            ),
            0
        );
        let mut array = 0;
        assert_eq!(
            pls_builder_put(
                builder,
                data,
                b"samples".as_ptr(),
                7,
                &input(8),
                &mut array,
                &mut err
            ),
            0
        );
        let mut bytes = b"a\0b".to_vec();
        let mut string = input(5);
        string.bytes = bytes.as_ptr();
        string.len = bytes.len();
        assert_eq!(
            pls_builder_put(
                builder,
                array,
                std::ptr::null(),
                0,
                &string,
                std::ptr::null_mut(),
                &mut err
            ),
            0
        );
        bytes[0] = b'X';
        let mut view = std::ptr::null();
        assert_eq!(
            pls_pool_feed_builder_view(pool, builder, std::ptr::null(), &mut view, &mut err),
            0
        );
        assert_eq!(unsafe { pls_message_seq(view) }, 1);
        unsafe {
            pls_builder_free(builder);
        }
        crate::abi::pls_pool_free(pool);
        let json = unsafe { owner_view(view) }.unwrap().to_json().unwrap();
        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(value["meta"]["tags"][0], "sensor\0a");
        assert_eq!(value["data"]["count"], 7);
        assert_eq!(value["data"]["samples"][0], "a\0b");
        unsafe {
            pls_message_release(view);
        }
    }
    #[test]
    fn native_builder_rejects_invalid_keys_and_values() {
        let mut builder = std::ptr::null_mut();
        let mut data = 0;
        let mut err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_new(std::ptr::null(), 0, &mut builder, &mut data, &mut err),
            0
        );
        let mut number = input(4);
        number.real = f64::NAN;
        assert_eq!(
            pls_builder_put(
                builder,
                data,
                b"x".as_ptr(),
                1,
                &number,
                std::ptr::null_mut(),
                &mut err
            ),
            -1
        );
        crate::abi::pls_error_free(err);
        err = std::ptr::null_mut();
        assert_eq!(
            pls_builder_put(
                builder,
                data,
                b"bad\0key".as_ptr(),
                7,
                &input(1),
                std::ptr::null_mut(),
                &mut err
            ),
            -1
        );
        crate::abi::pls_error_free(err);
        unsafe {
            pls_builder_free(builder);
        }
    }
}
