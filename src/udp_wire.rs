//! Shared, private datagram codec compiled into the library and server.
use serde::{Deserialize, Serialize};

pub const MAX_DATAGRAM: usize = 65_507;
pub const HEADER: usize = 24;
pub const VERSION: u8 = 2;
pub const MAX_CONTROL: usize = 4096;
pub const SUBSCRIBE: u8 = 1;
pub const CLOSE: u8 = 2;
pub const CHALLENGE: u8 = 3;
pub const PROGRESS: u8 = 4;
pub const SKIP: u8 = 5;
pub const ERROR: u8 = 6;
pub const DATA: u8 = 7;
pub const LEASE_MS: u64 = 30_000;
pub const RENEW_MS: u64 = 10_000;
pub const STARTUP_MS: u64 = 5_000;
pub type Id = [u8; 16];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Start {
    #[default]
    New,
    Last(u64),
    Since(u64),
    Ago(u64),
    Sequence(u64),
}

impl Start {
    /// Select all currently retained messages, then continue unless finite.
    pub fn all() -> Self {
        Self::Sequence(0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub pool: String,
    pub start: Start,
    pub live: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cookie {
    pub expires_ms: u64,
    pub mac: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subscribe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie: Option<Cookie>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub cookie: Cookie,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub start_seq: u64,
    pub next_seq: u64,
    pub end_seq: Option<u64>,
    pub lease_ms: u64,
    pub terminal: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Reserved public/ABI value; the wire contract requires a concrete skip reason.
    Unknown,
    Oversized,
    Retention,
    Pressure,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skip {
    pub first: u64,
    pub last: u64,
    pub reason: Reason,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_seq: Option<u64>,
}

pub fn header(op: u8, id: Id) -> Vec<u8> {
    header_version(VERSION, op, id)
}

fn header_version(version: u8, op: u8, id: Id) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER);
    bytes.extend_from_slice(b"\0PUDP");
    bytes.extend_from_slice(&[version, op, 0]);
    bytes.extend_from_slice(&id);
    bytes
}
pub fn parse(packet: &[u8]) -> Option<(u8, Id, &[u8])> {
    let (version, op, id, body) = parse_header(packet)?;
    (version == VERSION).then_some((op, id, body))
}

fn parse_header(packet: &[u8]) -> Option<(u8, u8, Id, &[u8])> {
    if packet.len() < HEADER
        || packet.len() > MAX_DATAGRAM
        || &packet[..5] != b"\0PUDP"
        || !(SUBSCRIBE..=DATA).contains(&packet[6])
        || packet[7] != 0
    {
        return None;
    }
    Some((
        packet[5],
        packet[6],
        packet[8..HEADER].try_into().ok()?,
        &packet[HEADER..],
    ))
}
pub fn control(op: u8, id: Id, body: &impl Serialize) -> Option<Vec<u8>> {
    let mut bytes = header(op, id);
    bytes.extend_from_slice(&serde_json::to_vec(body).ok()?);
    (bytes.len() <= MAX_CONTROL).then_some(bytes)
}
pub fn decode<T: serde::de::DeserializeOwned>(body: &[u8]) -> Option<T> {
    if body.len() + HEADER > MAX_CONTROL {
        return None;
    }
    serde_json::from_slice(body).ok()
}
pub fn data(id: Id, message: &[u8]) -> Option<Vec<u8>> {
    if message.len() >= MAX_DATAGRAM - HEADER {
        return None;
    }
    let mut bytes = header(DATA, id);
    bytes.extend_from_slice(message);
    bytes.push(b'\n');
    Some(bytes)
}

pub fn legacy_upgrade(packet: &[u8], valid_pool: impl FnOnce(&str) -> bool) -> Option<Vec<u8>> {
    let (1, SUBSCRIBE, id, body) = parse_header(packet)? else {
        return None;
    };
    let subscribe: Subscribe = decode(body)?;
    if let Some(selection) = subscribe.selection {
        if !valid_pool(&selection.pool) {
            return None;
        }
    } else if subscribe.cookie.is_some() {
        return None;
    }
    let mut response = header_version(1, ERROR, id);
    response.extend_from_slice(br#"{"kind":"Usage","message":"This server speaks UDP version 2. Upgrade your Plasmite client."}"#);
    (response.len() <= packet.len()).then_some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_limit_counts_header_and_line_feed() {
        let id = [1; 16];
        let mut line = vec![b'a'; MAX_DATAGRAM - HEADER - 1];
        let mut packet = data(id, &line).expect("maximum-size datagram");
        assert_eq!(packet.len(), MAX_DATAGRAM);
        let (op, parsed_id, body) = parse(&packet).expect("parse maximum datagram");
        assert_eq!((op, parsed_id), (DATA, id));
        assert_eq!(body.strip_suffix(b"\n"), Some(line.as_slice()));

        packet.push(b' ');
        assert!(parse(&packet).is_none());
        line.push(b'a');
        assert!(data(id, &line).is_none());
    }

    #[test]
    fn control_limit_counts_header_and_json_delimiters() {
        let id = [1; 16];
        let mut failure = Failure {
            kind: "Usage".into(),
            message: String::new(),
            missing: None,
            next_seq: None,
        };
        let overhead = serde_json::to_vec(&failure).unwrap().len() + HEADER;
        failure.message = "x".repeat(MAX_CONTROL - overhead);
        let packet = control(ERROR, id, &failure).expect("maximum-size control packet");
        assert_eq!(packet.len(), MAX_CONTROL);
        let (_, _, body) = parse(&packet).expect("parse control header");
        assert_eq!(decode::<Failure>(body).unwrap().message, failure.message);

        failure.message.push('x');
        assert!(control(ERROR, id, &failure).is_none());
        let mut extended = body.to_vec();
        extended.push(b' ');
        assert!(decode::<Failure>(&extended).is_none());
    }
}
