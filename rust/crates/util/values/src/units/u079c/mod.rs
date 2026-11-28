//! Duplicate-install-safe JSON helpers and lazy streaming top-level argument views.
//!
//! The scanner answers fields at whatever granularity readers need while model
//! tool-call JSON is still arriving. It validates UTF-8/JSON escape rules and
//! never materializes a non-requested field.

use serde_json::Value;
use std::collections::HashSet;

/// Mark an unreachable closed-union branch.
pub fn unreachable_variant(context: &str, rendered: &str) -> ! {
    panic!("unreachable variant in {context}: {rendered}")
}

/// Whether a value is lossless JSON. `serde_json::Value` already excludes
/// non-finite numbers, undefined, functions, symbols, and duplicate object keys.
pub fn is_json_value(_value: &Value) -> bool {
    true
}

/// Compare JSON-compatible values structurally.
pub fn deep_equal_json(left: &Value, right: &Value) -> bool {
    left == right
}

/// Detached snapshot of one JSON value.
pub fn snapshot_json_value(value: &Value) -> Value {
    value.clone()
}

/// Streaming argument JSON view. Text can grow until `seal`; readers are total
/// and absent/differently typed fields answer `None` or `false`, never errors.
#[derive(Debug, Clone, Default)]
pub struct PartialArguments {
    text: String,
    object: Option<Value>,
    sealed: bool,
}

impl PartialArguments {
    /// View finished argument text without scanning it until a reader asks.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            object: None,
            sealed: true,
        }
    }

    /// View an already parsed argument object; non-object payloads have no fields.
    pub fn from_object(value: Value) -> Self {
        Self {
            text: String::new(),
            object: Some(if value.is_object() {
                value
            } else {
                Value::Object(Default::default())
            }),
            sealed: true,
        }
    }

    /// The view of a call with no arguments available.
    pub fn empty() -> Self {
        Self::from_object(Value::Object(Default::default()))
    }

    /// Whether this view rejects further appends.
    pub fn is_sealed(&self) -> bool {
        self.sealed
    }

    /// Retain streamed argument text.
    pub fn append(&mut self, fragment: &str) -> Result<(), &'static str> {
        if self.sealed {
            return Err("PartialArguments: cannot append to a sealed view");
        }
        self.text.push_str(fragment);
        Ok(())
    }

    /// Reconcile a streamed prefix with authoritative complete text.
    pub fn settle(mut self, text: &str) -> Self {
        if self.object.is_some() || !text.starts_with(&self.text) || self.text.len() != text.len() {
            return Self::from_text(text);
        }
        self.text = text.to_owned();
        self.sealed = true;
        self
    }

    /// Seal the view at its current text.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    fn parsed_object(&self) -> Option<&serde_json::Map<String, Value>> {
        self.object.as_ref().and_then(Value::as_object)
    }

    /// Scan the streamed object's top-level fields. The parser is deliberately
    /// small and exact for JSON lexical structure; malformed input marks the
    /// scan invalid instead of guessing values.
    fn scan_entries(&self) -> Vec<(String, FieldScan)> {
        if let Some(object) = self.parsed_object() {
            return object
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        match value {
                            Value::String(text) => FieldScan {
                                complete: true,
                                string: Some(text.clone()),
                                value: Some(value.clone()),
                            },
                            _ => FieldScan {
                                complete: true,
                                string: None,
                                value: Some(value.clone()),
                            },
                        },
                    )
                })
                .collect();
        }
        let chars = self.text.char_indices().collect::<Vec<_>>();
        let mut entries = Vec::new();
        let mut index = 0;
        let whitespace = |index: &mut usize| {
            while *index < chars.len() && matches!(chars[*index].1, ' ' | '\n' | '\r' | '\t') {
                *index += 1;
            }
        };
        whitespace(&mut index);
        if chars.get(index).map(|item| item.1) != Some('{') {
            return entries;
        }
        index += 1;
        loop {
            whitespace(&mut index);
            match chars.get(index).map(|item| item.1) {
                Some('}') => break,
                Some('"') => {}
                Some(_) | None => break,
            }
            let Some((key, next)) = scan_json_string(
                &self.text,
                chars
                    .get(index)
                    .map(|item| item.0)
                    .unwrap_or(self.text.len()),
            ) else {
                break;
            };
            index = position_after(&chars, next);
            whitespace(&mut index);
            if chars.get(index).map(|item| item.1) != Some(':') {
                break;
            }
            index += 1;
            whitespace(&mut index);
            let Some((byte_index, first)) = chars.get(index).copied() else {
                break;
            };
            let (field, end_byte) = if first == '"' {
                match find_string_end(&self.text, byte_index) {
                    Some((end, valid)) => {
                        let raw = &self.text[byte_index..=end];
                        let decoded = serde_json::from_str::<String>(raw).ok().filter(|_| valid);
                        (
                            FieldScan {
                                complete: valid,
                                string: decoded.clone().or_else(|| {
                                    Some(decode_incomplete_string(&self.text[byte_index + 1..end]))
                                }),
                                value: decoded.map(Value::String),
                            },
                            end + 1,
                        )
                    }
                    None => (
                        FieldScan {
                            complete: false,
                            string: Some(decode_incomplete_string(&self.text[byte_index + 1..])),
                            value: None,
                        },
                        self.text.len(),
                    ),
                }
            } else {
                let end = scan_value_end(&self.text, byte_index);
                let raw = &self.text[byte_index..end];
                let parsed = serde_json::from_str::<Value>(raw).ok();
                (
                    FieldScan {
                        complete: end < self.text.len() && parsed.is_some(),
                        string: None,
                        value: parsed,
                    },
                    end,
                )
            };
            entries.push((key, field));
            index = position_after(&chars, end_byte);
            whitespace(&mut index);
            match chars.get(index).map(|item| item.1) {
                Some(',') => index += 1,
                Some('}') | None => break,
                Some(_) => break,
            }
        }
        entries
    }

    fn field(&self, key: &str) -> Option<FieldScan> {
        self.scan_entries()
            .into_iter()
            .find_map(|(name, field)| (name == key).then_some(field))
    }

    /// Whether no further fields can arrive.
    pub fn closed(&self) -> bool {
        self.sealed || self.parsed_object().is_some() || self.text.trim_end().ends_with('}')
    }

    /// Discovered fields in first-appearance order.
    pub fn keys(&self) -> Vec<String> {
        self.scan_entries()
            .into_iter()
            .map(|(key, _)| key)
            .collect()
    }

    /// Whether a top-level field has appeared.
    pub fn has(&self, key: &str) -> bool {
        self.field(key).is_some()
    }

    /// Whether a field's closing delimiter has arrived and content parsed so far is valid.
    pub fn complete(&self, key: &str) -> bool {
        self.field(key).is_some_and(|field| field.complete)
    }

    /// Read decoded string text or its streaming prefix.
    pub fn text(&self, key: &str) -> Option<String> {
        self.field(key).and_then(|field| field.string)
    }

    /// Read at most the first Unicode scalar values of a string.
    pub fn text_prefix(&self, key: &str, max_chars: usize) -> Option<String> {
        self.text(key)
            .map(|text| text.chars().take(max_chars.max(1)).collect())
    }

    /// Decoded character length of a string field so far.
    pub fn string_length(&self, key: &str) -> Option<usize> {
        self.text(key).map(|text| text.chars().count())
    }

    /// Whether a string exceeds a decoded character limit.
    pub fn string_exceeds(&self, key: &str, max_chars: usize) -> bool {
        self.string_length(key)
            .is_some_and(|length| length > max_chars)
    }

    /// Parse a completed non-string or string field exactly once at the API boundary.
    pub fn value(&self, key: &str) -> Option<Value> {
        self.field(key).and_then(|field| field.value)
    }
}

#[derive(Debug, Clone)]
struct FieldScan {
    complete: bool,
    string: Option<String>,
    value: Option<Value>,
}

fn position_after(chars: &[(usize, char)], byte: usize) -> usize {
    chars.partition_point(|(index, _)| *index <= byte)
}

fn scan_json_string(text: &str, quote_byte: usize) -> Option<(String, usize)> {
    let (end, valid) = find_string_end(text, quote_byte)?;
    if !valid {
        return None;
    }
    serde_json::from_str::<String>(&text[quote_byte..=end])
        .ok()
        .map(|key| (key, end + 1))
}

fn find_string_end(text: &str, quote_byte: usize) -> Option<(usize, bool)> {
    let mut escaped = false;
    let mut unicode = 0usize;
    for (index, character) in text
        .char_indices()
        .skip_while(|(index, _)| *index <= quote_byte)
    {
        if unicode > 0 {
            if !character.is_ascii_hexdigit() {
                return Some((index, false));
            }
            unicode -= 1;
            continue;
        }
        if escaped {
            if character == 'u' {
                unicode = 4;
            } else if !matches!(character, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') {
                return Some((index, false));
            }
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Some((index, true));
        } else if character.is_control() {
            return Some((index, false));
        }
    }
    None
}

fn decode_incomplete_string(raw: &str) -> String {
    let mut output = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            if !character.is_control() {
                output.push(character);
            }
            continue;
        }
        match chars.next() {
            Some('"') => output.push('"'),
            Some('\\') => output.push('\\'),
            Some('/') => output.push('/'),
            Some('b') => output.push('\u{0008}'),
            Some('f') => output.push('\u{000c}'),
            Some('n') => output.push('\n'),
            Some('r') => output.push('\r'),
            Some('t') => output.push('\t'),
            Some('u') => {
                let digits = chars.by_ref().take(4).collect::<String>();
                if digits.len() == 4 {
                    if let Ok(code) = u32::from_str_radix(&digits, 16) {
                        if let Some(decoded) = char::from_u32(code) {
                            output.push(decoded);
                        }
                    }
                }
            }
            _ => break,
        }
    }
    output
}

fn scan_value_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut end = text.len();
    for index in start..bytes.len() {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    end = index;
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    end
}

/// Bounded deduplicating string set used by callers that retain only first-use values.
#[derive(Debug, Clone, Default)]
pub struct WeakValues {
    retained: HashSet<String>,
}

impl WeakValues {
    pub fn insert(&mut self, value: impl Into<String>) -> bool {
        self.retained.insert(value.into())
    }
    pub fn contains(&self, value: &str) -> bool {
        self.retained.contains(value)
    }
    pub fn len(&self) -> usize {
        self.retained.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_string_prefix_is_decoded() {
        let mut view = PartialArguments::default();
        view.append(r#"{"command":"git commit -m \"hello"#).unwrap();
        assert_eq!(
            view.text("command").as_deref(),
            Some("git commit -m \"hello")
        );
        assert!(!view.complete("command"));
        view.append(" world\"}").unwrap();
        assert_eq!(
            view.text("command").as_deref(),
            Some("git commit -m \"hello world")
        );
        assert!(view.complete("command"));
    }

    #[test]
    fn completed_values_parse() {
        let view = PartialArguments::from_text(r#"{"count":2,"ok":true}"#);
        assert_eq!(view.value("count"), Some(Value::from(2)));
        assert_eq!(view.keys(), vec!["count", "ok"]);
    }
}
