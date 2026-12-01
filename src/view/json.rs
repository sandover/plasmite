//! Format views directly, retaining key order when building native containers.
use super::{MessageView, ValueRef, corrupt};
use crate::core::error::Error;
use crate::core::json::sys;
use serde::ser::{Error as _, Serialize, SerializeMap, SerializeSeq, Serializer};

pub(crate) struct Ordered<'a> {
    pub value: ValueRef<'a>,
    pub native_bytes: bool,
}
impl Serialize for Ordered<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = self.value;
        let node = value.owner.node(value.offset);
        match node.kind {
            sys::TYPE_NULL => serializer.serialize_unit(),
            sys::TYPE_BOOL => serializer.serialize_bool(node.integer != 0),
            sys::TYPE_I64 => serializer.serialize_i64(node.integer),
            sys::TYPE_F64 => serializer.serialize_f64(node.real),
            sys::TYPE_STRING => {
                // The immutable owner checked text before publishing this node.
                let bytes = unsafe { std::slice::from_raw_parts(node.text.cast(), node.text_len) };
                serializer.serialize_str(unsafe { std::str::from_utf8_unchecked(bytes) })
            }
            sys::TYPE_BYTES => {
                let bytes = unsafe { std::slice::from_raw_parts(node.text.cast(), node.text_len) };
                if self.native_bytes {
                    return serializer.serialize_bytes(bytes);
                }
                serializer.collect_str(&base64::display::Base64Display::new(
                    bytes,
                    &base64::engine::general_purpose::STANDARD,
                ))
            }
            sys::TYPE_OBJECT => {
                let mut map =
                    serializer.serialize_map(Some(value.len().map_err(S::Error::custom)?))?;
                for entry in value.iter().map_err(S::Error::custom)? {
                    let (key, child) = entry.map_err(S::Error::custom)?;
                    map.serialize_entry(
                        key.ok_or_else(|| S::Error::custom("missing object key"))?,
                        &Ordered {
                            value: child,
                            native_bytes: self.native_bytes,
                        },
                    )?;
                }
                map.end()
            }
            sys::TYPE_ARRAY => {
                let mut array =
                    serializer.serialize_seq(Some(value.len().map_err(S::Error::custom)?))?;
                for entry in value.iter().map_err(S::Error::custom)? {
                    let (_, child) = entry.map_err(S::Error::custom)?;
                    array.serialize_element(&Ordered {
                        value: child,
                        native_bytes: self.native_bytes,
                    })?;
                }
                array.end()
            }
            _ => Err(S::Error::custom("unsupported view value")),
        }
    }
}
impl ValueRef<'_> {
    /// Internal native-copy route; ordinary JSON export keeps canonical key order.
    pub fn to_json_stored(self) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&Ordered {
            value: self,
            native_bytes: false,
        })
        .map_err(|_| corrupt())
    }
}
impl MessageView {
    /// Format the complete envelope directly from its immutable data.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        let tags = self.tags()?;
        let mut wire = crate::interface_wire::MessageWire::new(
            self.seq,
            crate::api::format_ts(self.time)?,
            tags,
            (),
        )
        .with_sender(self.sender().map(str::to_owned))
        .with_source(self.source().map(str::to_owned));
        wire.meta.types = self.json_byte_types()?;
        wire.write_json_envelope(self.retained_bytes(), |out| {
            if let Some(data) = self.stored_json_data() {
                out.extend_from_slice(data);
                return Ok(());
            }
            let text = self.text_snapshot();
            let data = text
                .parsed
                .value()
                .child(text.parsed.root() + self.data().offset);
            data.write_json(out)
        })
        .map_err(|_| corrupt())
    }
}
impl<D, T: serde::Serialize> crate::interface_wire::MessageWire<D, T> {
    pub(crate) fn write_json_envelope(
        &self,
        estimated_size: usize,
        write_data: impl FnOnce(&mut Vec<u8>) -> serde_json::Result<()>,
    ) -> serde_json::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(estimated_size);
        // Match the field order of MessageWire's Serde implementation.
        out.extend_from_slice(b"{\"seq\":");
        serde_json::to_writer(&mut out, &self.seq)?;
        out.extend_from_slice(b",\"time\":");
        serde_json::to_writer(&mut out, &self.time)?;
        out.extend_from_slice(b",\"meta\":");
        serde_json::to_writer(&mut out, &self.meta)?;
        out.extend_from_slice(b",\"data\":");
        write_data(&mut out)?;
        out.push(b'}');
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stored_order_preserves_values_and_native_iteration() {
        let encoded = br#"{"meta":{"tags":[]},"data":{"z":1,"a":2,"__proto__":7,"zero":-0.0,"text":"a\u0000b","large":9223372036854775807}}"#;
        let view = MessageView::from_text_body(encoded.to_vec(), u64::MAX, 1, 0).unwrap();
        let data = view.data();
        let bytes = data.to_json_stored().unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let keys = data
            .iter()
            .unwrap()
            .map(|entry| entry.unwrap().0.unwrap())
            .collect::<Vec<_>>();
        let positions = keys
            .iter()
            .map(|key| {
                text.find(&format!("{}:", serde_json::to_string(key).unwrap()))
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert!(positions.windows(2).all(|p| p[0] < p[1]));
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value["zero"].as_f64().unwrap().to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(value["large"].as_i64(), Some(i64::MAX));
        assert_eq!(value["text"], "a\0b");
        let full: serde_json::Value = serde_json::from_slice(&view.to_json().unwrap()).unwrap();
        assert_eq!(full["seq"].as_u64(), Some(u64::MAX));
        assert_eq!(full["time"], "1970-01-01T00:00:00.000000001Z");
        assert_eq!(full["data"], value);
    }
}

#[derive(serde::Serialize)]
pub(super) struct FeedFields<'a> {
    pub(super) tags: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) source: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) meta: Option<FeedMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) durability: Option<&'a str>,
}

#[derive(serde::Serialize)]
pub(super) struct FeedMetadata {
    pub(super) types: std::collections::BTreeMap<String, String>,
}

impl MessageView {
    pub fn write_feed_json(
        &self,
        payload: &mut Vec<u8>,
        source: Option<&str>,
        durability: Option<&str>,
    ) -> Result<(), Error> {
        let types = self.json_byte_types()?;
        let tags = self.tags()?;
        super::validate_tags(tags.iter().copied())?;
        let fields = FeedFields {
            tags,
            source: self.source().or(source),
            meta: (!types.is_empty()).then_some(FeedMetadata { types }),
            durability,
        };
        payload.extend_from_slice(br#"{"data":"#);
        if let Some(data) = self.stored_json_data() {
            payload.extend_from_slice(data);
        } else {
            let text = self.text_snapshot();
            text.parsed
                .value()
                .child(text.parsed.root() + self.data().offset)
                .write_json(payload)
                .map_err(|_| corrupt())?;
        }
        write_feed_fields(payload, &fields)
    }
}

pub(super) fn write_feed_fields(
    payload: &mut Vec<u8>,
    fields: &FeedFields<'_>,
) -> Result<(), Error> {
    let fields = serde_json::to_vec(fields).map_err(|_| corrupt())?;
    payload.push(b',');
    payload.extend_from_slice(&fields[1..]);
    Ok(())
}
