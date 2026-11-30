//! C declarations for immutable JSON nodes.
use std::ffi::{c_char, c_int, c_void};

pub const TYPE_NULL: u8 = 0;
pub const TYPE_BOOL: u8 = 1;
pub const TYPE_I64: u8 = 2;
pub const TYPE_F64: u8 = 3;
pub const TYPE_BYTES: u8 = 4;
pub const TYPE_STRING: u8 = 5;
pub const TYPE_OBJECT: u8 = 6;
pub const TYPE_ARRAY: u8 = 7;
pub const TYPE_INVALID: u8 = 8;
pub(crate) const TYPE_U64: u8 = 9;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Entry {
    pub key: *const c_char,
    pub key_len: usize,
    pub offset: usize,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct ValueView {
    pub kind: u8,
    pub integer: i64,
    pub real: f64,
    pub text: *const c_char,
    pub text_len: usize,
}

unsafe extern "C" {
    pub(crate) fn plasmite_json_root(doc: *mut c_void) -> usize;
    pub(crate) fn plasmite_json_value_view(value: usize, out: *mut ValueView);
    pub(crate) fn plasmite_json_count(value: usize) -> usize;
    pub(crate) fn plasmite_json_check_message(node: usize) -> c_int;
    pub(crate) fn plasmite_json_subtree_nodes(node: usize) -> usize;
    pub(crate) fn plasmite_json_node_count_bytes(doc: *mut c_void) -> usize;
    pub(crate) fn plasmite_json_find(node: usize, key: *const c_char, len: usize) -> usize;
    pub(crate) fn plasmite_json_index(node: usize, index: usize) -> usize;
    pub(crate) fn plasmite_json_cursor_init(node: usize, state: *mut c_void, size: usize) -> c_int;
    pub(crate) fn plasmite_json_cursor_next(state: *mut c_void, out: *mut Entry) -> c_int;
    pub(crate) fn plasmite_json_entries(value: usize, out: *mut Entry, count: usize) -> c_int;
    pub(crate) fn plasmite_json_parse(
        json: *const c_char,
        len: usize,
        values: *mut usize,
    ) -> *mut std::ffi::c_void;
    pub(crate) fn plasmite_json_parse_view(
        json: *const c_char,
        len: usize,
        values: *mut usize,
    ) -> *mut c_void;
    pub(crate) fn plasmite_json_doc_free(doc: *mut std::ffi::c_void);
}
