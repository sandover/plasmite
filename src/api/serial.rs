//! Frame one device message for a serial link using COBS and CRC-32C.
#![allow(clippy::result_large_err)]

use super::{Error, FrameRef, message_json_from_frame};
use crate::core::text_pool::crc32c;

const MAX_PAYLOAD: usize = crate::udp_wire::MAX_DATAGRAM;
const MAX_CHECKED: usize = MAX_PAYLOAD + 4;
const MAX_ENCODED: usize = MAX_CHECKED + MAX_CHECKED / 254 + 1;

#[derive(Default)]
pub struct SerialDecoder {
    encoded: Vec<u8>,
    oversized: bool,
}

pub enum SerialEvent {
    Body(Vec<u8>),
    Discarded,
}

impl SerialDecoder {
    /// Yield one event when a nonempty frame ends.
    pub fn push(&mut self, byte: u8) -> Option<SerialEvent> {
        if byte != 0 {
            if self.encoded.len() == MAX_ENCODED {
                self.oversized = true;
            } else {
                self.encoded.push(byte);
            }
            return None;
        }
        let event = if self.oversized {
            SerialEvent::Discarded
        } else if self.encoded.is_empty() {
            return None;
        } else {
            match checked_body(&self.encoded) {
                Some(body) => SerialEvent::Body(body),
                None => SerialEvent::Discarded,
            }
        };
        self.encoded.clear();
        self.oversized = false;
        Some(event)
    }
}

fn checked_body(mut encoded: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(encoded.len());
    while let Some((&code, rest)) = encoded.split_first() {
        let (run, remaining) = rest.split_at_checked(usize::from(code.checked_sub(1)?))?;
        decoded.extend_from_slice(run);
        if code < 255 && !remaining.is_empty() {
            decoded.push(0);
        }
        encoded = remaining;
    }
    let len = decoded.len().checked_sub(4)?;
    let checksum = u32::from_be_bytes(decoded[len..].try_into().ok()?);
    if len == 0 || len > MAX_PAYLOAD || crc32c(&decoded[..len]) != checksum {
        return None;
    }
    decoded.truncate(len);
    Some(decoded)
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let checksum = crc32c(payload).to_be_bytes();
    let mut encoded = Vec::with_capacity(payload.len() + payload.len() / 254 + 7);
    let mut code_at = 0;
    let mut code = 1;
    encoded.push(0);
    for &byte in payload.iter().chain(&checksum) {
        if byte != 0 {
            encoded.push(byte);
            code += 1;
            if code < 255 {
                continue;
            }
        }
        encoded[code_at] = code;
        code_at = encoded.len();
        encoded.push(0);
        code = 1;
    }
    encoded[code_at] = code;
    encoded.push(0);
    encoded
}

/// Keep command bytes opaque when they are the only value in the data object.
pub fn encode_command(record: FrameRef, max: usize) -> Result<Option<Vec<u8>>, Error> {
    // Keep the stored line available until we know which device form to send.
    let view = FrameRef {
        payload: record.payload.clone(),
        ..record
    }
    .into_view()?;
    let data = view.data();
    let encoded = match data.get("bytes")? {
        Some(field)
            if data.len()? == 1 && field.kind() == crate::core::lite3::sys::LITE3_TYPE_BYTES =>
        {
            let raw = field.span().expect("byte field has a span");
            if raw.len() >= max {
                return Ok(None);
            }
            let mut payload = Vec::with_capacity(raw.len() + 1);
            payload.push(0);
            payload.extend_from_slice(raw);
            frame(&payload)
        }
        _ => {
            let mut payload = message_json_from_frame(&record)?;
            if payload.len() >= max {
                return Ok(None);
            }
            payload.push(b'\n');
            frame(&payload)
        }
    };
    Ok((encoded.len() <= max).then_some(encoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_vectors_and_resynchronization_match_the_wire_contract() {
        assert_eq!(crc32c(b"123456789"), 0xe306_9283);
        let mut reading = [0x15; 17];
        reading[0] = 0;
        let encoded = frame(&reading);
        assert_eq!(
            encoded,
            [
                1, 19, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 0xbc, 0x76,
                2, 0xe1, 0
            ]
        );
        assert_eq!(
            frame(&[0, 0xde, 0xad]),
            [1, 7, 0xde, 0xad, 0xb2, 0xcd, 5, 0xf9, 0]
        );
        let mut decoder = SerialDecoder::default();
        assert!(decoder.push(0).is_none());
        let mut bad = encoded.clone();
        bad[3] ^= 1;
        assert!(matches!(
            bad.into_iter().filter_map(|byte| decoder.push(byte)).next(),
            Some(SerialEvent::Discarded)
        ));
        assert!(matches!(
            encoded.into_iter().filter_map(|byte| decoder.push(byte)).next(),
            Some(SerialEvent::Body(payload)) if payload == reading
        ));
        for payload in [vec![42; 254], vec![255; MAX_PAYLOAD]] {
            let encoded = frame(&payload);
            assert!(matches!(
                encoded.into_iter().filter_map(|byte| decoder.push(byte)).next(),
                Some(SerialEvent::Body(body)) if body == payload
            ));
        }
        for _ in 0..=MAX_ENCODED {
            assert!(decoder.push(1).is_none());
        }
        assert!(matches!(decoder.push(0), Some(SerialEvent::Discarded)));
    }
}
