//! Message bodies shared by UDP and serial links.
#![allow(clippy::result_large_err)]

use crate::api::{Error, ErrorKind};
use crate::view::MessageView;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

const BYTE_FIELD: &str = "/data/bytes";
const BYTE_TYPE: &str = "bytes/base64";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    types: BTreeMap<String, String>,
    #[serde(
        default,
        deserialize_with = "optional_source",
        skip_serializing_if = "Option::is_none"
    )]
    source: Option<String>,
}

fn optional_source<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

impl Metadata {
    fn is_empty(&self) -> bool {
        self.types.is_empty() && self.source.is_none()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonFeed<'a> {
    #[serde(borrow)]
    data: &'a RawValue,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    meta: Metadata,
}

fn invalid_feed() -> Error {
    Error::new(ErrorKind::Usage).with_message("invalid device feed")
}

pub fn split_udp_feed(packet: &[u8]) -> Result<(&str, &[u8]), Error> {
    let separator = memchr::memchr(0, packet).ok_or_else(invalid_feed)?;
    let name = std::str::from_utf8(&packet[..separator]).map_err(|_| invalid_feed())?;
    super::udp::validate_pool_name(name)?;
    Ok((name, &packet[separator + 1..]))
}

pub fn decode_feed(
    body: &[u8],
    fallback_source: Option<&str>,
    extra_tags: &[String],
) -> Result<MessageView, Error> {
    match body.first() {
        Some(b'{') => {
            let JsonFeed {
                data,
                mut tags,
                meta,
            } = serde_json::from_slice(body).map_err(|error| invalid_feed().with_source(error))?;
            tags.extend_from_slice(extra_tags);
            MessageView::from_typed_json_bytes(
                data,
                tags,
                meta.source.or_else(|| fallback_source.map(str::to_owned)),
                None,
                meta.types,
            )
        }
        Some(0) => MessageView::from_typed_json(
            &serde_json::json!({ "bytes": STANDARD.encode(&body[1..]) }),
            extra_tags.to_vec(),
            fallback_source.map(str::to_owned),
            BTreeMap::from([(BYTE_FIELD.to_owned(), BYTE_TYPE.to_owned())]),
        ),
        _ => Err(invalid_feed()),
    }
}

pub(super) fn encode_feed(
    view: &MessageView,
    default_source: Option<&str>,
) -> Result<Vec<u8>, Error> {
    view.validate_feed_tags()?;
    #[derive(Serialize)]
    struct Body<'a> {
        data: &'a RawValue,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tags: Vec<&'a str>,
        #[serde(skip_serializing_if = "Metadata::is_empty")]
        meta: Metadata,
    }
    let encoded;
    let json = match view.stored_json_data() {
        Some(data) => data,
        None => {
            encoded = view.data().to_json_stored()?;
            &encoded
        }
    };
    let data: &RawValue =
        serde_json::from_slice(json).map_err(|error| invalid_feed().with_source(error))?;
    let meta = Metadata {
        types: view.json_byte_types()?,
        source: view.source().or(default_source).map(str::to_owned),
    };
    serde_json::to_vec(&Body {
        data,
        tags: view.tags()?,
        meta,
    })
    .map_err(|error| invalid_feed().with_source(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_feed_keeps_order_and_numeric_tokens() {
        #[derive(Deserialize)]
        struct Data {
            a: u8,
        }
        let data = br#"{"z":1e+20, "a":2,"a":3}"#;
        let packet = [br#"{"data":"#.as_slice(), data, b"}"].concat();
        let view = decode_feed(&packet, None, &[]).unwrap();
        assert_eq!(view.stored_json_data().unwrap(), data);
        assert_eq!(view.data().get("a").unwrap().unwrap().integer(), Some(3));
        assert_eq!(view.data().decode::<Data>().unwrap().a, 3);
    }

    #[test]
    fn accepts_bytes_and_declared_source_and_rejects_other_feed_metadata() {
        let raw = decode_feed(b"\x00\x00\xff", Some("serial"), &["imu".into()]).unwrap();
        let packet = encode_feed(&raw, None).unwrap();
        let copy = decode_feed(&packet, Some("fallback"), &[]).unwrap();
        assert_eq!(copy.source(), Some("serial"));
        assert_eq!(copy.tags().unwrap(), ["imu"]);
        assert_eq!(
            copy.data().get("bytes").unwrap().unwrap().span().unwrap(),
            &[0, 255]
        );
        for body in [
            br#"{"data":{},"meta":{"sender":"someone"}}"#.as_slice(),
            br#"{"data":{},"meta":{"tags":[]}}"#,
            br#"{"data":{},"meta":{"unknown":0}}"#,
            br#"{"data":{},"meta":{"source":null}}"#,
            br#"{"data":{},"meta":{"source":"one","source":"two"}}"#,
            br#"{"data":{},"data":{}}"#,
            br#"{"data":[]}"#,
            br#"{"data":{}}{}"#,
        ] {
            assert!(decode_feed(body, None, &[]).is_err());
        }
    }
}
