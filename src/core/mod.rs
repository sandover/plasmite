//! Purpose: Core storage, encoding, planning, validation, and error modeling.
//! Exports: `pool`, `cursor`, `plan`, `text_pool`, `error`, `lite3`, `notify`, `ring_layout`.
//! Role: Internal core layer shared by CLI and tests; does not perform CLI I/O.
//! Invariants: Public functions take explicit inputs and return explicit results/errors.
//! Invariants: Full scans/expensive validation are opt-in and not on hot paths.
#![allow(clippy::result_large_err)]
pub mod cursor;
pub mod error;
pub(crate) mod json;
pub mod lite3;
pub mod notify;
pub mod plan;
pub mod pool;
pub mod ring_layout;
pub(crate) mod text_pool;
