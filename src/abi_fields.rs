//! Validate JSON Pointers supplied to the native view selector.
#![allow(clippy::result_large_err)]
use crate::core::error::{Error, ErrorKind};
use std::ffi::CStr;
use std::os::raw::c_char;

fn usage(message: &str) -> Error {
    Error::new(ErrorKind::Usage).with_message(message)
}

pub(crate) fn pointer_tokens(path: &str) -> Result<Vec<String>, Error> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let Some(path) = path.strip_prefix('/') else {
        return Err(usage("field path must be a JSON Pointer relative to data"));
    };
    path.split('/')
        .map(|part| {
            let mut text = String::with_capacity(part.len());
            let mut chars = part.chars();
            while let Some(c) = chars.next() {
                text.push(if c == '~' {
                    match chars.next() {
                        Some('0') => '~',
                        Some('1') => '/',
                        _ => return Err(usage("invalid JSON Pointer escape")),
                    }
                } else {
                    c
                });
            }
            Ok(text)
        })
        .collect()
}

pub(crate) unsafe fn paths<'a>(
    input: *const *const c_char,
    count: usize,
) -> Result<Vec<&'a str>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if input.is_null() {
        return Err(usage("paths is null"));
    }
    let input = unsafe { std::slice::from_raw_parts(input, count) };
    input
        .iter()
        .map(|&path| {
            if path.is_null() {
                return Err(usage("field path is null"));
            }
            unsafe { CStr::from_ptr(path) }
                .to_str()
                .map_err(|_| usage("field path is not UTF-8"))
        })
        .collect()
}
