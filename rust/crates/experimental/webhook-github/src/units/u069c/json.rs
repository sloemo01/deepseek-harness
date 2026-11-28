//! JavaScript-compatible JSON parsing and serialization used by the signed payload boundary.
//!
//! `JSON.parse` in the oracle represents every number as an IEEE-754 double. A direct serde parse
//! would instead preserve integer lexemes exactly, so this parser performs JSON syntax itself and
//! converts each numeric lexeme through Rust's correctly-rounded `f64` parser. It rejects non-finite
//! results and negative zero at the same point as `snapshotJsonValue`.

use std::fmt::Write as _;

use serde_json::{Map, Number, Value};

use super::types::GitHubJsonObject;

const MAX_JSON_DEPTH: usize = 1024;
const MAX_SAFE_INTEGER_DOUBLE: f64 = 9_007_199_254_740_992.0;

/// Failure classes distinguished by the oracle's response text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonParseFailure {
    /// The request text is not syntactically valid JSON.
    InvalidJson,
    /// The root is syntactically valid but not an object.
    NotObject,
    /// The JSON cannot round-trip losslessly in the oracle's JSON-value rules.
    NotLossless,
}

struct Parser<'a> {
    input: &'a str,
    position: usize,
}

/// Whether one object key is a canonical ECMAScript array-index property key.
fn canonical_array_index(key: &str) -> Option<u32> {
    if key.is_empty() || key.len() > 10 || !key.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let value = key.parse::<u32>().ok()?;
    (value != u32::MAX && value.to_string() == key).then_some(value)
}

/// Apply ECMAScript own-property order to one parsed object: ascending canonical integer-index keys
/// first, then remaining string keys in first-insertion order.
fn reorder_js_object(object: Map<String, Value>) -> Map<String, Value> {
    let mut indexed = Vec::new();
    let mut strings = Vec::new();
    for (key, value) in object {
        if let Some(index) = canonical_array_index(&key) {
            indexed.push((index, key, value));
        } else {
            strings.push((key, value));
        }
    }
    indexed.sort_by_key(|(index, _, _)| *index);
    let mut reordered = Map::new();
    for (_, key, value) in indexed {
        reordered.insert(key, value);
    }
    for (key, value) in strings {
        reordered.insert(key, value);
    }
    reordered
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, position: 0 }
    }

    fn remaining(&self) -> &'a str {
        &self.input[self.position..]
    }

    fn peek_byte(&self) -> Option<u8> {
        self.input.as_bytes().get(self.position).copied()
    }

    fn consume_byte(&mut self, byte: u8) -> bool {
        if self.peek_byte() == Some(byte) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect_byte(&mut self, byte: u8) -> Result<(), JsonParseFailure> {
        if self.consume_byte(byte) {
            Ok(())
        } else {
            Err(JsonParseFailure::InvalidJson)
        }
    }

    fn next_char(&mut self) -> Option<char> {
        let character = self.remaining().chars().next()?;
        self.position += character.len_utf8();
        Some(character)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek_byte(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.position += 1;
        }
    }

    fn parse_root(&mut self) -> Result<Value, JsonParseFailure> {
        self.skip_whitespace();
        let value = self.parse_value(0)?;
        self.skip_whitespace();
        if self.position == self.input.len() {
            Ok(value)
        } else {
            Err(JsonParseFailure::InvalidJson)
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, JsonParseFailure> {
        if depth >= MAX_JSON_DEPTH {
            return Err(JsonParseFailure::InvalidJson);
        }
        match self.peek_byte().ok_or(JsonParseFailure::InvalidJson)? {
            b'n' => {
                self.literal("null")?;
                Ok(Value::Null)
            }
            b't' => {
                self.literal("true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Ok(Value::Bool(false))
            }
            b'"' => Ok(Value::String(self.parse_string()?)),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(JsonParseFailure::InvalidJson),
        }
    }

    fn literal(&mut self, literal: &str) -> Result<(), JsonParseFailure> {
        if self.remaining().starts_with(literal) {
            self.position += literal.len();
            Ok(())
        } else {
            Err(JsonParseFailure::InvalidJson)
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, JsonParseFailure> {
        self.expect_byte(b'[')?;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.consume_byte(b']') {
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_whitespace();
            items.push(self.parse_value(depth)?);
            self.skip_whitespace();
            if self.consume_byte(b']') {
                return Ok(Value::Array(items));
            }
            self.expect_byte(b',')?;
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, JsonParseFailure> {
        self.expect_byte(b'{')?;
        let mut object = Map::new();
        self.skip_whitespace();
        if self.consume_byte(b'}') {
            return Ok(Value::Object(object));
        }
        loop {
            self.skip_whitespace();
            if self.peek_byte() != Some(b'"') {
                return Err(JsonParseFailure::InvalidJson);
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect_byte(b':')?;
            self.skip_whitespace();
            let value = self.parse_value(depth)?;
            object.insert(key, value);
            self.skip_whitespace();
            if self.consume_byte(b'}') {
                return Ok(Value::Object(reorder_js_object(object)));
            }
            self.expect_byte(b',')?;
        }
    }

    fn hex4(&mut self) -> Result<u16, JsonParseFailure> {
        if self.position + 4 > self.input.len() {
            return Err(JsonParseFailure::InvalidJson);
        }
        let digits = &self.input[self.position..self.position + 4];
        let mut value = 0u16;
        for byte in digits.bytes() {
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err(JsonParseFailure::InvalidJson),
            };
            value = value * 16 + u16::from(digit);
        }
        self.position += 4;
        Ok(value)
    }

    fn parse_unicode_escape(&mut self) -> Result<char, JsonParseFailure> {
        let first = self.hex4()?;
        if (0xd800..=0xdbff).contains(&first) {
            if self.remaining().starts_with("\\u") {
                self.position += 2;
                let second = self.hex4()?;
                if (0xdc00..=0xdfff).contains(&second) {
                    let scalar = 0x1_0000
                        + ((u32::from(first) - 0xd800) << 10)
                        + (u32::from(second) - 0xdc00);
                    return char::from_u32(scalar).ok_or(JsonParseFailure::NotLossless);
                }
            }
            // Rust strings cannot represent ECMAScript's lone UTF-16 surrogate. Reject it as
            // non-lossless rather than silently changing bytes covered by the webhook signature.
            return Err(JsonParseFailure::NotLossless);
        }
        if (0xdc00..=0xdfff).contains(&first) {
            return Err(JsonParseFailure::NotLossless);
        }
        char::from_u32(u32::from(first)).ok_or(JsonParseFailure::InvalidJson)
    }

    fn parse_string(&mut self) -> Result<String, JsonParseFailure> {
        self.expect_byte(b'"')?;
        let mut output = String::new();
        loop {
            let character = self.next_char().ok_or(JsonParseFailure::InvalidJson)?;
            match character {
                '"' => return Ok(output),
                '\\' => {
                    let escape = self.next_char().ok_or(JsonParseFailure::InvalidJson)?;
                    match escape {
                        '"' => output.push('"'),
                        '\\' => output.push('\\'),
                        '/' => output.push('/'),
                        'b' => output.push('\u{0008}'),
                        'f' => output.push('\u{000c}'),
                        'n' => output.push('\n'),
                        'r' => output.push('\r'),
                        't' => output.push('\t'),
                        'u' => output.push(self.parse_unicode_escape()?),
                        _ => return Err(JsonParseFailure::InvalidJson),
                    }
                }
                '\u{0000}'..='\u{001f}' => return Err(JsonParseFailure::InvalidJson),
                _ => output.push(character),
            }
        }
    }

    fn parse_number(&mut self) -> Result<Value, JsonParseFailure> {
        let start = self.position;
        self.consume_byte(b'-');
        if self.consume_byte(b'0') {
            // Leading zero is the complete integer part.
        } else {
            if !matches!(self.peek_byte(), Some(b'1'..=b'9')) {
                return Err(JsonParseFailure::InvalidJson);
            }
            self.position += 1;
            while matches!(self.peek_byte(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        if self.consume_byte(b'.') {
            if !matches!(self.peek_byte(), Some(b'0'..=b'9')) {
                return Err(JsonParseFailure::InvalidJson);
            }
            while matches!(self.peek_byte(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if !matches!(self.peek_byte(), Some(b'0'..=b'9')) {
                return Err(JsonParseFailure::InvalidJson);
            }
            while matches!(self.peek_byte(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }

        let text = &self.input[start..self.position];
        let number = text
            .parse::<f64>()
            .map_err(|_unreachable_after_syntax_check| JsonParseFailure::InvalidJson)?;
        if !number.is_finite() || (number == 0.0 && number.is_sign_negative()) {
            return Err(JsonParseFailure::NotLossless);
        }
        let number_value = if number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER_DOUBLE {
            // serde's f64 JSON representation appends `.0` where JavaScript prints an integer.
            // Within the exact-integer range an integer Number is the same JavaScript double value.
            Number::from(number as i64)
        } else {
            Number::from_f64(number).ok_or(JsonParseFailure::NotLossless)?
        };
        Ok(Value::Number(number_value))
    }
}

/// Parse the signed body with the oracle's distinction between malformed JSON, non-object roots,
/// and non-lossless numbers.
pub fn parse_github_json_object(body: &str) -> Result<GitHubJsonObject, JsonParseFailure> {
    match Parser::new(body).parse_root()? {
        Value::Object(object) => Ok(object),
        _ => Err(JsonParseFailure::NotObject),
    }
}

/// ECMAScript `Number.prototype.toString` formatting for a finite JSON number.
pub fn js_number_to_string(number: &Number) -> String {
    if let Some(integer) = number.as_i64() {
        integer.to_string()
    } else if let Some(integer) = number.as_u64() {
        integer.to_string()
    } else if let Some(float) = number.as_f64() {
        ryu_js::Buffer::new().format(float).to_owned()
    } else {
        String::new()
    }
}

fn escape_json_string(text: &str, output: &mut String) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0000}'..='\u{001f}' => {
                write!(output, "\\u{:04x}", character as u32)
                    .expect("writing to String cannot fail");
            }
            _ => output.push(character),
        }
    }
    output.push('"');
}

/// Compact serialization matching `JSON.stringify` for lossless JSON values.
pub fn stringify_json_value(value: &Value) -> String {
    let mut output = String::new();
    write_json_value(value, &mut output);
    output
}

fn write_json_value(value: &Value, output: &mut String) {
    match value {
        Value::Null => output.push_str("null"),
        Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        Value::Number(number) => output.push_str(&js_number_to_string(number)),
        Value::String(text) => escape_json_string(text, output),
        Value::Array(items) => {
            output.push('[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    output.push(',');
                }
                write_json_value(item, output);
            }
            output.push(']');
        }
        Value::Object(object) => {
            write_json_object_entries(
                object.iter().map(|(key, value)| (key.as_str(), value)),
                output,
            );
        }
    }
}

/// Compact object serialization with exactly the supplied entries, used to model JSON.stringify's
/// omission of JavaScript `undefined` object properties before this function is called.
pub fn stringify_object_entries<'a>(entries: impl IntoIterator<Item = (&'a str, Value)>) -> String {
    let owned: Vec<(String, Value)> = entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    let mut output = String::new();
    write_json_object_entries(
        owned.iter().map(|(key, value)| (key.as_str(), value)),
        &mut output,
    );
    output
}

fn write_json_object_entries<'a>(
    entries: impl Iterator<Item = (&'a str, &'a Value)>,
    output: &mut String,
) {
    output.push('{');
    for (index, (key, value)) in entries.enumerate() {
        if index != 0 {
            output.push(',');
        }
        escape_json_string(key, output);
        output.push(':');
        write_json_value(value, output);
    }
    output.push('}');
}

fn js_array_to_string(items: &[Value]) -> String {
    let mut output = String::new();
    for (index, item) in items.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        match item {
            Value::Null => {}
            Value::Array(nested) => output.push_str(&js_array_to_string(nested)),
            _ => output.push_str(&js_to_string(item)),
        }
    }
    output
}

/// ECMAScript `ToString` for a JSON value, used by the oracle's template-string interpolation.
pub fn js_to_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => js_number_to_string(number),
        Value::String(text) => text.clone(),
        Value::Array(items) => js_array_to_string(items),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// ECMAScript `ToString` where a missing property read produced `undefined`.
pub fn js_to_string_optional(value: Option<&Value>) -> String {
    value.map_or_else(|| "undefined".to_owned(), js_to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_js_double_semantics() {
        let object = parse_github_json_object(
            r#"{"rounded":9007199254740993,"exponent":1e2,"negativeTiny":-1e-4000}"#,
        );
        assert_eq!(object.unwrap_err(), JsonParseFailure::NotLossless);
        let object =
            parse_github_json_object(r#"{"rounded":9007199254740993,"exponent":1e2}"#).unwrap();
        assert_eq!(object["rounded"].as_i64(), Some(9_007_199_254_740_992));
        assert_eq!(object["exponent"].as_i64(), Some(100));
    }

    #[test]
    fn rejects_negative_zero_infinity_arrays_and_malformed_json() {
        assert_eq!(
            parse_github_json_object("{").unwrap_err(),
            JsonParseFailure::InvalidJson
        );
        assert_eq!(
            parse_github_json_object("[]").unwrap_err(),
            JsonParseFailure::NotObject
        );
        assert_eq!(
            parse_github_json_object(r#"{"value":-0}"#).unwrap_err(),
            JsonParseFailure::NotLossless
        );
        assert_eq!(
            parse_github_json_object(r#"{"value":1e400}"#).unwrap_err(),
            JsonParseFailure::NotLossless
        );
    }

    #[test]
    fn applies_ecmascript_integer_key_order() {
        let object = parse_github_json_object(r#"{"z":0,"10":1,"a":2,"2":3,"01":4}"#).unwrap();
        assert_eq!(
            stringify_json_value(&Value::Object(object)),
            r#"{"2":3,"10":1,"z":0,"a":2,"01":4}"#
        );
    }

    #[test]
    fn stringifies_with_javascript_number_and_escape_rules() {
        let object = parse_github_json_object(r#"{"n":1e2,"s":"a\nb\u0001","x":1e21}"#).unwrap();
        assert_eq!(
            stringify_json_value(&Value::Object(object)),
            "{\"n\":100,\"s\":\"a\\nb\\u0001\",\"x\":1e+21}"
        );
    }
}
