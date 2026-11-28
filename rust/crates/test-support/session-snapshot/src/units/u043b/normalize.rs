//! Pure ACP transcript and session-log normalizers.
//!
//! Ported from `packages/test-support/session-snapshot/src/normalize.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use dsh_prelude::serde_json::{self, Map, Value, json};

use super::session_files::session_header_version;

const SESSION_ID: &str = "{{sessionId}}";
const MESSAGE_ID: &str = "{{messageId}}";
const USED_TOKENS: &str = "{{usedTokens}}";
const CWD: &str = "{{cwd}}";
const SYSTEM: &str = "{{system}}";
const TOOLS: &str = "{{tools}}";
const EVENT_TIME: &str = "{{eventTime}}";
const EVENT_OMITTED_BYTES: &str = "{{eventOmittedBytes}}";
const SOURCE_SESSION_FORMAT: &str = "{{sourceSessionFormatVersion}}";
const CURRENT_SESSION_FORMAT_VERSION: u64 = 4;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Result type for parsing, validation, and normalization helpers.
pub type NormalizeResult<T> = Result<T, String>;

/// Inputs the normalizers need to recognize a run's volatile values.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizeContext {
    /// The session id(s) the run issued — replaced with `{{sessionId}}`.
    pub session_ids: Vec<String>,
    /// The generated cwd the run used — replaced with `{{cwd}}`.
    pub cwd: String,
    /// Other filesystem spellings of the same cwd.
    pub cwd_aliases: Option<Vec<String>>,
}

impl NormalizeContext {
    /// Construct a context without cwd aliases.
    pub fn new(session_ids: Vec<String>, cwd: impl Into<String>) -> Self {
        Self {
            session_ids,
            cwd: cwd.into(),
            cwd_aliases: None,
        }
    }
}

/// How cwd-rooted path separators are represented after the cwd is tokenized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CwdPathMode {
    /// Use `/` for shared goldens.
    #[default]
    Canonical,
    /// Preserve captured separators for a platform-specific golden.
    Native,
}

/// Whether typed opaque ids are rewritten by the single-log normalizers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdentityMode {
    /// Redact typed ids and arbitrary UUID-like prose.
    #[default]
    Legacy,
    /// Keep already-redacted typed ids and arbitrary UUID-like prose unchanged.
    Preserve,
}

/// Optional controls shared by stdout and session-log normalization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NormalizeOptions {
    /// Separator output control; shared canonical paths are the default.
    pub cwd_path_mode: Option<CwdPathMode>,
    /// Identity redaction control; legacy redaction is the default.
    pub identity_mode: Option<IdentityMode>,
}

impl NormalizeOptions {
    fn cwd_path_mode(self) -> CwdPathMode {
        self.cwd_path_mode.unwrap_or_default()
    }

    fn identity_mode(self) -> IdentityMode {
        self.identity_mode.unwrap_or_default()
    }
}

/// Comparison controls for complete primary and child Session logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionSnapshotComparisonOptions {
    /// Use `/` for shared goldens, or preserve captured separators.
    pub cwd_path_mode: Option<CwdPathMode>,
    /// Inputs are captured native writer output.
    pub native_writer_output: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct ModelRequestScrubOptions {
    system: bool,
    tools: bool,
}

fn parse_json_line(line: &str) -> NormalizeResult<Value> {
    let mut parser = JsonLineParser {
        text: line,
        position: 0,
    };
    let value = parser.parse_value()?;
    parser.skip_whitespace();
    if parser.position != line.len() {
        return Err(format!("trailing characters at offset {}", parser.position));
    }
    Ok(value)
}

struct JsonLineParser<'a> {
    text: &'a str,
    position: usize,
}

impl JsonLineParser<'_> {
    fn skip_whitespace(&mut self) {
        while self
            .text
            .as_bytes()
            .get(self.position)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        {
            self.position += 1;
        }
    }

    fn parse_value(&mut self) -> NormalizeResult<Value> {
        self.skip_whitespace();
        match self.text.as_bytes().get(self.position).copied() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(Value::String),
            Some(b't') => self.parse_literal("true", Value::Bool(true)),
            Some(b'f') => self.parse_literal("false", Value::Bool(false)),
            Some(b'n') => self.parse_literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            _ => Err(format!("unexpected token at offset {}", self.position)),
        }
    }

    fn parse_literal(&mut self, literal: &str, value: Value) -> NormalizeResult<Value> {
        if self.text[self.position..].starts_with(literal) {
            self.position += literal.len();
            Ok(value)
        } else {
            Err(format!("unexpected token at offset {}", self.position))
        }
    }

    fn parse_string(&mut self) -> NormalizeResult<String> {
        let start = self.position;
        let Some(end) = scan_json_string_end(self.text, start) else {
            return Err(format!("unterminated string at offset {start}"));
        };
        let parsed = serde_json::from_str::<String>(&self.text[start..end])
            .map_err(|error| error.to_string())?;
        self.position = end;
        Ok(parsed)
    }

    fn parse_object(&mut self) -> NormalizeResult<Value> {
        self.position += 1;
        let mut object = serde_json::Map::new();
        self.skip_whitespace();
        if self.text.as_bytes().get(self.position) == Some(&b'}') {
            self.position += 1;
            return Ok(Value::Object(object));
        }
        loop {
            self.skip_whitespace();
            if self.text.as_bytes().get(self.position) != Some(&b'"') {
                return Err(format!("expected object key at offset {}", self.position));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.text.as_bytes().get(self.position) != Some(&b':') {
                return Err(format!("expected ':' at offset {}", self.position));
            }
            self.position += 1;
            let value = self.parse_value()?;
            object.insert(key, value);
            self.skip_whitespace();
            match self.text.as_bytes().get(self.position) {
                Some(b',') => self.position += 1,
                Some(b'}') => {
                    self.position += 1;
                    return Ok(Value::Object(object));
                }
                _ => {
                    return Err(format!(
                        "expected object separator at offset {}",
                        self.position
                    ));
                }
            }
        }
    }

    fn parse_array(&mut self) -> NormalizeResult<Value> {
        self.position += 1;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.text.as_bytes().get(self.position) == Some(&b']') {
            self.position += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.text.as_bytes().get(self.position) {
                Some(b',') => self.position += 1,
                Some(b']') => {
                    self.position += 1;
                    return Ok(Value::Array(items));
                }
                _ => {
                    return Err(format!(
                        "expected array separator at offset {}",
                        self.position
                    ));
                }
            }
        }
    }

    fn parse_number(&mut self) -> NormalizeResult<Value> {
        let start = self.position;
        let bytes = self.text.as_bytes();
        if bytes.get(self.position) == Some(&b'-') {
            self.position += 1;
        }
        match bytes.get(self.position) {
            Some(b'0') => self.position += 1,
            Some(b'1'..=b'9') => {
                while bytes.get(self.position).is_some_and(u8::is_ascii_digit) {
                    self.position += 1;
                }
            }
            _ => return Err(format!("invalid number at offset {start}")),
        }
        if bytes.get(self.position) == Some(&b'.') {
            self.position += 1;
            let digits = self.position;
            while bytes.get(self.position).is_some_and(u8::is_ascii_digit) {
                self.position += 1;
            }
            if self.position == digits {
                return Err(format!("invalid number at offset {start}"));
            }
        }
        if matches!(bytes.get(self.position), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(bytes.get(self.position), Some(b'+' | b'-')) {
                self.position += 1;
            }
            let digits = self.position;
            while bytes.get(self.position).is_some_and(u8::is_ascii_digit) {
                self.position += 1;
            }
            if self.position == digits {
                return Err(format!("invalid number at offset {start}"));
            }
        }
        let source = &self.text[start..self.position];
        let float = source
            .parse::<f64>()
            .map_err(|error| format!("invalid number at offset {start}: {error}"))?;
        if !float.is_finite() {
            return Ok(Value::Null);
        }
        serde_json::Number::from_f64(float)
            .map(Value::Number)
            .ok_or_else(|| format!("invalid number at offset {start}"))
    }
}

/// Split like JavaScript's `/\r?\n/` rather than treating a lone carriage
/// return as a line ending.
fn split_crlf_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let mut end = index;
        if end > start && text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        lines.push(&text[start..end]);
        start = index + 1;
    }
    lines.push(&text[start..]);
    lines
}

/// Object key order recovered from one source JSON line.
///
/// `serde_json`'s default map is sorted, while JavaScript object iteration and
/// `JSON.stringify` preserve insertion order. The normalizers never need order
/// for semantics, but fixture bytes are externally visible, so serialization
/// carries the order recovered from the line that produced each value.
#[derive(Default)]
struct KeyOrderNode {
    object_keys: Vec<String>,
    object_children: BTreeMap<String, KeyOrderNode>,
    array_children: Vec<KeyOrderNode>,
}

fn skip_json_whitespace(text: &str, position: &mut usize) {
    while *position < text.len()
        && matches!(text.as_bytes()[*position], b' ' | b'\t' | b'\r' | b'\n')
    {
        *position += 1;
    }
}

fn scan_json_string_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut position = start + 1;
    while position < bytes.len() {
        match bytes[position] {
            b'"' => return Some(position + 1),
            b'\\' => position += 2,
            _ => position += 1,
        }
    }
    None
}

fn parse_order_string(text: &str, position: &mut usize) -> Option<String> {
    let end = scan_json_string_end(text, *position)?;
    let parsed = serde_json::from_str::<String>(&text[*position..end]).ok()?;
    *position = end;
    Some(parsed)
}

fn parse_order_value(text: &str, position: &mut usize, node: &mut KeyOrderNode) -> Option<()> {
    skip_json_whitespace(text, position);
    match *text.as_bytes().get(*position)? {
        b'{' => {
            *position += 1;
            skip_json_whitespace(text, position);
            if text.as_bytes().get(*position) == Some(&b'}') {
                *position += 1;
                return Some(());
            }
            loop {
                skip_json_whitespace(text, position);
                let key = parse_order_string(text, position)?;
                node.object_keys.push(key.clone());
                skip_json_whitespace(text, position);
                if text.as_bytes().get(*position) != Some(&b':') {
                    return None;
                }
                *position += 1;
                let child = node.object_children.entry(key).or_default();
                parse_order_value(text, position, child)?;
                skip_json_whitespace(text, position);
                match text.as_bytes().get(*position)? {
                    b',' => *position += 1,
                    b'}' => {
                        *position += 1;
                        return Some(());
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *position += 1;
            skip_json_whitespace(text, position);
            if text.as_bytes().get(*position) == Some(&b']') {
                *position += 1;
                return Some(());
            }
            loop {
                let mut child = KeyOrderNode::default();
                parse_order_value(text, position, &mut child)?;
                node.array_children.push(child);
                skip_json_whitespace(text, position);
                match text.as_bytes().get(*position)? {
                    b',' => *position += 1,
                    b']' => {
                        *position += 1;
                        return Some(());
                    }
                    _ => return None,
                }
            }
        }
        b'"' => {
            let end = scan_json_string_end(text, *position)?;
            *position = end;
            Some(())
        }
        _ => {
            while *position < text.len()
                && !matches!(
                    text.as_bytes()[*position],
                    b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                *position += 1;
            }
            Some(())
        }
    }
}

fn key_order_for_line(line: &str) -> KeyOrderNode {
    let mut node = KeyOrderNode::default();
    let mut position = 0;
    let _ = parse_order_value(line, &mut position, &mut node);
    node
}

fn write_ordered_string(value: &str, output: &mut String) {
    output.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string()));
}

fn js_number_string(number: &serde_json::Number) -> String {
    let Some(float) = number.as_f64() else {
        return number.to_string();
    };
    if float == 0.0 {
        return "0".to_string();
    }
    if !float.is_finite() {
        return "null".to_string();
    }

    let negative = float.is_sign_negative();
    let scientific = format!("{:e}", float.abs());
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return number.to_string();
    };
    let digits = mantissa.replace('.', "");
    let digit_count = digits.len() as i32;
    let decimal_position = exponent.parse::<i32>().unwrap_or(0) + 1;
    let mut body = if decimal_position >= digit_count && decimal_position <= 21 {
        let mut value = digits.clone();
        value.push_str(&"0".repeat((decimal_position - digit_count) as usize));
        value
    } else if decimal_position > 0 && decimal_position <= 21 {
        let split = decimal_position as usize;
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if decimal_position > -6 && decimal_position <= 0 {
        format!("0.{}{}", "0".repeat((-decimal_position) as usize), digits)
    } else {
        let exponent_sign = if decimal_position - 1 >= 0 { '+' } else { '-' };
        let exponent_magnitude = (decimal_position - 1).abs();
        if digits.len() == 1 {
            format!("{digits}e{exponent_sign}{exponent_magnitude}")
        } else {
            format!(
                "{}.{}e{}{}",
                &digits[..1],
                &digits[1..],
                exponent_sign,
                exponent_magnitude
            )
        }
    };
    if negative {
        body.insert(0, '-');
    }
    body
}

fn js_object_key_order<'a>(keys: impl IntoIterator<Item = &'a String>) -> Vec<&'a String> {
    fn array_index(key: &str) -> Option<u32> {
        if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
            return None;
        }
        let index = key.parse::<u32>().ok()?;
        if index == u32::MAX || index.to_string() != key {
            return None;
        }
        Some(index)
    }
    let keys = keys.into_iter().collect::<Vec<_>>();
    let mut indexed = keys
        .iter()
        .copied()
        .filter_map(|key| array_index(key).map(|index| (index, key)))
        .collect::<Vec<_>>();
    indexed.sort_by_key(|(index, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key)| key)
        .chain(keys.into_iter().filter(|key| array_index(key).is_none()))
        .collect()
}

fn write_ordered_json(value: &Value, order: Option<&KeyOrderNode>, output: &mut String) {
    match value {
        Value::Null => output.push_str("null"),
        Value::Bool(boolean) => output.push_str(if *boolean { "true" } else { "false" }),
        Value::Number(number) => output.push_str(&js_number_string(number)),
        Value::String(text) => write_ordered_string(text, output),
        Value::Array(items) => {
            output.push('[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    output.push(',');
                }
                write_ordered_json(
                    item,
                    order.and_then(|node| node.array_children.get(index)),
                    output,
                );
            }
            output.push(']');
        }
        Value::Object(object) => {
            output.push('{');
            let mut written = HashSet::<&str>::new();
            let mut first = true;
            if let Some(node) = order {
                for key in js_object_key_order(node.object_keys.iter()) {
                    if written.contains(key.as_str()) {
                        continue;
                    }
                    let Some(item) = object.get(key) else {
                        continue;
                    };
                    if !first {
                        output.push(',');
                    }
                    first = false;
                    written.insert(key);
                    write_ordered_string(key, output);
                    output.push(':');
                    write_ordered_json(item, node.object_children.get(key), output);
                }
            }
            for (key, item) in object {
                if written.contains(key.as_str()) {
                    continue;
                }
                if !first {
                    output.push(',');
                }
                first = false;
                write_ordered_string(key, output);
                output.push(':');
                write_ordered_json(
                    item,
                    order.and_then(|node| node.object_children.get(key)),
                    output,
                );
            }
            output.push('}');
        }
    }
}

fn compact_with_order(value: &Value, order: Option<&KeyOrderNode>) -> String {
    let mut output = String::new();
    write_ordered_json(value, order, &mut output);
    output
}

fn compact_ordered(value: &Value, source_line: &str) -> String {
    let order = key_order_for_line(source_line);
    let mut output = String::new();
    write_ordered_json(value, Some(&order), &mut output);
    output
}

fn record_type(record: &Value) -> Option<&str> {
    record.get("type").and_then(Value::as_str)
}

fn object_mut(value: &mut Value) -> Option<&mut Map<String, Value>> {
    value.as_object_mut()
}

fn is_packed_fixture_row(record: &Value) -> bool {
    matches!(
        record.get("type").and_then(Value::as_str),
        Some("text-chunks" | "reasoning-chunks" | "tool-call-chunks")
    )
}

fn omit_fixture_envelope(record: &mut Map<String, Value>) {
    record.remove("seq");
    record.remove("time");
    record.remove("seq0");
    record.remove("time0");
}

fn is_hex_lower(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn is_hex_any(byte: u8) -> bool {
    byte.is_ascii_hexdigit()
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

fn consume_separators(bytes: &[u8], mut position: usize) -> usize {
    while position < bytes.len() && is_separator(bytes[position]) {
        position += 1;
    }
    position
}

fn consume_exact_hex(bytes: &[u8], mut position: usize, count: usize) -> Option<usize> {
    for _ in 0..count {
        if position >= bytes.len() || !is_hex_lower(bytes[position]) {
            return None;
        }
        position += 1;
    }
    Some(position)
}

fn is_js_whitespace_at(bytes: &[u8], position: usize) -> bool {
    if position >= bytes.len() {
        return false;
    }
    if bytes[position].is_ascii() {
        return bytes[position].is_ascii_whitespace();
    }
    std::str::from_utf8(&bytes[position..])
        .ok()
        .and_then(|text| text.chars().next())
        .is_some_and(|character| character.is_whitespace() || character == '\u{feff}')
}

fn is_js_whitespace_character(character: char) -> bool {
    character.is_whitespace() || character == '\u{feff}'
}

fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_whitespace_character)
}

fn js_trim_empty(value: &str) -> bool {
    js_trim(value).is_empty()
}

fn spill_capture_end(bytes: &[u8], start: usize) -> Option<usize> {
    fn allowed(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-')
    }
    fn valid_lookahead(bytes: &[u8], position: usize) -> bool {
        if position == bytes.len()
            || is_js_whitespace_at(bytes, position)
            || matches!(bytes[position], b')' | b'"')
            || bytes[position..].starts_with(b". Use read with offset/limit")
        {
            return true;
        }
        if bytes[position] == b'\\' {
            let mut cursor = position;
            while cursor < bytes.len() && bytes[cursor] == b'\\' {
                cursor += 1;
            }
            return cursor < bytes.len() && bytes[cursor] == b'"';
        }
        false
    }

    let mut end = start;
    while end < bytes.len() && allowed(bytes[end]) {
        end += 1;
    }
    if end == start {
        return None;
    }
    if end > start
        && bytes[end - 1] == b'.'
        && bytes[end..].starts_with(b" Use read with offset/limit")
        && valid_lookahead(bytes, end - 1)
    {
        return Some(end - 1);
    }
    if valid_lookahead(bytes, end) {
        return Some(end);
    }
    None
}

#[derive(Clone, Debug)]
struct SpillMatch {
    start: usize,
    end: usize,
    name: String,
}

fn session_spill_suffix(bytes: &[u8], mut position: usize) -> Option<(usize, String)> {
    if !bytes[position..].starts_with(b"session-") {
        return None;
    }
    position += b"session-".len();
    position = consume_exact_hex(bytes, position, 12)?;
    let separated = consume_separators(bytes, position);
    if separated == position {
        return None;
    }
    position = consume_exact_hex(bytes, separated, 12)?;
    if bytes.get(position) != Some(&b'-') {
        return None;
    }
    position += 1;
    let end = spill_capture_end(bytes, position)?;
    let name = std::str::from_utf8(&bytes[position..end]).ok()?.to_string();
    Some((end, name))
}

fn local_spill_match_at(bytes: &[u8], position: usize) -> Option<SpillMatch> {
    if !bytes[position..].starts_with(CWD.as_bytes()) {
        return None;
    }
    let mut cursor = position + CWD.len();
    let separated = consume_separators(bytes, cursor);
    if separated == cursor || !bytes[separated..].starts_with(b".spill") {
        return None;
    }
    cursor = separated + b".spill".len();
    let separated = consume_separators(bytes, cursor);
    if separated == cursor {
        return None;
    }
    let (end, name) = session_spill_suffix(bytes, separated)?;
    Some(SpillMatch {
        start: position,
        end,
        name,
    })
}

fn snapshot_spill_match_at(bytes: &[u8], position: usize) -> Option<SpillMatch> {
    let mut cursor = position;
    if cursor + 2 < bytes.len()
        && bytes[cursor].is_ascii_alphabetic()
        && bytes[cursor + 1] == b':'
        && is_separator(bytes[cursor + 2])
    {
        cursor += 3;
    } else if cursor < bytes.len() && is_separator(bytes[cursor]) {
        cursor += 1;
    } else {
        return None;
    }
    cursor = consume_separators(bytes, cursor);
    if bytes[cursor..].starts_with(b"tmp") {
        cursor += 3;
    } else if bytes.get(cursor) == Some(&b't') {
        cursor += 1;
    } else {
        return None;
    }
    let separated = consume_separators(bytes, cursor);
    if separated == cursor {
        return None;
    }
    cursor = separated;
    if bytes[cursor..].starts_with(b"dsh-acp-snapshot-spill") {
        cursor += b"dsh-acp-snapshot-spill".len();
    } else if bytes[cursor..].starts_with(b"dsh-acp-snap-") {
        cursor += b"dsh-acp-snap-".len();
        cursor = consume_exact_hex(bytes, cursor, 9)?;
    } else {
        return None;
    }
    let separated = consume_separators(bytes, cursor);
    if separated == cursor {
        return None;
    }
    let (end, name) = session_spill_suffix(bytes, separated)?;
    Some(SpillMatch {
        start: position,
        end,
        name,
    })
}

fn scan_spill_matches(
    content: &str,
    matcher: fn(&[u8], usize) -> Option<SpillMatch>,
) -> Vec<SpillMatch> {
    let bytes = content.as_bytes();
    let mut matches = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(found) = matcher(bytes, cursor) {
            cursor = found.end.max(cursor + 1);
            matches.push(found);
        } else {
            cursor += 1;
        }
    }
    matches
}

fn replace_spill_matches(content: &str, matches: &[SpillMatch]) -> String {
    if matches.is_empty() {
        return content.to_string();
    }
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    for found in matches {
        output.push_str(&content[cursor..found.start]);
        output.push_str("{{spillLocator:");
        output.push_str(&found.name);
        output.push_str("}}");
        cursor = found.end;
    }
    output.push_str(&content[cursor..]);
    output
}

/// Insertion-ordered snapshot spill path map.
///
/// Like a JavaScript `Map`, setting an existing filename replaces its path
/// without moving the filename's original iteration position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnapshotSpillPaths {
    entries: Vec<(String, String)>,
}

impl SnapshotSpillPaths {
    /// Look up one spill filename.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, path)| path.as_str())
    }

    /// Iterate in first-insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(name, path)| (name.as_str(), path.as_str()))
    }

    /// Number of distinct spill filenames.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no spill filenames were extracted.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn insert(&mut self, name: String, path: String) {
        if let Some((_, existing)) = self.entries.iter_mut().find(|(key, _)| *key == name) {
            *existing = path;
        } else {
            self.entries.push((name, path));
        }
    }
}

impl IntoIterator for SnapshotSpillPaths {
    type Item = (String, String);
    type IntoIter = std::vec::IntoIter<(String, String)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

/// Extract every snapshot-mode spill path from a session log, keyed by spill filename.
pub fn extract_snapshot_spill_paths(content: &str) -> SnapshotSpillPaths {
    let mut result = SnapshotSpillPaths::default();
    for found in scan_spill_matches(content, snapshot_spill_match_at) {
        result.insert(found.name, content[found.start..found.end].to_string());
    }
    result
}

fn canonicalize_embedded_paths(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while let Some(relative_open) = value[cursor..].find("<path>") {
        let open = cursor + relative_open;
        let inner_start = open + "<path>".len();
        let Some(relative_close) = value[inner_start..].find("</path>") else {
            break;
        };
        let inner_end = inner_start + relative_close;
        if value[inner_start..inner_end].contains('<') {
            output.push_str(&value[cursor..inner_start]);
            cursor = inner_start;
            continue;
        }
        output.push_str(&value[cursor..inner_start]);
        output.push_str(&value[inner_start..inner_end].replace('\\', "/"));
        cursor = inner_end;
    }
    output.push_str(&value[cursor..]);

    let mut final_output = String::with_capacity(output.len());
    let mut cursor = 0;
    const PREFIX: &str = "Additional instructions from: ";
    while let Some(relative) = output[cursor..].find(PREFIX) {
        let start = cursor + relative;
        let path_start = start + PREFIX.len();
        let path_end = output[path_start..]
            .find(['\r', '\n'])
            .map(|index| path_start + index)
            .unwrap_or(output.len());
        final_output.push_str(&output[cursor..path_start]);
        final_output.push_str(&output[path_start..path_end].replace('\\', "/"));
        cursor = path_end;
    }
    final_output.push_str(&output[cursor..]);
    final_output
}

fn cwd_spellings(ctx: &NormalizeContext) -> Vec<String> {
    let mut spellings = Vec::<String>::new();
    for spelling in std::iter::once(&ctx.cwd).chain(ctx.cwd_aliases.as_deref().unwrap_or(&[])) {
        if !spelling.is_empty() && !spellings.contains(spelling) {
            spellings.push(spelling.clone());
        }
    }
    let mac_aliases = spellings
        .iter()
        .filter(|spelling| spelling.starts_with('/') && !spelling.starts_with("/private/"))
        .map(|spelling| format!("/private{spelling}"))
        .collect::<Vec<_>>();
    for alias in mac_aliases {
        if !spellings.contains(&alias) {
            spellings.push(alias);
        }
    }
    spellings.sort_by_key(|spelling| std::cmp::Reverse(spelling.len()));
    spellings
}

fn path_text_boundary(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'<' | b'>'
                | b'\''
                | b'"'
                | b'`'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b','
                | b';'
                | b':'
                | b'!'
                | b'?'
                | b'='
        )
}

fn file_uri_path_prefix(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    for suffix in ["file:///", "file://"] {
        if lower.ends_with(suffix) {
            let start = lower.len() - suffix.len();
            return start == 0
                || !matches!(
                    lower.as_bytes()[start - 1],
                    b'a'..=b'z' | b'0'..=b'9' | b'+' | b'.' | b'-'
                );
        }
    }
    false
}

fn is_cwd_match(value: &str, start: usize, length: usize) -> bool {
    let bytes = value.as_bytes();
    let end = start + length;
    let starts_at_boundary = start == 0
        || path_text_boundary(bytes[start - 1])
        || value[..start]
            .chars()
            .next_back()
            .is_some_and(is_js_whitespace_character)
        || file_uri_path_prefix(&value[..start]);
    let after = bytes.get(end).copied();
    let ends_at_boundary = after.is_none()
        || matches!(after, Some(b'/' | b'\\'))
        || after.is_some_and(path_text_boundary)
        || is_js_whitespace_at(bytes, end)
        || after == Some(b'.') && {
            let punctuation_end = end + 1;
            punctuation_end == bytes.len()
                || path_text_boundary(bytes[punctuation_end])
                || is_js_whitespace_at(bytes, punctuation_end)
        };
    starts_at_boundary && ends_at_boundary
}

fn replace_cwd_spelling(value: &str, spelling: &str, replacement: &str) -> String {
    if spelling.is_empty() {
        return value.to_string();
    }
    let mut cursor = 0;
    let mut output = String::with_capacity(value.len());
    while cursor < value.len() {
        let Some(relative) = value[cursor..].find(spelling) else {
            output.push_str(&value[cursor..]);
            return output;
        };
        let start = cursor + relative;
        let end = start + spelling.len();
        output.push_str(&value[cursor..start]);
        if is_cwd_match(value, start, spelling.len()) {
            output.push_str(replacement);
        } else {
            output.push_str(&value[start..end]);
        }
        cursor = end;
    }
    output
}

fn replace_cwd(value: &str, ctx: &NormalizeContext, replacement: &str) -> String {
    let mut output = value.to_string();
    for spelling in cwd_spellings(ctx) {
        output = replace_cwd_spelling(&output, &spelling, replacement);
    }
    output
}

fn canonicalize_cwd_rooted_paths(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while cursor < value.len() {
        let Some(relative) = value[cursor..].find(CWD) else {
            output.push_str(&value[cursor..]);
            return output;
        };
        let start = cursor + relative;
        let token_end = start + CWD.len();
        output.push_str(&value[cursor..token_end]);
        if token_end < bytes.len()
            && is_separator(bytes[token_end])
            && token_end + 1 < bytes.len()
            && !matches!(
                bytes[token_end + 1],
                b'\r' | b'\n' | b'\t' | b' ' | b'<' | b'>' | b'"' | b'\'' | b'`'
            )
        {
            let mut end = token_end;
            while end < bytes.len()
                && !is_js_whitespace_at(bytes, end)
                && !matches!(bytes[end], b'<' | b'>' | b'"' | b'\'' | b'`')
            {
                end += 1;
            }
            output.push_str(&value[token_end..end].replace('\\', "/"));
            cursor = end;
        } else {
            cursor = token_end;
        }
    }
    output
}

fn uuid_at(bytes: &[u8], position: usize) -> bool {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let mut cursor = position;
    for (index, length) in GROUPS.iter().enumerate() {
        for _ in 0..*length {
            if cursor >= bytes.len() || !is_hex_any(bytes[cursor]) {
                return false;
            }
            cursor += 1;
        }
        if index + 1 != GROUPS.len() {
            if bytes.get(cursor) != Some(&b'-') {
                return false;
            }
            cursor += 1;
        }
    }
    true
}

fn replace_uuids(value: &str, replacement: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if uuid_at(bytes, cursor) {
            output.push_str(replacement);
            cursor += 36;
        } else {
            let character = value[cursor..].chars().next().unwrap();
            output.push(character);
            cursor += character.len_utf8();
        }
    }
    output
}

fn contains_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    (0..bytes.len()).any(|position| uuid_at(bytes, position))
}

fn ends_short_job_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 17
        && bytes[bytes.len() - 17] == b'-'
        && bytes[bytes.len() - 16..]
            .iter()
            .all(|byte| byte.is_ascii_hexdigit())
}

fn event_read_target_region(value: &str) -> Option<(usize, usize)> {
    if !value.starts_with("Session ") {
        return None;
    }
    let first_newline = value.find('\n')?;
    let first_line = &value[..first_newline];
    if !first_line.contains(" — ") {
        return None;
    }
    let mut cursor = first_newline + 1;
    if !value[cursor..].starts_with("Target event seq ") {
        return None;
    }
    cursor += "Target event seq ".len();
    let digits_start = cursor;
    while cursor < value.len() && value.as_bytes()[cursor].is_ascii_digit() {
        cursor += 1;
    }
    if cursor == digits_start || !value[cursor..].starts_with(":") {
        return None;
    }
    cursor += 1;
    if value[cursor..].starts_with("\r\n") {
        cursor += 2;
    } else if value[cursor..].starts_with('\n') {
        cursor += 1;
    } else {
        return None;
    }
    if !value[cursor..].starts_with("```json") {
        return None;
    }
    cursor += "```json".len();
    if value[cursor..].starts_with("\r\n") {
        cursor += 2;
    } else if value[cursor..].starts_with('\n') {
        cursor += 1;
    } else {
        return None;
    }
    if !value[cursor..].starts_with('{') {
        return None;
    }

    let mut end = None;
    for (index, _) in value[cursor..].match_indices("```") {
        let absolute = cursor + index;
        if absolute > cursor && value.as_bytes()[absolute - 1] == b'\n' {
            let terminator_len = if absolute > cursor + 1 && value.as_bytes()[absolute - 2] == b'\r'
            {
                2
            } else {
                1
            };
            end = Some(absolute - terminator_len);
            break;
        }
    }
    if end.is_none()
        && let Some(index) = value[cursor..].find("\n\n(Omitted ")
    {
        end = Some(cursor + index);
    }
    if end.is_none()
        && let Some(index) = value[cursor..].find("\r\n\r\n(Omitted ")
    {
        end = Some(cursor + index);
    }
    end.map(|end| (0, end))
}

fn scrub_embedded_event_times(region: &str) -> String {
    let bytes = region.as_bytes();
    let mut output = String::with_capacity(region.len());
    let mut cursor = 0;
    const MARKER: &str = "\n  \"time\": ";
    while let Some(relative) = region[cursor..].find(MARKER) {
        let start = cursor + relative;
        let digits_start = start + MARKER.len();
        let mut digits_end = digits_start;
        while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() {
            digits_end += 1;
        }
        let valid = digits_end > digits_start
            && bytes.get(digits_end) == Some(&b',')
            && (digits_end + 1 == bytes.len()
                || bytes.get(digits_end + 1) == Some(&b'\n')
                || (bytes.get(digits_end + 1) == Some(&b'\r')
                    && bytes.get(digits_end + 2) == Some(&b'\n')));
        output.push_str(&region[cursor..digits_start]);
        if valid {
            output.push_str(EVENT_TIME);
        } else {
            output.push_str(&region[digits_start..digits_end]);
        }
        cursor = digits_end;
    }
    output.push_str(&region[cursor..]);
    output
}

fn scrub_omitted_bytes(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    const MARKER: &str = "(Omitted ";
    const SUFFIX: &str = " bytes.";
    while let Some(relative) = value[cursor..].find(MARKER) {
        let start = cursor + relative;
        let digits_start = start + MARKER.len();
        let mut digits_end = digits_start;
        while digits_end < value.len() && value.as_bytes()[digits_end].is_ascii_digit() {
            digits_end += 1;
        }
        let valid = digits_end > digits_start
            && value[digits_end..].starts_with(SUFFIX)
            && start >= 2
            && value[..start].ends_with("\n\n")
            || digits_end > digits_start
                && value[digits_end..].starts_with(SUFFIX)
                && start >= 4
                && value[..start].ends_with("\r\n\r\n");
        output.push_str(&value[cursor..digits_start]);
        if valid {
            output.push_str(EVENT_OMITTED_BYTES);
        } else {
            output.push_str(&value[digits_start..digits_end]);
        }
        cursor = digits_end;
    }
    output.push_str(&value[cursor..]);
    output
}

fn scrub_string(
    value: &str,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    identity_mode: IdentityMode,
) -> String {
    let mut output = replace_cwd(value, ctx, CWD);
    output = output.replace(&format!("/private{CWD}"), CWD);
    if cwd_path_mode == CwdPathMode::Canonical {
        output = canonicalize_cwd_rooted_paths(&output);
        output = canonicalize_embedded_paths(&output);
    }
    output = replace_spill_matches(&output, &scan_spill_matches(&output, local_spill_match_at));
    output = replace_spill_matches(
        &output,
        &scan_spill_matches(&output, snapshot_spill_match_at),
    );
    if let Some((start, end)) = event_read_target_region(&output) {
        let region = scrub_embedded_event_times(&output[start..end]);
        output = format!("{region}{}", &output[end..]);
        output = scrub_omitted_bytes(&output);
    }
    if identity_mode == IdentityMode::Legacy {
        for id in &ctx.session_ids {
            output = output.replace(id, SESSION_ID);
        }
        output = replace_uuids(&output, SESSION_ID);
    }
    output
}

fn scrub_value(
    value: &mut Value,
    ctx: &NormalizeContext,
    cwd_path_mode: CwdPathMode,
    identity_mode: IdentityMode,
) {
    match value {
        Value::String(text) => {
            if identity_mode == IdentityMode::Legacy && text.is_empty() {
                return;
            }
            let scrubbed = scrub_string(text, ctx, cwd_path_mode, identity_mode);
            *text = scrubbed;
        }
        Value::Array(items) => {
            for item in items {
                scrub_value(item, ctx, cwd_path_mode, identity_mode);
            }
        }
        Value::Object(object) => {
            let usage_update = object.get("sessionUpdate").and_then(Value::as_str)
                == Some("usage_update")
                && object.get("used").and_then(Value::as_f64).is_some();
            for (key, item) in object.iter_mut() {
                if let Value::String(text) = item {
                    if identity_mode == IdentityMode::Legacy && key == "messageId" {
                        *text = MESSAGE_ID.to_string();
                        continue;
                    }
                    let scrubbed = scrub_string(text, ctx, cwd_path_mode, identity_mode);
                    *text = if cwd_path_mode == CwdPathMode::Canonical && key == "path" {
                        scrubbed.replace('\\', "/")
                    } else {
                        scrubbed
                    };
                } else {
                    scrub_value(item, ctx, cwd_path_mode, identity_mode);
                }
            }
            if usage_update {
                object.insert("used".to_string(), json!(USED_TOKENS));
            }
        }
        _ => {}
    }
}

fn absolute_cwd_match_at(bytes: &[u8], position: usize, basename: &str) -> Option<usize> {
    let basename = basename.as_bytes();
    let mut cursor = position;
    if cursor + 2 < bytes.len()
        && bytes[cursor].is_ascii_alphabetic()
        && bytes[cursor + 1] == b':'
        && is_separator(bytes[cursor + 2])
    {
        cursor += 3;
    } else if cursor < bytes.len() && is_separator(bytes[cursor]) {
        cursor += 1;
    } else {
        return None;
    }

    fn valid_end(bytes: &[u8], position: usize) -> bool {
        position == bytes.len()
            || is_separator(bytes[position])
            || is_js_whitespace_at(bytes, position)
            || matches!(
                bytes[position],
                b'<' | b'>'
                    | b'\''
                    | b'"'
                    | b'('
                    | b')'
                    | b'['
                    | b']'
                    | b'{'
                    | b'}'
                    | b','
                    | b';'
                    | b':'
                    | b'!'
                    | b'?'
                    | b'='
            )
    }

    loop {
        if bytes[cursor..].starts_with(basename) && valid_end(bytes, cursor + basename.len()) {
            return Some(cursor + basename.len());
        }
        let segment_start = cursor;
        while cursor < bytes.len()
            && !is_separator(bytes[cursor])
            && !is_js_whitespace_at(bytes, cursor)
            && !matches!(bytes[cursor], b'<' | b'>' | b'"')
        {
            cursor += 1;
        }
        if cursor == segment_start || cursor >= bytes.len() || !is_separator(bytes[cursor]) {
            return None;
        }
        cursor += 1;
    }
}

fn tokenize_fixture_string(value: &str, ctx: &NormalizeContext, basename: &str) -> String {
    let mut output = replace_cwd(value, ctx, CWD);
    if basename.is_empty() {
        return output;
    }
    let bytes = output.as_bytes();
    let mut replaced = String::with_capacity(output.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(end) = absolute_cwd_match_at(bytes, cursor, basename) {
            replaced.push_str(CWD);
            cursor = end;
        } else {
            let character = output[cursor..].chars().next().unwrap();
            replaced.push(character);
            cursor += character.len_utf8();
        }
    }
    output = replaced;
    output.replace(&format!("/private{CWD}"), CWD)
}

fn tokenize_fixture_value(value: &mut Value, ctx: &NormalizeContext, basename: &str) {
    match value {
        Value::String(text) => *text = tokenize_fixture_string(text, ctx, basename),
        Value::Array(items) => {
            for item in items {
                tokenize_fixture_value(item, ctx, basename);
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                tokenize_fixture_value(item, ctx, basename);
            }
        }
        _ => {}
    }
}

/// Store one generated workspace as `{{cwd}}` while retaining every other session value.
pub fn tokenize_session_fixture_cwd(
    raw_log: &str,
    workspace_cwd: Option<&str>,
) -> NormalizeResult<String> {
    let lines = raw_log.split('\n').collect::<Vec<_>>();
    let first_line = lines.iter().find(|line| !js_trim_empty(line));
    let header = match first_line {
        Some(line) => Some(parse_json_line(line)?),
        None => None,
    };
    let header_cwd = header
        .as_ref()
        .and_then(|header| header.get("cwd"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let cwd = workspace_cwd.unwrap_or(header_cwd);
    let basename = cwd.rsplit(['/', '\\']).next().unwrap_or("");
    if basename.is_empty() {
        return Err("acp-snapshot: cannot tokenize a cwd without a basename".to_string());
    }
    let ctx = NormalizeContext::new(Vec::new(), cwd);
    let mut output = Vec::with_capacity(lines.len());
    for line in lines {
        if js_trim_empty(line) {
            output.push(line.to_string());
            continue;
        }
        let mut parsed = parse_json_line(line)?;
        tokenize_fixture_value(&mut parsed, &ctx, basename);
        output.push(compact_ordered(&parsed, line));
    }
    Ok(output.join("\n"))
}

/// Normalize a raw stdout NDJSON transcript into a stable expected output.
pub fn normalize_stdout(
    raw_stdout: &str,
    ctx: &NormalizeContext,
    options: NormalizeOptions,
) -> NormalizeResult<String> {
    let cwd_path_mode = options.cwd_path_mode();
    let identity_mode = options.identity_mode();
    let mut id_seq = HashMap::<String, u64>::new();
    let mut frames = Vec::new();
    for line in raw_stdout.split('\n').filter(|line| !js_trim_empty(line)) {
        let mut frame = parse_json_line(line)?;
        if let Some(object) = frame.as_object_mut()
            && object.contains_key("id")
            && !object.get("id").is_none_or(Value::is_null)
        {
            let key_order = key_order_for_line(line);
            let key = compact_with_order(&object["id"], key_order.object_children.get("id"));
            let next = id_seq.len() as u64 + 1;
            let stable = *id_seq.entry(key).or_insert(next);
            object.insert("id".to_string(), json!(stable));
        }
        scrub_value(&mut frame, ctx, cwd_path_mode, identity_mode);
        frames.push((frame, line.to_string()));
    }
    Ok(format!(
        "{}\n",
        frames
            .iter()
            .map(|(frame, line)| compact_ordered(frame, line))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

fn json_safe_u64(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return (integer <= MAX_SAFE_INTEGER).then_some(integer);
    }
    if let Some(integer) = value.as_i64() {
        return u64::try_from(integer)
            .ok()
            .filter(|integer| *integer <= MAX_SAFE_INTEGER);
    }
    let float = value.as_f64()?;
    if float.is_finite() && float.fract() == 0.0 && float >= 0.0 && float <= MAX_SAFE_INTEGER as f64
    {
        Some(float as u64)
    } else {
        None
    }
}

fn decode_seq_ranges(value: &Value) -> NormalizeResult<Vec<Value>> {
    let Some(entries) = value.as_array() else {
        return Err("sourceEventSeqs must be an array".to_string());
    };
    let mut decoded = Vec::<u64>::new();
    let mut has_range = false;
    for entry in entries {
        if entry.is_number() {
            let Some(number) = json_safe_u64(entry) else {
                return Err("sourceEventSeqs must contain non-negative safe integers".to_string());
            };
            decoded.push(number);
            continue;
        }
        let Some(pair) = entry.as_array() else {
            return Err("sourceEventSeqs range entries must be [start, end] pairs".to_string());
        };
        if pair.len() != 2 {
            return Err("sourceEventSeqs range entries must be [start, end] pairs".to_string());
        }
        let start = json_safe_u64(&pair[0]);
        let end = json_safe_u64(&pair[1]);
        let (Some(start), Some(end)) = (start, end) else {
            return Err("sourceEventSeqs must contain non-negative safe integers".to_string());
        };
        if end < start {
            return Err("sourceEventSeqs ranges require start <= end".to_string());
        }
        for sequence in start..=end {
            decoded.push(sequence);
        }
        has_range = true;
    }
    if has_range && decoded.windows(2).any(|pair| pair[1] <= pair[0]) {
        return Err("sourceEventSeqs ranges must be strictly increasing".to_string());
    }
    Ok(decoded
        .into_iter()
        .map(|sequence| json!(sequence))
        .collect())
}

fn normalize_feedback_clocks(record: &mut Value) {
    if record_type(record) != Some("feedback/message-put") {
        return;
    }
    let Some(item) = record
        .get_mut("data")
        .and_then(Value::as_object_mut)
        .and_then(|data| data.get_mut("item"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if item.contains_key("createdAt") {
        item.insert("createdAt".to_string(), json!(0));
    }
    if item.contains_key("updatedAt") {
        item.insert("updatedAt".to_string(), json!(0));
    }
}

fn zero_number_fields(value: Option<&mut Value>, keys: &[&str]) {
    let Some(object) = value.and_then(Value::as_object_mut) else {
        return;
    };
    for key in keys {
        if object.get(*key).and_then(Value::as_f64).is_some() {
            object.insert((*key).to_string(), json!(0));
        }
    }
}

fn normalize_timeline_clocks(record: &mut Value) {
    let kind = record_type(record).map(str::to_string);
    let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) else {
        return;
    };
    if kind.as_deref() == Some("plugin:timeline/tree") {
        if let Some(tree) = data.get_mut("tree").and_then(Value::as_object_mut) {
            zero_number_fields_option_tree(tree);
            if let Some(tasks) = tree.get_mut("tasks").and_then(Value::as_array_mut) {
                for task in tasks {
                    zero_number_fields(Some(task), &["createdAt", "updatedAt"]);
                }
            }
        }
        zero_number_fields(data.get_mut("receipt"), &["at", "previousAt"]);
    } else if kind.as_deref() == Some("tool/result") {
        let timeline = data
            .get_mut("meta")
            .and_then(Value::as_object_mut)
            .and_then(|meta| meta.get_mut("timeline"));
        zero_number_fields(timeline, &["at", "previousAt"]);
    }
}

fn zero_number_fields_option_tree(tree: &mut Map<String, Value>) {
    for key in ["createdAt", "lastTaskUpdate"] {
        if tree.get(key).and_then(Value::as_f64).is_some() {
            tree.insert(key.to_string(), json!(0));
        }
    }
}

fn scan_reserved_id_tokens(raw_log: &str) -> HashSet<String> {
    let bytes = raw_log.as_bytes();
    let mut tokens = HashSet::new();
    let mut cursor = 0;
    while cursor + 5 < bytes.len() {
        if bytes[cursor..].starts_with(b"{{id:") {
            let mut end = cursor + 5;
            let digits_start = end;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > digits_start && bytes[digits_start] != b'0' && bytes[end..].starts_with(b"}}")
            {
                tokens.insert(raw_log[cursor..end + 2].to_string());
                cursor = end + 2;
                continue;
            }
        }
        cursor += 1;
    }
    tokens
}

fn replace_jobs(value: &mut Value, job_tokens: &[(String, String)]) {
    match value {
        Value::String(text) => {
            for (id, token) in job_tokens {
                *text = text.replace(id, token);
            }
        }
        Value::Array(items) => {
            for item in items {
                replace_jobs(item, job_tokens);
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                replace_jobs(item, job_tokens);
            }
        }
        _ => {}
    }
}

/// Normalize a session JSONL log into a stable expected output.
pub fn normalize_session_log(
    raw_log: &str,
    ctx: &NormalizeContext,
    options: NormalizeOptions,
) -> NormalizeResult<String> {
    let cwd_path_mode = options.cwd_path_mode();
    let identity_mode = options.identity_mode();
    let mut parsed = Vec::new();
    for line in raw_log.split('\n').filter(|line| !js_trim_empty(line)) {
        parsed.push((parse_json_line(line)?, line.to_string()));
    }

    let mut job_tokens = Vec::<(String, String)>::new();
    let reserved_tokens = scan_reserved_id_tokens(raw_log);
    let mut next_job_token = 1_u64;
    if identity_mode == IdentityMode::Legacy {
        for (record, _) in &parsed {
            if !matches!(record_type(record), Some("job/registered" | "job/settled")) {
                continue;
            }
            let Some(id) = record
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("jobId"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if (!contains_uuid(id) && !ends_short_job_id(id))
                || job_tokens.iter().any(|(existing, _)| existing == id)
            {
                continue;
            }
            let mut token;
            loop {
                token = format!("{{{{id:{next_job_token}}}}}");
                next_job_token += 1;
                if !reserved_tokens.contains(&token) {
                    break;
                }
            }
            job_tokens.push((id.to_string(), token));
        }
    }

    let mut records = Vec::with_capacity(parsed.len());
    for (mut record, source_line) in parsed {
        if !job_tokens.is_empty() {
            replace_jobs(&mut record, &job_tokens);
        }
        if record_type(&record) == Some("session") {
            if let Some(object) = object_mut(&mut record)
                && object.contains_key("createdAt")
            {
                object.insert("createdAt".to_string(), json!(0));
            }
        } else if is_packed_fixture_row(&record) {
            if let Some(object) = object_mut(&mut record)
                && object.contains_key("time0")
            {
                object.insert("time0".to_string(), json!(0));
            }
            if let Some(data) = record.get_mut("data").and_then(Value::as_object_mut)
                && let Some(dt) = data.get_mut("dt").and_then(Value::as_array_mut)
            {
                for item in dt {
                    *item = json!(0);
                }
            }
        } else if let Some(object) = object_mut(&mut record)
            && object.contains_key("time")
        {
            object.insert("time".to_string(), json!(0));
        }

        if matches!(
            record_type(&record),
            Some("assistant/message" | "assistant/attempt")
        ) && let Some(stream) = record
            .get_mut("data")
            .and_then(Value::as_object_mut)
            .and_then(|data| data.get_mut("stream"))
            .and_then(Value::as_array_mut)
        {
            for member in stream {
                let Some(timed) = member.as_object_mut() else {
                    continue;
                };
                if timed.get("time").and_then(Value::as_f64).is_some() {
                    timed.insert("time".to_string(), json!(0));
                }
                if timed.get("time0").and_then(Value::as_f64).is_some() {
                    timed.insert("time0".to_string(), json!(0));
                }
                if let Some(dt) = timed.get_mut("dt").and_then(Value::as_array_mut) {
                    for item in dt {
                        *item = json!(0);
                    }
                }
            }
        }

        if record_type(&record) == Some("hook/result")
            && let Some(data) = record.get_mut("data").and_then(Value::as_object_mut)
            && data.contains_key("durationMs")
        {
            data.insert("durationMs".to_string(), json!(0));
        }
        normalize_feedback_clocks(&mut record);
        normalize_timeline_clocks(&mut record);
        if matches!(record_type(&record), Some("job/registered" | "job/settled"))
            && let Some(data) = record.get_mut("data").and_then(Value::as_object_mut)
        {
            if data.contains_key("startedAt") {
                data.insert("startedAt".to_string(), json!(0));
            }
            if data.contains_key("finishedAt") {
                data.insert("finishedAt".to_string(), json!(0));
            }
        }
        if record_type(&record) == Some("goal/change")
            && let Some(data) = record.get_mut("data").and_then(Value::as_object_mut)
        {
            if data.contains_key("createdAt") {
                data.insert("createdAt".to_string(), json!(0));
            }
            if data.contains_key("updatedAt") {
                data.insert("updatedAt".to_string(), json!(0));
            }
        }
        if record_type(&record) == Some("subagent/catalog")
            && let Some(data) = record.get_mut("data").and_then(Value::as_object_mut)
            && data.contains_key("childCreatedAt")
        {
            data.insert("childCreatedAt".to_string(), json!(0));
        }
        if let Some(object) = record.as_object_mut()
            && object.contains_key("sourceEventSeqs")
        {
            let decoded = decode_seq_ranges(&object["sourceEventSeqs"])?;
            object.insert("sourceEventSeqs".to_string(), Value::Array(decoded));
        }
        scrub_value(&mut record, ctx, cwd_path_mode, identity_mode);
        records.push((record, source_line));
    }
    Ok(format!(
        "{}\n",
        records
            .iter()
            .map(|(record, line)| compact_ordered(record, line))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

fn project_session_snapshot(raw_log: &str) -> NormalizeResult<String> {
    let mut lines = raw_log
        .split('\n')
        .filter(|line| !js_trim_empty(line))
        .collect::<Vec<_>>();
    let Some(header) = (!lines.is_empty()).then(|| lines.remove(0)) else {
        return Err("session snapshot must start with a session header".to_string());
    };
    let mut output = vec![header.to_string()];
    for line in lines {
        let mut record = parse_json_line(line)?;
        if let Some(object) = record.as_object_mut() {
            omit_fixture_envelope(object);
        }
        output.push(compact_ordered(&record, line));
    }
    output.push(String::new());
    Ok(output.join("\n"))
}

/// Normalize and project persisted session JSONL for a committed fixture.
pub fn normalize_session_snapshot(
    raw_log: &str,
    ctx: &NormalizeContext,
    options: NormalizeOptions,
) -> NormalizeResult<String> {
    project_session_snapshot(&scrub_session_snapshot(&normalize_session_log(
        raw_log, ctx, options,
    )?)?)
}

fn normalize_session_format_metadata_value(
    record: &mut Value,
    source_version: Option<u64>,
) -> bool {
    if record_type(record) == Some("session") && record.get("version").is_some() {
        if let Some(object) = record.as_object_mut() {
            object.remove("version");
        }
        return true;
    }
    if source_version.is_some()
        && record_type(record) == Some("session-log-deepseek/delivery-accepted")
    {
        let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) else {
            return false;
        };
        if data.get("sessionFormatVersion").and_then(json_safe_u64) != source_version {
            return false;
        }
        data.insert(
            "sessionFormatVersion".to_string(),
            json!(SOURCE_SESSION_FORMAT),
        );
        return true;
    }
    false
}

/// Omit the artifact header generation after official migration for comparison.
pub fn normalize_session_format_metadata(
    raw_log: &str,
    source_version: Option<u64>,
) -> NormalizeResult<String> {
    let mut output = Vec::new();
    for line in raw_log.split('\n') {
        if js_trim_empty(line) {
            output.push(line.to_string());
            continue;
        }
        let mut record = parse_json_line(line)?;
        if normalize_session_format_metadata_value(&mut record, source_version) {
            output.push(compact_ordered(&record, line));
        } else {
            output.push(line.to_string());
        }
    }
    Ok(output.join("\n"))
}

fn has_session_format_version(raw_log: &str) -> NormalizeResult<bool> {
    let first_line = split_crlf_lines(raw_log)
        .into_iter()
        .find(|line| !js_trim_empty(line))
        .ok_or_else(|| "session snapshot must start with a session header".to_string())?;
    let header = parse_json_line(first_line)?;
    if header
        .as_object()
        .is_none_or(|record| record.get("type").and_then(Value::as_str) != Some("session"))
    {
        return Err("session snapshot must start with a session header".to_string());
    }
    Ok(header.get("version").is_some())
}

/// A migration hook for released-format fixture restoration.
///
/// The catalog implementation is owned by the Session format crates. This trait lets the
/// integration layer supply that exact hook without making this pure normalizer depend on
/// migration implementation details.
pub trait SessionFixtureMigrationHook {
    /// Convert one persisted or projected fixture to the current physical format in memory.
    fn prepare_for_comparison(&self, text: &str) -> NormalizeResult<String>;
}

struct MissingMigrationHook;

impl SessionFixtureMigrationHook for MissingMigrationHook {
    fn prepare_for_comparison(&self, text: &str) -> NormalizeResult<String> {
        let version = split_crlf_lines(text)
            .into_iter()
            .find(|line| !js_trim_empty(line))
            .and_then(|line| parse_json_line(line).ok())
            .and_then(|header| {
                header.get("version").and_then(|version| {
                    version.as_u64().or_else(|| {
                        let float = version.as_f64()?;
                        (float.is_finite() && float.fract() == 0.0 && float >= 0.0)
                            .then_some(float as u64)
                    })
                })
            });
        if version == Some(CURRENT_SESSION_FORMAT_VERSION) {
            Ok(text.to_string())
        } else {
            Err(
                "session fixture migration hook is unavailable: owned by Session format migration crates"
                    .to_string(),
            )
        }
    }
}

/// Normalize one scenario's primary and child logs with shared typed identity redaction.
pub fn normalize_session_snapshots(
    raw_logs: &[impl AsRef<str>],
    ctx: &NormalizeContext,
    options: SessionSnapshotComparisonOptions,
) -> NormalizeResult<Vec<String>> {
    normalize_session_snapshots_with_hook(raw_logs, ctx, options, &MissingMigrationHook)
}

/// Normalize comparison logs with the Session format catalog restoration hook supplied by integration.
pub fn normalize_session_snapshots_with_hook(
    raw_logs: &[impl AsRef<str>],
    ctx: &NormalizeContext,
    options: SessionSnapshotComparisonOptions,
    migration_hook: &impl SessionFixtureMigrationHook,
) -> NormalizeResult<Vec<String>> {
    let normalize_options = NormalizeOptions {
        cwd_path_mode: options.cwd_path_mode,
        identity_mode: Some(IdentityMode::Preserve),
    };
    let mut comparable_logs = Vec::with_capacity(raw_logs.len());
    for log in raw_logs {
        let log = log.as_ref();
        if !has_session_format_version(log)? {
            comparable_logs.push(normalize_session_format_metadata(log, None)?);
            continue;
        }
        let current_log = migration_hook.prepare_for_comparison(log)?;
        let source_version = options
            .native_writer_output
            .then(|| session_header_version(log, "source Session snapshot"))
            .transpose()?;
        comparable_logs.push(normalize_session_format_metadata(
            &current_log,
            source_version,
        )?);
    }
    let redacted = redact_session_snapshot_ids(&comparable_logs)?;
    let mut output = Vec::with_capacity(redacted.len());
    let mut comparison_ctx = ctx.clone();
    comparison_ctx.session_ids.clear();
    for log in redacted {
        output.push(project_session_snapshot(&scrub_session_snapshot(
            &normalize_session_log(&log, &comparison_ctx, normalize_options)?,
        )?)?);
    }
    Ok(output)
}

/// Replace system text with `{{system}}`, preserving surrounding whitespace and separators.
pub fn scrub_system_prompts(raw_log: &str) -> NormalizeResult<String> {
    scrub_model_request_content(
        raw_log,
        ModelRequestScrubOptions {
            system: true,
            tools: false,
        },
    )
}

/// Replace tool schemas in full request-header snapshots with `{{tools}}` tokens.
pub fn scrub_tool_schemas(raw_log: &str) -> NormalizeResult<String> {
    scrub_model_request_content(
        raw_log,
        ModelRequestScrubOptions {
            system: false,
            tools: true,
        },
    )
}

/// Replace all bulky model-request content in a session JSONL with stable tokens.
pub fn scrub_model_request_bulk(raw_log: &str) -> NormalizeResult<String> {
    scrub_model_request_content(
        raw_log,
        ModelRequestScrubOptions {
            system: true,
            tools: true,
        },
    )
}

/// Project a persisted session log while tokenizing prompt text and schema bulk.
pub fn scrub_session_snapshot(raw_log: &str) -> NormalizeResult<String> {
    let scrubbed = scrub_model_request_bulk(raw_log)?;
    let mut record_index = 0_usize;
    let mut output = Vec::new();
    for line in scrubbed.split('\n') {
        if js_trim_empty(line) {
            output.push(line.to_string());
            continue;
        }
        let mut record = parse_json_line(line)?;
        if record_index == 0 {
            record_index += 1;
            if record_type(&record) != Some("session") {
                return Err("session snapshot must start with a session header".to_string());
            }
            output.push(line.to_string());
            continue;
        }
        record_index += 1;
        if let Some(object) = record.as_object_mut() {
            omit_fixture_envelope(object);
            if object.contains_key("sourceEventSeqs") {
                let decoded = decode_seq_ranges(&object["sourceEventSeqs"])?;
                object.insert("sourceEventSeqs".to_string(), Value::Array(decoded));
            }
        }
        normalize_feedback_clocks(&mut record);
        normalize_timeline_clocks(&mut record);
        output.push(compact_ordered(&record, line));
    }
    Ok(output.join("\n"))
}

fn scrub_system_prompt(data: &mut Map<String, Value>) -> bool {
    let Some(content) = data
        .get_mut("message")
        .and_then(Value::as_object_mut)
        .and_then(|message| message.get_mut("content"))
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    let mut changed = false;
    for block in content {
        let Some(object) = block.as_object_mut() else {
            continue;
        };
        let Some(Value::String(text)) = object.get_mut("text") else {
            continue;
        };
        let trimmed = js_trim(text);
        if trimmed.is_empty() {
            continue;
        }
        let Some(start) = text.find(trimmed) else {
            continue;
        };
        let end = start + trimmed.len();
        *text = format!("{}{SYSTEM}{}", &text[..start], &text[end..]);
        changed = true;
    }
    changed
}

fn scrub_model_request_content(
    raw_log: &str,
    options: ModelRequestScrubOptions,
) -> NormalizeResult<String> {
    let lines = raw_log.split('\n').collect::<Vec<_>>();
    let mut records = Vec::with_capacity(lines.len());
    for line in &lines {
        records.push(if js_trim_empty(line) {
            None
        } else {
            Some(parse_json_line(line)?)
        });
    }
    let retain_tool_names = records
        .iter()
        .flatten()
        .any(|record| record.get("type").and_then(Value::as_str) == Some("developer/message"));
    let mut output = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let Some(mut record) = records[index].clone() else {
            output.push((*line).to_string());
            continue;
        };
        let kind = record_type(&record).map(str::to_string);
        let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) else {
            output.push((*line).to_string());
            continue;
        };
        if options.system && kind.as_deref() == Some("system/message") {
            if scrub_system_prompt(data) {
                output.push(compact_ordered(&record, line));
            } else {
                output.push((*line).to_string());
            }
            continue;
        }
        if options.tools && kind.as_deref() == Some("request/header") {
            let Some(header) = data.get_mut("header").and_then(Value::as_object_mut) else {
                output.push((*line).to_string());
                continue;
            };
            if !header.contains_key("tools") {
                output.push((*line).to_string());
                continue;
            }
            let replacement =
                if retain_tool_names && header.get("tools").and_then(Value::as_array).is_some() {
                    let tools = header["tools"].as_array().cloned().unwrap_or_default();
                    Value::Array(
                        tools
                            .iter()
                            .map(|tool| {
                                if tool.is_string() {
                                    tool.clone()
                                } else {
                                    tool.get("name").cloned().unwrap_or(Value::Null)
                                }
                            })
                            .collect(),
                    )
                } else {
                    json!(TOOLS)
                };
            header.insert("tools".to_string(), replacement);
            output.push(compact_ordered(&record, line));
            continue;
        }
        output.push((*line).to_string());
    }
    Ok(output.join("\n"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum IdentityKind {
    Session,
    Message,
    Approval,
    Workflow,
    Command,
    Rpc,
    Retry,
    Id,
}

impl IdentityKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Message => "message",
            Self::Approval => "approval",
            Self::Workflow => "workflow",
            Self::Command => "command",
            Self::Rpc => "rpc",
            Self::Retry => "retry",
            Self::Id => "id",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "session" => Some(Self::Session),
            "message" => Some(Self::Message),
            "approval" => Some(Self::Approval),
            "workflow" => Some(Self::Workflow),
            "command" => Some(Self::Command),
            "rpc" => Some(Self::Rpc),
            "retry" => Some(Self::Retry),
            "id" => Some(Self::Id),
            _ => None,
        }
    }
}

fn parse_canonical_identity_token(value: &str) -> Option<(IdentityKind, u64)> {
    let inner = value.strip_prefix("{{")?.strip_suffix("}}")?;
    let (kind, ordinal) = inner.split_once(':')?;
    let kind = IdentityKind::parse(kind)?;
    if ordinal.is_empty()
        || ordinal.starts_with('0')
        || !ordinal.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let ordinal = ordinal.bytes().fold(0_u64, |value, digit| {
        value
            .saturating_mul(10)
            .saturating_add(u64::from(digit - b'0'))
    });
    Some((kind, ordinal))
}

fn legacy_identity_token(value: &str) -> bool {
    value == "{{sessionId}}" || value == "{{messageId}}"
}

fn redacted_identity_candidate(value: &str) -> bool {
    contains_uuid(value)
        || ends_short_job_id(value)
        || legacy_identity_token(value)
        || parse_canonical_identity_token(value).is_some()
}

struct IdentityRedactor {
    token_by_value: BTreeMap<String, String>,
    token_sequence: Vec<(String, String)>,
    next_by_kind: BTreeMap<IdentityKind, u64>,
}

impl IdentityRedactor {
    fn new() -> Self {
        Self {
            token_by_value: BTreeMap::new(),
            token_sequence: Vec::new(),
            next_by_kind: BTreeMap::new(),
        }
    }

    fn claim(&mut self, value: &Value, kind: IdentityKind, always: bool) {
        let Some(text) = value.as_str() else {
            return;
        };
        if text.is_empty() || self.token_by_value.contains_key(text) {
            return;
        }
        if !always && !redacted_identity_candidate(text) {
            return;
        }
        if let Some((canonical_kind, ordinal)) = parse_canonical_identity_token(text) {
            let next = self.next_by_kind.get(&canonical_kind).copied().unwrap_or(0);
            self.next_by_kind.insert(canonical_kind, next.max(ordinal));
            self.token_by_value
                .insert(text.to_string(), text.to_string());
            self.token_sequence
                .push((text.to_string(), text.to_string()));
            return;
        }
        let next = self.next_by_kind.get(&kind).copied().unwrap_or(0) + 1;
        self.next_by_kind.insert(kind, next);
        let token = format!("{{{{{}:{next}}}}}", kind.as_str());
        self.token_by_value.insert(text.to_string(), token.clone());
        self.token_sequence.push((text.to_string(), token));
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn collect_prefixed_uuid_claims(
    text: &str,
    phrase: &str,
    kind: IdentityKind,
    redactor: &mut IdentityRedactor,
) {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find(phrase) {
        let start = cursor + relative;
        if start > 0 && is_word_byte(bytes[start - 1]) {
            cursor = start + phrase.len();
            continue;
        }
        let uuid_start = start + phrase.len();
        if uuid_at(text.as_bytes(), uuid_start) {
            let end = uuid_start + 36;
            if end == text.len() || !is_word_byte(text.as_bytes()[end]) {
                redactor.claim(&json!(&text[uuid_start..end]), kind, false);
            }
        }
        cursor = uuid_start.max(start + 1);
    }
}

fn identified_message_id(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    if object.get("id").and_then(Value::as_str).is_some()
        && object.get("role").and_then(Value::as_str).is_some()
        && object.get("content").and_then(Value::as_array).is_some()
        && object.get("source").and_then(Value::as_object).is_some()
    {
        object.get("id").and_then(Value::as_str)
    } else {
        None
    }
}

fn ordered_object_entries<'a>(
    object: &'a Map<String, Value>,
    order: Option<&'a KeyOrderNode>,
) -> Vec<(&'a String, &'a Value, Option<&'a KeyOrderNode>)> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    if let Some(node) = order {
        for key in js_object_key_order(node.object_keys.iter()) {
            if !seen.insert(key.as_str()) {
                continue;
            }
            if let Some(item) = object.get(key) {
                entries.push((key, item, node.object_children.get(key)));
            }
        }
    }
    let mut fallback = object
        .iter()
        .filter(|(key, _)| !seen.contains(key.as_str()))
        .map(|(key, item)| (key, item, None))
        .collect::<Vec<_>>();
    fallback.sort_by_key(|(key, _, _)| {
        if key
            .parse::<u32>()
            .ok()
            .is_some_and(|index| index.to_string() == key.as_str() && index != u32::MAX)
        {
            (0, key.parse::<u64>().unwrap_or(0), (*key).clone())
        } else {
            (1, 0, (*key).clone())
        }
    });
    entries.extend(fallback);
    entries
}

fn collect_identity_values(
    value: &Value,
    record_type: Option<&str>,
    redactor: &mut IdentityRedactor,
    order: Option<&KeyOrderNode>,
) {
    match value {
        Value::String(text) => {
            collect_prefixed_uuid_claims(text, "as message ", IdentityKind::Message, redactor);
            collect_prefixed_uuid_claims(text, "anonymous user: ", IdentityKind::Id, redactor);
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_identity_values(
                    item,
                    record_type,
                    redactor,
                    order.and_then(|node| node.array_children.get(index)),
                );
            }
        }
        Value::Object(object) => {
            if let Some(message_id) = identified_message_id(value) {
                redactor.claim(&json!(message_id), IdentityKind::Message, false);
            }
            for (key, item, child_order) in ordered_object_entries(object, order) {
                if matches!(record_type, Some("approval/asked" | "approval/decided")) && key == "id"
                {
                    redactor.claim(item, IdentityKind::Approval, false);
                } else if key == "commandId" {
                    redactor.claim(item, IdentityKind::Command, true);
                } else if key == "rpcId" {
                    redactor.claim(item, IdentityKind::Rpc, true);
                } else if key == "retryId" {
                    redactor.claim(item, IdentityKind::Retry, false);
                } else if key == "runId" {
                    redactor.claim(item, IdentityKind::Workflow, false);
                } else if key == "id" || key.ends_with("Id") || key.ends_with("Ids") {
                    redactor.claim(item, IdentityKind::Id, false);
                }
                collect_identity_values(item, record_type, redactor, child_order);
            }
        }
        _ => {}
    }
}

fn replace_identity_value(
    value: &Value,
    redactor: &IdentityRedactor,
    replacements: &[(String, String)],
) -> Value {
    match value {
        Value::String(text) => {
            if let Some(exact) = redactor.token_by_value.get(text) {
                return json!(exact);
            }
            let mut output = text.clone();
            for (source, token) in replacements {
                output = output.replace(source, token);
            }
            json!(output)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| replace_identity_value(item, redactor, replacements))
                .collect(),
        ),
        Value::Object(object) => {
            let mut output = Map::new();
            for (key, item) in object {
                output.insert(
                    key.clone(),
                    replace_identity_value(item, redactor, replacements),
                );
            }
            Value::Object(output)
        }
        _ => value.clone(),
    }
}

fn parse_identity_log(log: &str) -> NormalizeResult<(Vec<(Value, String)>, bool)> {
    let mut records = Vec::new();
    for line in split_crlf_lines(log) {
        if !js_trim_empty(line) {
            records.push((parse_json_line(line)?, line.to_string()));
        }
    }
    Ok((records, log.ends_with('\n')))
}

/// Replace volatile opaque ids while preserving equality relationships across logs.
///
/// This helper is private because `identity.ts` belongs to a neighboring migration unit;
/// it exists here to make the comparison pipeline behavior self-contained.
fn redact_session_snapshot_ids(logs: &[String]) -> NormalizeResult<Vec<String>> {
    let mut parsed = Vec::with_capacity(logs.len());
    for log in logs {
        parsed.push(parse_identity_log(log)?);
    }
    let mut redactor = IdentityRedactor::new();
    for (records, _) in &parsed {
        if let Some((header, _)) = records.first()
            && record_type(header) == Some("session")
            && let Some(id) = header.get("id")
        {
            redactor.claim(id, IdentityKind::Session, true);
        }
    }
    for (records, _) in &parsed {
        for (record, line) in records {
            if record_type(record) == Some("feedback/message-put")
                && let Some(version) = record
                    .get("data")
                    .and_then(Value::as_object)
                    .and_then(|data| data.get("item"))
                    .and_then(Value::as_object)
                    .and_then(|item| item.get("version"))
            {
                redactor.claim(version, IdentityKind::Id, false);
            }
            let order = key_order_for_line(line);
            collect_identity_values(record, record_type(record), &mut redactor, Some(&order));
        }
    }
    let mut replacements = redactor.token_sequence.clone();
    replacements.sort_by_key(|(source, _)| std::cmp::Reverse(source.len()));

    let mut output = Vec::with_capacity(parsed.len());
    for (records, trailing_newline) in parsed {
        let content = records
            .iter()
            .map(|(record, line)| {
                compact_ordered(
                    &replace_identity_value(record, &redactor, &replacements),
                    line,
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        output.push(if trailing_newline {
            format!("{content}\n")
        } else {
            content
        });
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> NormalizeContext {
        NormalizeContext::new(
            vec!["11111111-2222-3333-4444-555555555555".to_string()],
            "/tmp/acp-snap-cwd-abc123",
        )
    }

    #[test]
    fn normalizes_stdout_ids_paths_and_usage() {
        let raw = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"initialize\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":42,\"result\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"session/new\"}\n"
        );
        let output = normalize_stdout(raw, &ctx(), NormalizeOptions::default()).unwrap();
        assert!(output.contains("\"id\":1"));
        assert!(output.contains("\"id\":2"));
        assert!(!output.contains("42"));
    }

    #[test]
    fn scrubs_cwd_boundaries_and_uuid_strings() {
        let raw = json!({
            "uri": format!("file://{}/proof.txt", ctx().cwd),
            "punctuated": format!("{}.,", ctx().cwd),
            "dottedSegment": format!("{}.backup", ctx().cwd),
            "stray": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        })
        .to_string();
        let output = normalize_stdout(&raw, &ctx(), NormalizeOptions::default()).unwrap();
        assert!(output.contains("file://{{cwd}}/proof.txt"));
        assert!(output.contains("{{cwd}}.,"));
        assert!(output.contains(".backup"));
        assert!(output.contains("{{sessionId}}"));
    }

    #[test]
    fn scrubs_system_and_tool_bulk() {
        let input = concat!(
            "{\"type\":\"session\",\"id\":\"s\"}\n",
            "{\"type\":\"system/message\",\"data\":{\"message\":{\"content\":[{\"type\":\"text\",\"text\":\" secret\\n\\n\"}]}}}\n",
            "{\"type\":\"request/header\",\"data\":{\"header\":{\"tools\":[{\"name\":\"read\",\"description\":\"schema\"}]}}}\n"
        );
        let output = scrub_model_request_bulk(input).unwrap();
        assert!(output.contains("\"text\":\" {{system}}\\n\\n\""));
        assert!(output.contains("\"tools\":\"{{tools}}\""));
        assert!(!output.contains("schema"));
    }

    #[test]
    fn expands_source_event_ranges() {
        let input = concat!(
            "{\"type\":\"session\",\"id\":\"s\"}\n",
            "{\"type\":\"assistant/message\",\"sourceEventSeqs\":[[1,3],5],\"data\":{}}\n"
        );
        let output = scrub_session_snapshot(input).unwrap();
        assert!(output.contains("\"sourceEventSeqs\":[1,2,3,5]"));
    }
}
