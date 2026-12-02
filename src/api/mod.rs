//! Purpose: Define the stable public Rust API boundary for Plasmite.
//! Exports: Core types and operations needed by bindings and CLI.
//! Role: Public, additive-only surface; hides internal storage modules.
//! Invariants: This module is the only public path to storage primitives.
//! Invariants: Internal modules remain private and are not directly exposed.

pub mod access;
pub mod browser_trust;
mod client;
mod device;
pub(crate) mod feed_numbers;
mod message;
pub mod notify;
pub(crate) mod public;
mod remote;
mod udp;
mod validation;

/// Transport and benchmark operations used inside this repository.
#[doc(hidden)]
pub mod internal {
    pub use super::device::{decode_feed as decode_device_feed, split_udp_feed};
    pub use super::feed_numbers::check_feed_integers;
    pub use super::message::LocalPoolTransport;
    pub use super::remote::{AsyncRead as AsyncHttpRead, stream_runtime};
    #[cfg(unix)]
    pub use super::serial::{SerialDecoder, SerialEvent, encode_command as encode_serial_command};
    pub use super::udp::AsyncUdpRead;
    pub use super::udp::{UdpPoolTransport, validate_pool_name as validate_udp_pool_name};
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub use crate::core::notify::CancelSignal;
}

#[cfg(unix)]
mod serial;

pub use crate::core::cursor::{Cursor, CursorResult, FrameRef};
#[doc(hidden)]
pub use crate::core::error::to_exit_code;
pub use crate::core::error::{Error, ErrorKind};
pub use crate::core::pool::{
    AppendOptions, Bounds, Durability, Pool, PoolAgeMetrics, PoolDescription, PoolInfo,
    PoolMetrics, PoolOptions, PoolPathGuard, PoolUtilization, SeqOffsetCache,
};
pub use crate::core::ring_layout::{FrameSpan, RingLayout};
pub use client::{DEFAULT_POOL_SIZE, LocalClient, PoolRef};
pub use message::{Feed, FeedInput, Follow, Message, Read, Since};
#[doc(hidden)]
pub use message::{
    FeedReceipt, HostedRead, MessageEnvelope, Meta, ReadStatus, ViewFollow, message_json_from_frame,
};
pub(crate) use message::{
    TailOutcome, TailState, format_ts, select_frame_json, select_view, write_ts,
};
pub(crate) use remote::{AsyncRead as AsyncHttpRead, stream_runtime};
pub use remote::{RemoteClient, RemotePool, RemoteRead};
pub(crate) use udp::AsyncUdpRead;
pub use udp::{UdpClient, UdpEvent, UdpFollow, UdpPool, UdpSkipReason, UdpStart, UdpStreamEvent};
#[doc(hidden)]
pub use udp::{UdpViewEvent, UdpViewFollow};
pub use validation::{
    ValidationIssue, ValidationMessageStats, ValidationObservation, ValidationReport,
    ValidationStatus,
};

#[cfg(test)]
pub(crate) use message::PoolApiExt;
