use super::*;
use napi::{JsFunction, JsObject, JsString, JsUnknown, NapiRaw};

#[repr(C)]
pub struct Owner {
    _private: [u8; 0],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ValueRef {
    owner: *const Owner,
    offset: usize,
}
#[repr(C)]
#[derive(Default)]
struct Value {
    kind: u32,
    integer: i64,
    real: f64,
    bytes: *const u8,
    len: usize,
}
// The checked snapshot owns the string bytes for the duration of the copy.
fn utf8_string(env: Env, value: Value) -> Result<JsString> {
    unsafe { env.create_string_from_c_char(value.bytes.cast(), value.len) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    key: *const u8,
    key_len: usize,
    value: ValueRef,
}
#[repr(C)]
struct Cursor {
    _private: [u8; 0],
}
struct OwnedCursor(*mut Cursor);
impl Drop for OwnedCursor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { pls_cursor_free(self.0) }
        }
    }
}
#[cfg_attr(windows, link(name = "plasmite2", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pls_internal_view_from_snapshot(
        bytes: *const u8,
        len: usize,
        seq: u64,
        time: u64,
        out: *mut *const Owner,
        err: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_value_iter(value: ValueRef, out: *mut *mut Cursor, err: *mut *mut pls_error_t) -> i32;
    fn pls_cursor_next(
        cursor: *mut Cursor,
        slots: *mut Entry,
        capacity: usize,
        written: *mut usize,
        err: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_cursor_free(cursor: *mut Cursor);
    fn pls_message_release(owner: *const Owner);
    fn pls_message_data(owner: *const Owner) -> ValueRef;
    fn pls_internal_message_metadata_json(owner: *const Owner, len: *mut usize) -> *const u8;
    fn pls_internal_message_native_json(
        owner: *const Owner,
        v8_safe: bool,
        len: *mut usize,
    ) -> *const u8;
    fn pls_view_root(owner: *const Owner) -> ValueRef;
    fn pls_message_seq(owner: *const Owner) -> u64;
    fn pls_message_time(owner: *const Owner) -> u64;
    fn pls_internal_view_external_bytes(owner: *const Owner) -> usize;
    fn pls_view_retained_bytes(owner: *const Owner) -> usize;
    fn pls_internal_view_snapshot(owner: *const Owner, len: *mut usize) -> *const u8;
    fn pls_internal_views_share_storage(source: *const Owner, destination: *const Owner) -> bool;
    fn pls_value_get(
        value: ValueRef,
        key: *const u8,
        len: usize,
        out: *mut ValueRef,
        err: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_value_index(
        value: ValueRef,
        index: u32,
        out: *mut ValueRef,
        err: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_value_read(value: ValueRef, out: *mut Value, err: *mut *mut pls_error_t) -> i32;
    fn pls_value_entries(
        value: ValueRef,
        slots: *mut Entry,
        capacity: usize,
        count: *mut usize,
        err: *mut *mut pls_error_t,
    ) -> i32;
    fn pls_value_to_json(value: ValueRef, out: *mut pls_buf_t, err: *mut *mut pls_error_t) -> i32;
}

pub struct Owned(pub *const Owner, Option<Arc<Owned>>);
impl Owned {
    pub(super) fn new(pointer: *const Owner) -> Self {
        Self(pointer, None)
    }

    pub(super) fn receipt(&self) -> super::pls_feed_receipt_t {
        super::pls_feed_receipt_t {
            seq: unsafe { pls_message_seq(self.0) },
            time: unsafe { pls_message_time(self.0) },
        }
    }
}
// The view ABI allows immutable reads on independently retained owners.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { pls_message_release(self.0) }
    }
}

#[napi(custom_finalize)]
pub struct NativeView {
    owner: Arc<Owned>,
}
impl NativeView {
    pub fn new(mut env: Env, owner: Owned) -> Result<Self> {
        if owner.1.is_none() {
            env.adjust_external_memory(unsafe { pls_internal_view_external_bytes(owner.0) } as i64)?;
        }
        Ok(Self {
            owner: Arc::new(owner),
        })
    }
    pub(super) fn reference(&self, node: u32) -> ValueRef {
        ValueRef {
            owner: self.owner.0,
            offset: node as usize,
        }
    }
    pub(super) fn retained(&self) -> Self {
        Self {
            owner: self.owner.clone(),
        }
    }
    pub(super) fn pointer(&self) -> *const Owner {
        self.owner.0
    }
    pub(super) fn forwarded(&self, pointer: *const Owner) -> Owned {
        // Replacing sender metadata can produce a different encoding.
        if !unsafe { pls_internal_views_share_storage(self.owner.0, pointer) } {
            return Owned::new(pointer);
        }
        // Shared bytes point straight to the original allocation's charge.
        let allocation = self.owner.1.as_ref().unwrap_or(&self.owner).clone();
        Owned(pointer, Some(allocation))
    }
    fn child(&self, env: Env, parent: ValueRef, key: &str) -> Result<ValueRef> {
        let mut out = ValueRef {
            owner: ptr::null(),
            offset: 0,
        };
        let mut err = ptr::null_mut();
        if unsafe { pls_value_get(parent, key.as_ptr(), key.len(), &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(out)
    }
    fn element(&self, env: Env, parent: ValueRef, index: u32) -> Result<ValueRef> {
        let mut out = ValueRef {
            owner: ptr::null(),
            offset: 0,
        };
        let mut err = ptr::null_mut();
        if unsafe { pls_value_index(parent, index, &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(out)
    }
    fn read(&self, env: Env, node: u32) -> Result<Value> {
        let mut value = Value::default();
        let mut err = ptr::null_mut();
        if unsafe { pls_value_read(self.reference(node), &mut value, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        Ok(value)
    }
    fn descriptor(&self, env: Env, reference: ValueRef) -> Result<JsUnknown> {
        if reference.owner.is_null() {
            return Ok(env.get_undefined()?.into_unknown());
        }
        let value = self.read(env, reference.offset as u32)?;
        if value.kind < 6 {
            return self.scalar(env, value);
        }
        let mut object = env.create_object()?;
        {
            object.set_named_property(
                "kind",
                match value.kind {
                    6 => "bytes",
                    7 => "object",
                    _ => "array",
                },
            )?;
            object.set_named_property("node", reference.offset as u32)?;
            object.set_named_property("count", value.len as u32)?;
        }
        Ok(object.into_unknown())
    }
    fn tag_fields(&self, env: Env, meta: ValueRef) -> Result<Option<JsObject>> {
        // Checked metadata always contains tags. Any other visible field needs
        // the regular object view so callers can still inspect it.
        if self.read(env, meta.offset as u32)?.len != 1 {
            return Ok(None);
        }
        let tags = self.child(env, meta, "tags")?;
        let count = self.read(env, tags.offset as u32)?.len;
        let tag_or_count = if count == 1 {
            let first = self.element(env, tags, 0)?;
            let tag = self.read(env, first.offset as u32)?;
            // Keep long strings lazy when the caller only inspects metadata.
            if tag.len > 256 {
                return Ok(None);
            }
            utf8_string(env, tag)?.into_unknown()
        } else {
            env.create_uint32(count as u32)?.into_unknown()
        };
        let mut len = 0;
        let encoded = if count > 1 {
            let ptr = unsafe { pls_internal_message_metadata_json(self.owner.0, &mut len) };
            if !ptr.is_null() && len <= 256 {
                Some(unsafe { env.create_string_from_c_char(ptr.cast(), len) }?)
            } else {
                None
            }
        } else {
            None
        };
        let mut fields = env.create_array_with_length(3 + usize::from(encoded.is_some()))?;
        fields.set_element(0, env.create_uint32(meta.offset as u32)?)?;
        fields.set_element(1, env.create_uint32(tags.offset as u32)?)?;
        fields.set_element(2, tag_or_count)?;
        if let Some(encoded) = encoded {
            fields.set_element(3, encoded)?;
        }
        Ok(Some(fields))
    }
    fn scalar(&self, env: Env, value: Value) -> Result<JsUnknown> {
        Ok(match value.kind {
            1 => env.get_null()?.into_unknown(),
            2 => env.get_boolean(value.integer != 0)?.into_unknown(),
            3 if value.integer.unsigned_abs() > 9007199254740991 => {
                env.create_bigint_from_i64(value.integer)?.into_unknown()?
            }
            3 => env.create_double(value.integer as f64)?.into_unknown(),
            4 => env.create_double(value.real)?.into_unknown(),
            5 if value.len >= 1024 => {
                // The snapshot parser validated the string and keeps it alive for this call.
                let bytes = unsafe { std::slice::from_raw_parts(value.bytes, value.len) };
                if bytes.is_ascii() {
                    env.create_string_latin1(bytes)?
                } else {
                    let text = unsafe { std::str::from_utf8_unchecked(bytes) };
                    let mut units = vec![0; bytes.len()];
                    let len = encoding_rs::mem::convert_str_to_utf16(text, &mut units);
                    env.create_string_utf16(&units[..len])?
                }
                .into_unknown()
            }
            5 => utf8_string(env, value)?.into_unknown(),
            _ => return Err(Error::from_reason("unsupported view scalar")),
        })
    }
    fn entries(&self, env: Env, node: u32) -> Result<Vec<Entry>> {
        let value = self.read(env, node)?;
        let empty = Entry {
            key: ptr::null(),
            key_len: 0,
            value: self.reference(0),
        };
        let mut entries = vec![empty; value.len];
        let mut count = 0;
        let mut err = ptr::null_mut();
        if unsafe {
            pls_value_entries(
                self.reference(node),
                entries.as_mut_ptr(),
                entries.len(),
                &mut count,
                &mut err,
            )
        } != 0
        {
            return Err(take_error(env, err)?);
        }
        entries.truncate(count);
        Ok(entries)
    }
    fn property(&self, env: Env, entry: &Entry) -> Result<DataProperty> {
        let child = self.native_value(env, entry.value.offset as u32)?;
        let key =
            std::str::from_utf8(unsafe { std::slice::from_raw_parts(entry.key, entry.key_len) })
                .map_err(|error| Error::from_reason(error.to_string()))?;
        Ok(DataProperty {
            key: CString::new(key)?,
            value: child,
        })
    }
    fn native_value(&self, env: Env, node: u32) -> Result<JsUnknown> {
        let value = self.read(env, node)?;
        if value.kind < 6 {
            return self.scalar(env, value);
        }
        if value.kind == 6 {
            return Ok(env
                .create_buffer_with_data(
                    unsafe { std::slice::from_raw_parts(value.bytes, value.len) }.to_vec(),
                )?
                .into_unknown());
        }
        let entries = self.entries(env, node)?;
        let mut out = if value.kind == 8 {
            env.create_array_with_length(entries.len())?
        } else {
            env.create_object()?
        };
        if value.kind == 8 {
            for (index, entry) in entries.iter().enumerate() {
                out.set_element(
                    index as u32,
                    self.native_value(env, entry.value.offset as u32)?,
                )?;
            }
        } else if entries.len() == 1 {
            define_data_properties(env, &out, &[self.property(env, &entries[0])?])?;
        } else if !entries.is_empty() {
            // Keys and JS handles live through the single definition call.
            // Plain data properties need no native callback/finalizer metadata.
            let properties = entries
                .iter()
                .map(|entry| self.property(env, entry))
                .collect::<Result<Vec<_>>>()?;
            define_data_properties(env, &out, &properties)?;
        }
        Ok(out.into_unknown())
    }
}
#[napi]
impl NativeView {
    #[napi]
    pub fn encoded_bytes(&self) -> Buffer {
        let mut len = 0;
        let bytes = unsafe { pls_internal_view_snapshot(self.owner.0, &mut len) };
        Buffer::from(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec())
    }
    #[napi]
    pub fn data_node(&self) -> u32 {
        unsafe { pls_message_data(self.owner.0).offset as u32 }
    }
    #[napi]
    pub fn metadata(&self, env: Env, share_default: Option<bool>) -> Result<JsUnknown> {
        if share_default == Some(true) {
            let mut len = 0;
            let bytes = unsafe { pls_internal_view_snapshot(self.owner.0, &mut len) };
            let body = unsafe { std::slice::from_raw_parts(bytes, len) };
            if body.starts_with(br#"{"meta":{"tags":[]},"data":"#) {
                return Ok(env.get_null()?.into_unknown());
            }
        }
        let meta = self.child(env, unsafe { pls_view_root(self.owner.0) }, "meta")?;
        if share_default == Some(true)
            && let Some(fields) = self.tag_fields(env, meta)?
        {
            return Ok(fields.into_unknown());
        }
        self.descriptor(env, meta)
    }
    #[napi(getter)]
    pub fn seq(&self) -> BigInt {
        BigInt::from(unsafe { pls_message_seq(self.owner.0) })
    }
    #[napi(getter)]
    pub fn time(&self) -> BigInt {
        BigInt::from(unsafe { pls_message_time(self.owner.0) })
    }
    #[napi]
    pub fn lookup(&self, env: Env, node: u32, key: String) -> Result<JsUnknown> {
        self.descriptor(env, self.child(env, self.reference(node), &key)?)
    }
    #[napi]
    pub fn has(&self, env: Env, node: u32, key: String) -> Result<bool> {
        Ok(!self.child(env, self.reference(node), &key)?.owner.is_null())
    }
    #[napi]
    pub fn at(&self, env: Env, node: u32, index: u32) -> Result<JsUnknown> {
        let value = self.read(env, node)?;
        if value.kind == 6 {
            if index as usize >= value.len {
                return Err(Error::from_reason("byte index out of bounds"));
            }
            return Ok(env
                .create_uint32(unsafe { *value.bytes.add(index as usize) } as u32)?
                .into_unknown());
        }
        self.descriptor(env, self.element(env, self.reference(node), index)?)
    }
    #[napi]
    pub fn keys(&self, env: Env, node: u32) -> Result<Vec<String>> {
        self.entries(env, node)?
            .iter()
            .map(|e| {
                std::str::from_utf8(unsafe { std::slice::from_raw_parts(e.key, e.key_len) })
                    .map(str::to_owned)
                    .map_err(|e| Error::from_reason(e.to_string()))
            })
            .collect()
    }
    #[napi]
    pub fn materialize(&self, env: Env, node: Option<u32>, parse: JsFunction) -> Result<JsUnknown> {
        let mut len = 0;
        let stored = unsafe { pls_internal_message_native_json(self.owner.0, true, &mut len) };
        if !stored.is_null() && node.is_none_or(|node| node == self.data_node()) {
            let text = unsafe { env.create_string_from_c_char(stored.cast(), len) }?;
            return parse.call(None, &[text]);
        }
        self.native_value(env, node.unwrap_or_else(|| self.data_node()))
    }
    #[napi]
    pub fn json(&self, env: Env, node: u32) -> Result<JsString> {
        let mut out = pls_buf_t {
            data: ptr::null_mut(),
            len: 0,
        };
        let mut err = ptr::null_mut();
        if unsafe { pls_value_to_json(self.reference(node), &mut out, &mut err) } != 0 {
            return Err(take_error(env, err)?);
        }
        let buffer = NativeBuf(out);
        unsafe { env.create_string_from_c_char(buffer.0.data.cast(), buffer.0.len) }
    }
    #[napi]
    pub fn byte_length(&self) -> u32 {
        let mut len = 0;
        unsafe { pls_internal_view_snapshot(self.owner.0, &mut len) };
        len as u32
    }
    #[napi]
    pub fn retained_bytes(&self) -> u32 {
        backing_bytes(self.owner.0) as u32
    }
}

#[napi]
pub fn native_view_from_bytes(env: Env, bytes: Buffer) -> Result<NativeView> {
    let mut owner = ptr::null();
    let mut err = ptr::null_mut();
    let status = unsafe {
        pls_internal_view_from_snapshot(bytes.as_ptr(), bytes.len(), 0, 0, &mut owner, &mut err)
    };
    if status != 0 {
        return Err(take_error(env, err)?);
    }
    NativeView::new(env, Owned::new(owner))
}

#[napi(custom_finalize)]
pub struct NativeCursor {
    backend: NativeView,
    cursor: OwnedCursor,
    slots: [Entry; 16],
    available: usize,
    position: usize,
    node: u32,
    count: u32,
    index: u32,
    bytes: bool,
}
#[napi]
impl NativeCursor {
    #[napi]
    pub fn next_value(&mut self, env: Env) -> Result<JsUnknown> {
        if self.bytes {
            if self.index >= self.count {
                return Ok(env.get_undefined()?.into_unknown());
            }
            let index = self.index;
            self.index += 1;
            return self.backend.at(env, self.node, index);
        }
        if self.position == self.available {
            let mut err = ptr::null_mut();
            if unsafe {
                pls_cursor_next(
                    self.cursor.0,
                    self.slots.as_mut_ptr(),
                    self.slots.len(),
                    &mut self.available,
                    &mut err,
                )
            } != 0
            {
                return Err(take_error(env, err)?);
            }
            self.position = 0;
            if self.available == 0 {
                return Ok(env.get_undefined()?.into_unknown());
            }
        }
        let reference = self.slots[self.position].value;
        self.position += 1;
        self.backend.descriptor(env, reference)
    }
}
#[napi]
impl NativeView {
    #[napi]
    pub fn tag_cursor(&self, env: Env, node: u32) -> Result<Either<JsString, NativeCursor>> {
        let mut len = 0;
        let bytes = unsafe { pls_internal_message_metadata_json(self.owner.0, &mut len) };
        // A loop may stop after the first tag. Only copy small metadata up front.
        if !bytes.is_null() && len <= 256 {
            return Ok(Either::A(unsafe {
                env.create_string_from_c_char(bytes.cast(), len)
            }?));
        }
        self.cursor(env, node).map(Either::B)
    }
    #[napi]
    pub fn cursor(&self, env: Env, node: u32) -> Result<NativeCursor> {
        let value = self.read(env, node)?;
        let bytes = value.kind == 6;
        let mut cursor = ptr::null_mut();
        if !bytes {
            let mut err = ptr::null_mut();
            if unsafe { pls_value_iter(self.reference(node), &mut cursor, &mut err) } != 0 {
                return Err(take_error(env, err)?);
            }
        }
        let empty = Entry {
            key: ptr::null(),
            key_len: 0,
            value: self.reference(0),
        };
        Ok(NativeCursor {
            backend: NativeView {
                owner: self.owner.clone(),
            },
            cursor: OwnedCursor(cursor),
            slots: [empty; 16],
            available: 0,
            position: 0,
            node,
            count: value.len as u32,
            index: 0,
            bytes,
        })
    }
}

// Wrappers and the forwarding task's environment-thread finally hook balance
// the one shared allocation charge. Worker-thread drops never adjust the VM.
impl napi::bindgen_prelude::ObjectFinalize for NativeView {
    fn finalize(self, mut env: Env) -> Result<()> {
        if Arc::strong_count(&self.owner) == 1 {
            let allocation = self.owner.1.as_ref().unwrap_or(&self.owner);
            if self.owner.1.is_none() || Arc::strong_count(allocation) == 1 {
                env.adjust_external_memory(
                    -(unsafe { pls_internal_view_external_bytes(allocation.0) } as i64),
                )?;
            }
        }
        Ok(())
    }
}
impl napi::bindgen_prelude::ObjectFinalize for NativeCursor {
    fn finalize(self, env: Env) -> Result<()> {
        drop(self.cursor);
        self.backend.finalize(env)
    }
}

fn backing_bytes(owner: *const Owner) -> usize {
    unsafe { pls_view_retained_bytes(owner) }
}

struct DataProperty {
    key: CString,
    value: JsUnknown,
}
impl DataProperty {
    fn raw(&self) -> napi::sys::napi_property_descriptor {
        napi::sys::napi_property_descriptor {
            utf8name: self.key.as_ptr(),
            name: ptr::null_mut(),
            method: None,
            getter: None,
            setter: None,
            value: unsafe { self.value.raw() },
            attributes: napi::sys::PropertyAttributes::writable
                | napi::sys::PropertyAttributes::enumerable
                | napi::sys::PropertyAttributes::configurable,
            data: ptr::null_mut(),
        }
    }
}
fn define_data_properties(env: Env, object: &JsObject, properties: &[DataProperty]) -> Result<()> {
    if let [property] = properties {
        napi::check_status!(unsafe {
            napi::sys::napi_define_properties(env.raw(), object.raw(), 1, &property.raw())
        })
    } else {
        let descriptors = properties.iter().map(DataProperty::raw).collect::<Vec<_>>();
        napi::check_status!(unsafe {
            napi::sys::napi_define_properties(
                env.raw(),
                object.raw(),
                descriptors.len(),
                descriptors.as_ptr(),
            )
        })
    }
}
