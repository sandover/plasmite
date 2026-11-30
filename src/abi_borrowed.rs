//! Native input and typed JSON decoding for the Go binding.
#![allow(clippy::result_large_err)]
mod decode;
mod input;
use crate::abi::{fail, pls_error};
use crate::core::error::{Error, ErrorKind};

fn corrupt() -> Error {
    Error::new(ErrorKind::Corrupt).with_message("invalid JSON view")
}
fn usage() -> Error {
    Error::new(ErrorKind::Usage).with_message("invalid borrowed reader arguments")
}
fn finish(result: Result<(), Error>, error: *mut *mut pls_error) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => fail(error, e),
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BorrowedValue {
    pub kind: u32,
    pub reserved: u32,
    pub integer: i64,
    pub real: f64,
    pub len: usize,
    pub text: *const u8,
}
