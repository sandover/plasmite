//! Convert one bounded YAML document to a JSON value as the parser yields events.

use libyaml_rs as yaml;
use plasmite::api::{Error, ErrorKind};
use serde_json::{Map, Number, Value};
use std::{ffi::CStr, mem::MaybeUninit, slice, str};

const MAX_DEPTH: usize = 128;

pub(super) fn parse_document(input: &[u8], max_events: usize) -> Result<Value, Error> {
    let mut raw = MaybeUninit::uninit();
    // The parser borrows input until it is dropped. Keep its storage in this scope.
    unsafe {
        if yaml::yaml_parser_initialize(raw.as_mut_ptr()).fail {
            return Err(invalid("could not initialize YAML parser"));
        }
        yaml::yaml_parser_set_encoding(raw.as_mut_ptr(), yaml::YAML_UTF8_ENCODING);
        yaml::yaml_parser_set_input_string(raw.as_mut_ptr(), input.as_ptr(), input.len() as u64);
    }
    let mut parser = Parser {
        raw: &mut raw,
        remaining: max_events,
    };
    parser.expect(yaml::YAML_STREAM_START_EVENT)?;
    let document = parser.next()?;
    if document.0.type_ == yaml::YAML_STREAM_END_EVENT {
        return Ok(Value::Null);
    }
    if document.0.type_ != yaml::YAML_DOCUMENT_START_EVENT {
        return Err(invalid("invalid YAML document"));
    }
    let start = parser.next()?;
    let value = parser.value(start, 0)?;
    parser.expect(yaml::YAML_DOCUMENT_END_EVENT)?;
    parser.expect(yaml::YAML_STREAM_END_EVENT)?;
    Ok(value)
}

struct Parser<'a> {
    raw: &'a mut MaybeUninit<yaml::yaml_parser_t>,
    remaining: usize,
}

impl Drop for Parser<'_> {
    fn drop(&mut self) {
        // The constructor initializes raw, and the parser is its sole owner.
        unsafe { yaml::yaml_parser_delete(self.raw.as_mut_ptr()) };
    }
}

struct Event(yaml::yaml_event_t);

impl Drop for Event {
    fn drop(&mut self) {
        // Each successful parse transfers one event to this guard.
        unsafe { yaml::yaml_event_delete(&mut self.0) };
    }
}

impl Parser<'_> {
    fn next(&mut self) -> Result<Event, Error> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| invalid("YAML document has too many events"))?;
        let mut event = MaybeUninit::uninit();
        // libyaml initializes and transfers the event only on success.
        unsafe {
            let parser = self.raw.as_mut_ptr();
            if yaml::yaml_parser_parse(parser, event.as_mut_ptr()).fail {
                let mark = (&*parser).problem_mark;
                return Err(invalid(format!(
                    "invalid YAML at line {}, column {}",
                    mark.line + 1,
                    mark.column + 1
                )));
            }
            Ok(Event(event.assume_init()))
        }
    }

    fn expect(&mut self, kind: yaml::yaml_event_type_t) -> Result<(), Error> {
        if self.next()?.0.type_ != kind {
            return Err(invalid("invalid YAML document boundary"));
        }
        Ok(())
    }

    fn value(&mut self, start: Event, depth: usize) -> Result<Value, Error> {
        if depth >= MAX_DEPTH {
            return Err(invalid("YAML nesting limit exceeded"));
        }
        // Each tag and scalar pointer belongs to start, which stays live here.
        match start.0.type_ {
            yaml::YAML_SCALAR_EVENT => start.scalar(false),
            yaml::YAML_SEQUENCE_START_EVENT => {
                // The event owns the tag for the duration of this check.
                reject_local_tag(unsafe { tag_bytes(&start, start.0.data.sequence_start.tag) })?;
                let mut values = Vec::new();
                loop {
                    let event = self.next()?;
                    if event.0.type_ == yaml::YAML_SEQUENCE_END_EVENT {
                        return Ok(Value::Array(values));
                    }
                    values.push(self.value(event, depth + 1)?);
                }
            }
            yaml::YAML_MAPPING_START_EVENT => {
                // The event owns the tag for the duration of this check.
                reject_local_tag(unsafe { tag_bytes(&start, start.0.data.mapping_start.tag) })?;
                let mut values = Map::new();
                loop {
                    let key = self.next()?;
                    if key.0.type_ == yaml::YAML_MAPPING_END_EVENT {
                        return Ok(Value::Object(values));
                    }
                    if key.0.type_ != yaml::YAML_SCALAR_EVENT {
                        return Err(invalid("YAML object keys must be strings"));
                    }
                    let Value::String(key) = key.scalar(true)? else {
                        return Err(invalid("YAML object keys must be strings"));
                    };
                    if values.contains_key(&key) {
                        return Err(invalid("duplicate YAML object key"));
                    }
                    let event = self.next()?;
                    values.insert(key, self.value(event, depth + 1)?);
                }
            }
            yaml::YAML_ALIAS_EVENT => Err(invalid("YAML aliases are not supported")),
            _ => Err(invalid("invalid YAML value")),
        }
    }
}

impl Event {
    fn scalar(&self, is_key: bool) -> Result<Value, Error> {
        // Only scalar events reach this method. The event owns both buffers.
        let (text, tag, plain) = unsafe {
            let scalar = self.0.data.scalar;
            let text = slice::from_raw_parts(scalar.value, scalar.length as usize);
            let tag = tag_bytes(self, scalar.tag);
            (text, tag, scalar.style == yaml::YAML_PLAIN_SCALAR_STYLE)
        };
        let text = str::from_utf8(text).map_err(|_| invalid("invalid UTF-8 in YAML scalar"))?;
        if is_key && text == "<<" && plain && tag.is_empty() {
            return Err(invalid("YAML merge keys are not supported"));
        }
        reject_local_tag(tag)?;
        match tag {
            b"" if plain => plain_scalar(text),
            b"tag:yaml.org,2002:null" if is_null(text) => Ok(Value::Null),
            b"tag:yaml.org,2002:bool"
            | b"tag:yaml.org,2002:int"
            | b"tag:yaml.org,2002:float"
            | b"tag:yaml.org,2002:null"
            | b"tag:yaml.org,2002:timestamp"
            | b"tag:yaml.org,2002:map"
            | b"tag:yaml.org,2002:seq" => Err(invalid("unsupported YAML tagged scalar")),
            _ => Ok(Value::String(text.into())),
        }
    }
}

// tag must be null or a libyaml tag pointer owned by event.
unsafe fn tag_bytes(_event: &Event, tag: *const u8) -> &[u8] {
    if tag.is_null() {
        return b"";
    }
    unsafe { CStr::from_ptr(tag.cast()).to_bytes() }
}

fn reject_local_tag(tag: &[u8]) -> Result<(), Error> {
    if tag.starts_with(b"!") {
        return Err(invalid("YAML tags are not supported"));
    }
    Ok(())
}

fn is_null(text: &str) -> bool {
    matches!(text, "null" | "Null" | "NULL" | "~")
}

fn boolean(text: &str) -> Option<bool> {
    match text {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

fn plain_scalar(text: &str) -> Result<Value, Error> {
    if text.is_empty() || is_null(text) {
        return Ok(Value::Null);
    }
    if let Some(value) = boolean(text) {
        return Ok(Value::Bool(value));
    }
    if let Some(value) = integer(text)? {
        return Ok(value);
    }
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !(digits.len() > 1 && digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()))
        && let Some(value) = float(text)?
    {
        return Ok(value);
    }
    Ok(Value::String(text.into()))
}

fn integer(text: &str) -> Result<Option<Value>, Error> {
    let negative = text.starts_with('-');
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (digits, radix) = if let Some(rest) = digits.strip_prefix("0x") {
        (rest, 16)
    } else if let Some(rest) = digits.strip_prefix("0o") {
        (rest, 8)
    } else if let Some(rest) = digits.strip_prefix("0b") {
        (rest, 2)
    } else {
        if digits.len() > 1 && digits.starts_with('0') {
            return Ok(None);
        }
        (digits, 10)
    };
    if digits.is_empty() || !digits.chars().all(|digit| digit.is_digit(radix)) {
        return Ok(None);
    }
    let out_of_range = || invalid("YAML number is outside JSON's range");
    let magnitude = u64::from_str_radix(digits, radix).map_err(|_| out_of_range())?;
    let number = if negative {
        let signed = i64::try_from(-i128::from(magnitude)).map_err(|_| out_of_range())?;
        Number::from(signed)
    } else {
        Number::from(magnitude)
    };
    Ok(Some(Value::Number(number)))
}

fn float(text: &str) -> Result<Option<Value>, Error> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned.eq_ignore_ascii_case(".inf") || unsigned.eq_ignore_ascii_case(".nan") {
        return Err(invalid("YAML contains a non-finite number"));
    }
    let Ok(value) = text.parse::<f64>() else {
        return Ok(None);
    };
    if let Some(number) = Number::from_f64(value) {
        return Ok(Some(Value::Number(number)));
    }
    if unsigned.bytes().any(|byte| byte.is_ascii_digit()) {
        return Err(invalid("YAML contains a non-finite number"));
    }
    Ok(None)
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Usage).with_message(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_scalar_spelling_and_rejects_numeric_overflow() {
        let document = b"negative: -000123\nhex: -0x10\ntext: !!str 12\n'<<': literal\n";
        assert_eq!(
            parse_document(document, 100).unwrap(),
            json!({"negative": "-000123", "hex": -16, "text": "12", "<<": "literal"})
        );
        for document in [
            "x: 1e400",
            "x: -.nan",
            "x: -9223372036854775809",
            "x: !!int 12",
        ] {
            assert!(
                parse_document(document.as_bytes(), 100).is_err(),
                "{document}"
            );
        }
    }

    #[test]
    fn rejects_duplicate_keys_and_limits_parser_work() {
        let nested = format!("x: {}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        for document in ["x: 1\n'x': 2", nested.as_str()] {
            assert!(parse_document(document.as_bytes(), 1000).is_err());
        }
        assert!(parse_document(b"x: [1, 2, 3]", 5).is_err());
    }
}
