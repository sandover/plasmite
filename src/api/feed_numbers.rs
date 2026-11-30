//! Check JSON feed integers before a general JSON decoder can round them.
use super::{Error, ErrorKind};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

pub(crate) fn integer_message(value: &str, path: &str) -> String {
    format!("integer {value} at {path} is outside the signed 64-bit range; send it as a string")
}

pub(crate) fn push_segment(path: &mut String, segment: &str) {
    path.push('/');
    for ch in segment.chars() {
        match ch {
            '~' => path.push_str("~0"),
            '/' => path.push_str("~1"),
            ch => path.push(ch),
        }
    }
}

/// Check a raw application object. The caller still validates the JSON syntax.
pub fn check_feed_integers(data: &[u8]) -> Result<(), Error> {
    check_at(data, || Ok("/data".to_owned()))
}

pub(crate) fn check_at(
    data: &[u8],
    prefix: impl FnOnce() -> Result<String, Error>,
) -> Result<(), Error> {
    let mut at = 0;
    while at < data.len() {
        match data[at] {
            b'"' => {
                at += 1;
                loop {
                    let Some(next) = memchr::memchr2(b'"', b'\\', &data[at..]) else {
                        return Ok(());
                    };
                    at += next + 1;
                    if data[at - 1] == b'"' {
                        break;
                    }
                    if at == data.len() {
                        return Ok(());
                    }
                    at += 1;
                }
            }
            b'0'..=b'9' | b'-' => {
                let start = at;
                at += 1;
                while data.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                if matches!(data.get(at), Some(b'.' | b'e' | b'E')) {
                    while matches!(
                        data.get(at),
                        Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                    ) {
                        at += 1;
                    }
                    continue;
                }
                if at - start >= 19 {
                    let digits = std::str::from_utf8(&data[start..at]).expect("ASCII digits");
                    if digits.parse::<i64>().is_err() {
                        let mut path = prefix()?;
                        if let Ok(raw) = serde_json::from_slice::<&RawValue>(data) {
                            locate(raw, data[start..].as_ptr() as usize, &mut path);
                        }
                        return Err(Error::new(ErrorKind::Usage)
                            .with_message(integer_message(digits, &path)));
                    }
                }
            }
            _ => at += 1,
        }
    }
    Ok(())
}

struct RawObject<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for RawObject<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = RawObject<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut values = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    values.push(entry);
                }
                Ok(RawObject(values))
            }
        }
        deserializer.deserialize_map(Object)
    }
}

fn locate(mut raw: &RawValue, offset: usize, path: &mut String) {
    let contains_offset = |value: &RawValue| {
        let start = value.get().as_ptr() as usize;
        (start..start + value.get().len()).contains(&offset)
    };
    loop {
        match raw.get().as_bytes().first() {
            Some(b'{') => {
                let Ok(RawObject(children)) = serde_json::from_str(raw.get()) else {
                    return;
                };
                let Some((key, child)) = children
                    .into_iter()
                    .find(|(_, child)| contains_offset(child))
                else {
                    return;
                };
                push_segment(path, &key);
                raw = child;
            }
            Some(b'[') => {
                let Ok(children) = serde_json::from_str::<Vec<&RawValue>>(raw.get()) else {
                    return;
                };
                let Some((index, child)) = children
                    .into_iter()
                    .enumerate()
                    .find(|(_, child)| contains_offset(child))
                else {
                    return;
                };
                push_segment(path, &index.to_string());
                raw = child;
            }
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_signed_limits_and_explicit_floats() {
        check_feed_integers(
            br#"{"signed":[-9223372036854775808,9223372036854775807],"float":[1e20,9223372036854775808.0],"text":"-9223372036854775809"}"#,
        )
        .unwrap();
    }

    #[test]
    fn reports_the_exact_token_and_pointer() {
        for (number, data) in [
            (
                "9223372036854775808",
                br#"{"a/b":{"~x":[0,9223372036854775808]},"a/b":{}}"#.as_slice(),
            ),
            (
                "-9223372036854775809",
                br#"{"a/b":{"~x":[0,-9223372036854775809]}}"#.as_slice(),
            ),
        ] {
            let error = check_feed_integers(data).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Usage);
            assert_eq!(
                error.message(),
                Some(integer_message(number, "/data/a~1b/~0x/1").as_str())
            );
        }
    }
}
