//! Purpose: Shared library crate used by the `plasmite` CLI and bindings.
//! Open a named pool, follow it, and feed a value using the same handle.
//!
//! ```no_run
//! use plasmite::OpenOptions;
//! use serde_json::json;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let pool = OpenOptions::new().create(true).open("events")?;
//!     let mut reader = pool.follow()?;
//!     pool.feed(&json!({"hello": "world"}))?;
//!     println!("{}", reader.recv()?);
//!     Ok(())
//! }
//! ```
mod abi;
mod abi_borrowed;
mod abi_builder;
mod abi_fields;
#[cfg(not(target_arch = "wasm32"))]
mod abi_remote;
mod abi_views;
#[doc(hidden)]
pub mod api;
mod core;
#[doc(hidden)]
pub mod view;
pub use api::public::{
    Client, Message, OpenOptions, Pool, ReadOptions, Reader, UdpEvent, Writer, open_pool,
};
pub use api::{
    Bounds, Durability, PoolAgeMetrics, PoolDescription, PoolInfo, PoolMetrics, PoolOptions,
    PoolRef, PoolUtilization, UdpSkipReason,
};
pub use core::error::{Error, ErrorKind};
mod interface_wire;
#[doc(hidden)]
pub mod mcp;
#[doc(hidden)]
pub mod notice;
mod pool_paths;
mod since;
#[expect(
    dead_code,
    reason = "server and client use different parts of the shared private codec"
)]
mod udp_wire;
#[cfg(windows)]
#[expect(
    dead_code,
    reason = "The CLI also compiles this module and uses its server-only Windows service policies."
)]
mod windows_private;
