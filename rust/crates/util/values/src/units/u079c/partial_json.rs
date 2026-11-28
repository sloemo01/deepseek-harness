//! Lazily scanned view of one JSON object's top-level fields, built from text
//! that may still be streaming or from an already parsed object.

use std::collections::HashMap;

use dsh_prelude::serde_json::{Map, Value as JsonValue};

/// Granularity of a length read; a change is reported only when the
/// rounded-up step moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LengthReadOptions {
    /// Characters per step; defaults to 1 (every character counts).
    pub step: Option<usize>,
    /// Completed characters included in the displayed total.
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    String,
    Value,
}

#[derive(Debug, Clone)]
struct Entry {
    kind: EntryKind,
    raw: String,
    complete: bool,
    invalid: bool,
    decoded_prefix: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Scan {
    entries: HashMap<String, Entry>,
    order: Vec<String>,
    closed: bool,
    invalid: bool,
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn eof(&self) -> bool {
        self.at >= self.text.len()
    }

    fn peek(&self) -> Option<char> {
        self.text.get(self.at..)?.chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\n' | '\r' | '\t')) {
            self.next();
        }
    }
}

fn parse_json_string_literal(text: &str) -> Result<String, ()> {
    dsh_prelude::serde_json::from_str::<String>(text).map_err(|_| ())
}

/// Parse a key that must close before the field can be identified. Returns
/// `Ok(None)` for a streaming incomplete key.
fn parse_key(parser: &mut Parser<'_>) -> Result<Option<String>, ()> {
    debug_assert_eq!(parser.peek(), Some('"'));
    let start = parser.at;
    parser.next();
    let mut escaped = false;
    while let Some(c) = parser.next() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return parse_json_string_literal(&parser.text[start..parser.at]).map(Some);
        } else if c < ' ' {
            return Err(());
        }
    }
    parser.at = start;
    Ok(None)
}

fn decode_unicode_escape(hex: &str) -> char {
    let unit = u32::from_str_radix(hex, 16).unwrap_or(0xfffd);
    char::from_u32(unit).unwrap_or('\u{fffd}')
}

/// Parse a string value while retaining the longest decoded valid prefix.
fn parse_string_value(parser: &mut Parser<'_>) -> Entry {
    debug_assert_eq!(parser.peek(), Some('"'));
    parser.next();
    let content_start = parser.at;
    let mut decoded = String::new();
    let mut invalid = false;
    let mut complete = false;
    while !parser.eof() {
        let c = parser.next().expect("eof checked");
        if c == '"' {
            complete = true;
            break;
        }
        if c < ' ' {
            invalid = true;
            break;
        }
        if c != '\\' {
            decoded.push(c);
            continue;
        }
        let Some(kind) = parser.next() else {
            break;
        };
        match kind {
            '"' => decoded.push('"'),
            '\\' => decoded.push('\\'),
            '/' => decoded.push('/'),
            'b' => decoded.push('\u{0008}'),
            'f' => decoded.push('\u{000c}'),
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            'u' => {
                let hex_start = parser.at;
                let mut valid = true;
                for _ in 0..4 {
                    match parser.peek() {
                        Some(c) if c.is_ascii_hexdigit() => {
                            parser.next();
                        }
                        Some(_) => {
                            valid = false;
                            break;
                        }
                        None => break,
                    }
                }
                let width = parser.at - hex_start;
                if !valid {
                    invalid = true;
                    break;
                }
                if width < 4 {
                    // A streaming suffix can complete this escape later. Rewind
                    // so the raw range and future scans remain authoritative.
                    parser.at = hex_start;
                    break;
                }
                decoded.push(decode_unicode_escape(&parser.text[hex_start..parser.at]));
            }
            _ => {
                invalid = true;
                break;
            }
        }
    }
    let content_end = if complete { parser.at - 1 } else { parser.at };
    Entry {
        kind: EntryKind::String,
        raw: parser.text[content_start..content_end].to_string(),
        complete,
        invalid,
        decoded_prefix: Some(decoded),
    }
}

fn parse_nested_value(parser: &mut Parser<'_>) -> Entry {
    let start = parser.at;
    let first = parser.next().expect("nested value starts with a bracket");
    let mut stack = vec![if first == '{' { '}' } else { ']' }];
    let mut in_string = false;
    let mut escaped = false;
    let mut complete = false;
    let mut invalid = false;
    while let Some(c) = parser.next() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                if stack.pop() != Some(c) {
                    invalid = true;
                    break;
                }
                if stack.is_empty() {
                    complete = true;
                    break;
                }
            }
            _ => {}
        }
    }
    Entry {
        kind: EntryKind::Value,
        raw: parser.text[start..parser.at].to_string(),
        complete,
        invalid,
        decoded_prefix: None,
    }
}

fn parse_scalar_value(parser: &mut Parser<'_>) -> Entry {
    let start = parser.at;
    while let Some(c) = parser.peek() {
        if c == ',' || c == '}' || matches!(c, ' ' | '\n' | '\r' | '\t') {
            break;
        }
        parser.next();
    }
    let end = parser.at;
    let delimiter_closed = matches!(parser.peek(), Some(',' | '}' | ' ' | '\n' | '\r' | '\t'));
    Entry {
        kind: EntryKind::Value,
        raw: parser.text[start..end].to_string(),
        complete: delimiter_closed,
        invalid: false,
        decoded_prefix: None,
    }
}

fn scan_text(text: &str) -> Scan {
    let mut scan = Scan::default();
    let mut parser = Parser::new(text);
    parser.skip_ws();
    if parser.eof() {
        return scan;
    }
    if parser.next() != Some('{') {
        scan.invalid = true;
        return scan;
    }
    let mut need_key = true;
    while !parser.eof() {
        parser.skip_ws();
        if parser.eof() {
            break;
        }
        if !need_key {
            match parser.next() {
                Some(',') => {
                    need_key = true;
                    continue;
                }
                Some('}') => {
                    scan.closed = true;
                    parser.skip_ws();
                    if !parser.eof() {
                        scan.invalid = true;
                    }
                    return scan;
                }
                _ => {
                    scan.invalid = true;
                    return scan;
                }
            }
        }
        match parser.peek() {
            Some('}') => {
                parser.next();
                scan.closed = true;
                parser.skip_ws();
                if !parser.eof() {
                    scan.invalid = true;
                }
                return scan;
            }
            Some('"') => {}
            _ => {
                scan.invalid = true;
                return scan;
            }
        }
        let key = match parse_key(&mut parser) {
            Ok(Some(key)) => key,
            Ok(None) => break,
            Err(()) => {
                scan.invalid = true;
                return scan;
            }
        };
        parser.skip_ws();
        if parser.eof() {
            break;
        }
        if parser.next() != Some(':') {
            scan.invalid = true;
            return scan;
        }
        parser.skip_ws();
        if parser.eof() {
            break;
        }
        let entry = match parser.peek() {
            Some('"') => parse_string_value(&mut parser),
            Some('{') | Some('[') => parse_nested_value(&mut parser),
            Some('}') | Some(',') | Some(':') | Some(']') => {
                scan.invalid = true;
                return scan;
            }
            Some(_) => parse_scalar_value(&mut parser),
            None => break,
        };
        if entry.invalid && entry.kind == EntryKind::Value {
            scan.invalid = true;
        }
        if !scan.entries.contains_key(&key) {
            scan.order.push(key.clone());
        }
        scan.entries.insert(key, entry);
        need_key = false;
    }
    scan
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_prefix(text: &str, limit: usize) -> String {
    let mut units = 0;
    let mut result = String::new();
    for c in text.chars() {
        let width = c.len_utf16();
        if units + width > limit {
            break;
        }
        units += width;
        result.push(c);
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ReadKind {
    Closed,
    Keys,
    Has,
    Complete,
    Text,
    Value,
    Length { step: usize, offset: usize },
    Prefix { limit: usize },
    Exceeds { limit: usize },
}

#[derive(Debug, Clone, PartialEq)]
enum Observed {
    Bool(bool),
    Keys(usize),
    Length(Option<usize>),
    Text(Option<String>),
    Value(Option<JsonValue>),
}

#[derive(Debug, Clone)]
struct RememberedRead {
    completion: bool,
    last: Observed,
}

/// A streaming or sealed view of top-level JSON object fields. Every reader is
/// total: an absent or differently typed field answers `None` (or `false`),
/// never an error.
#[derive(Debug, Clone)]
pub struct PartialArguments {
    text: String,
    object: Option<Map<String, JsonValue>>,
    sealed: bool,
    reads: HashMap<(ReadKind, String), RememberedRead>,
}

impl Default for PartialArguments {
    fn default() -> Self {
        Self::empty()
    }
}

impl PartialArguments {
    /// The view of a call with no arguments available.
    pub fn empty() -> Self {
        Self::from_object(JsonValue::Object(Map::new()))
    }

    /// View finished argument text without scanning it until a reader asks.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            object: None,
            sealed: true,
            reads: HashMap::new(),
        }
    }

    /// Start a streaming view to which fragments may be appended.
    pub fn streaming() -> Self {
        Self {
            text: String::new(),
            object: None,
            sealed: false,
            reads: HashMap::new(),
        }
    }

    /// View an already parsed argument payload. A non-object payload has no fields.
    pub fn from_object(value: JsonValue) -> Self {
        let object = match value {
            JsonValue::Object(object) => object,
            _ => Map::new(),
        };
        Self {
            text: String::new(),
            object: Some(object),
            sealed: true,
            reads: HashMap::new(),
        }
    }

    /// Whether this view rejects further appends.
    pub fn is_sealed(&self) -> bool {
        self.sealed
    }

    /// Whether indexing or a content read found invalid JSON; unread value
    /// contents are not validated.
    pub fn invalid(&self) -> bool {
        let scan = self.scan();
        scan.invalid || scan.entries.values().any(|entry| entry.invalid)
    }

    /// Retain streamed argument text without scanning it.
    pub fn append(&mut self, fragment: &str) {
        if self.sealed {
            panic!("PartialArguments: cannot append to a sealed view");
        }
        self.text.push_str(fragment);
    }

    /// Reconcile a streamed prefix with authoritative complete text, retaining
    /// the view when every character matches.
    pub fn settle(mut self, text: &str) -> Self {
        if self.object.is_some() || text != self.text {
            return Self::from_text(text);
        }
        self.text = text.to_string();
        self.sealed = true;
        self
    }

    /// Compare observed answers and advance their publication baseline.
    /// Unread views remain unscanned. Sealed views clear their read cache after
    /// this publication, matching the oracle's single final invalidation.
    pub fn refresh(&mut self) -> bool {
        if self.reads.is_empty() {
            return false;
        }
        let keys: Vec<_> = self.reads.keys().cloned().collect();
        let mut changed = false;
        for pass in 0..2 {
            for (kind, key) in &keys {
                let completion = self
                    .reads
                    .get(&(*kind, key.clone()))
                    .is_some_and(|read| read.completion);
                if (pass == 0 && completion) || (pass == 1 && !completion) {
                    continue;
                }
                let now = self.observe(*kind, key);
                if let Some(read) = self.reads.get_mut(&(*kind, key.clone())) {
                    if read.last != now {
                        read.last = now;
                        changed = true;
                    }
                }
            }
        }
        if self.sealed {
            self.reads.clear();
        }
        changed
    }

    /// Whether no further fields can arrive.
    pub fn closed(&mut self) -> bool {
        self.remember(ReadKind::Closed, "")
    }

    /// Discovered fields in first-appearance order.
    pub fn keys(&mut self) -> Vec<String> {
        self.scan();
        let scan = self.scan();
        let result = if let Some(object) = &self.object {
            object.keys().cloned().collect()
        } else {
            scan.order.clone()
        };
        self.remember_plain(ReadKind::Keys, "", Observed::Keys(result.len()));
        result
    }

    /// Whether a top-level field has appeared.
    pub fn has(&mut self, key: &str) -> bool {
        self.remember(ReadKind::Has, key)
    }

    /// Whether a field's closing delimiter has arrived, without validating its
    /// contents beyond errors already encountered by content readers.
    pub fn complete(&mut self, key: &str) -> bool {
        self.remember(ReadKind::Complete, key)
    }

    /// Decoded UTF-16 length of a string field so far.
    pub fn string_length(&mut self, key: &str, options: LengthReadOptions) -> Option<usize> {
        let step = options.step.unwrap_or(1).max(1);
        let offset = options.offset.unwrap_or(0);
        self.remember(ReadKind::Length { step, offset }, key)
    }

    /// Whether a string is longer than a decoded UTF-16 length limit.
    pub fn string_exceeds(&mut self, key: &str, max_length: usize) -> bool {
        self.remember(ReadKind::Exceeds { limit: max_length }, key)
    }

    /// Decoded string text so far, including a streaming prefix.
    pub fn text(&mut self, key: &str) -> Option<String> {
        self.remember(ReadKind::Text, key)
    }

    /// Bounded decoded string prefix, measured in UTF-16 units.
    pub fn text_prefix(&mut self, key: &str, max_length: usize) -> Option<String> {
        self.remember(
            ReadKind::Prefix {
                limit: max_length.max(1),
            },
            key,
        )
    }

    /// Parsed completed non-string argument; strings intentionally return `None`.
    pub fn value(&mut self, key: &str) -> Option<JsonValue> {
        self.remember(ReadKind::Value, key)
    }

    fn scan(&self) -> Scan {
        if self.object.is_some() {
            Scan {
                closed: true,
                ..Scan::default()
            }
        } else {
            scan_text(&self.text)
        }
    }

    fn remember<T>(&mut self, kind: ReadKind, key: &str) -> T
    where
        Observed: IntoObserved<T>,
        T: Clone,
    {
        let observed = self.observe(kind, key);
        if !self.sealed {
            self.reads
                .entry((kind, key.to_string()))
                .or_insert(RememberedRead {
                    completion: kind == ReadKind::Complete,
                    last: observed.clone(),
                });
        }
        observed.into_value()
    }

    fn remember_plain(&mut self, kind: ReadKind, key: &str, observed: Observed) {
        if !self.sealed {
            self.reads
                .entry((kind, key.to_string()))
                .or_insert(RememberedRead {
                    completion: false,
                    last: observed,
                });
        }
    }

    fn observe(&self, kind: ReadKind, key: &str) -> Observed {
        match kind {
            ReadKind::Closed => Observed::Bool(self.closed_now()),
            ReadKind::Keys => {
                let len = self
                    .object
                    .as_ref()
                    .map_or_else(|| self.scan().order.len(), Map::len);
                Observed::Keys(len)
            }
            ReadKind::Has => Observed::Bool(self.has_now(key)),
            ReadKind::Complete => Observed::Bool(self.complete_now(key)),
            ReadKind::Text => Observed::Text(self.text_now(key, None)),
            ReadKind::Value => Observed::Value(self.value_now(key)),
            ReadKind::Length { .. } => Observed::Length(self.length_now(key, None)),
            ReadKind::Prefix { limit } => Observed::Text(self.text_now(key, Some(limit))),
            ReadKind::Exceeds { limit } => Observed::Bool(
                self.length_now(key, Some(limit + 1))
                    .is_some_and(|length| length > limit),
            ),
        }
    }

    fn closed_now(&self) -> bool {
        if self.sealed {
            return true;
        }
        let scan = self.scan();
        scan.closed || scan.invalid
    }

    fn has_now(&self, key: &str) -> bool {
        if let Some(object) = &self.object {
            return object.contains_key(key);
        }
        self.scan().entries.contains_key(key)
    }

    fn complete_now(&self, key: &str) -> bool {
        if let Some(object) = &self.object {
            return object.contains_key(key);
        }
        self.scan()
            .entries
            .get(key)
            .is_some_and(|entry| entry.complete && !entry.invalid)
    }

    fn length_now(&self, key: &str, limit: Option<usize>) -> Option<usize> {
        let text = self.text_now(key, limit)?;
        Some(utf16_len(&text))
    }

    fn text_now(&self, key: &str, limit: Option<usize>) -> Option<String> {
        let text = if let Some(object) = &self.object {
            object.get(key)?.as_str()?.to_string()
        } else {
            let entry = self.scan().entries.get(key)?.clone();
            if entry.kind != EntryKind::String {
                return None;
            }
            entry.decoded_prefix?
        };
        Some(match limit {
            Some(limit) => utf16_prefix(&text, limit),
            None => text,
        })
    }

    fn value_now(&self, key: &str) -> Option<JsonValue> {
        if let Some(object) = &self.object {
            let value = object.get(key)?;
            return (!value.is_string()).then(|| value.clone());
        }
        let scan = self.scan();
        let entry = scan.entries.get(key)?;
        if entry.kind != EntryKind::Value || !entry.complete || entry.invalid {
            return None;
        }
        dsh_prelude::serde_json::from_str::<JsonValue>(&entry.raw).ok()
    }
}

trait IntoObserved<T> {
    fn into_value(self) -> T;
}

impl IntoObserved<bool> for Observed {
    fn into_value(self) -> bool {
        match self {
            Self::Bool(value) => value,
            _ => false,
        }
    }
}

impl IntoObserved<Option<usize>> for Observed {
    fn into_value(self) -> Option<usize> {
        match self {
            Self::Length(value) => value,
            _ => None,
        }
    }
}

impl IntoObserved<Option<String>> for Observed {
    fn into_value(self) -> Option<String> {
        match self {
            Self::Text(value) => value,
            _ => None,
        }
    }
}

impl IntoObserved<Option<JsonValue>> for Observed {
    fn into_value(self) -> Option<JsonValue> {
        match self {
            Self::Value(value) => value,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn streams_string_prefixes_before_closing_quote() {
        let mut args = PartialArguments::streaming();
        args.append("{\"path\":\"hel");
        assert!(args.has("path"));
        assert!(!args.complete("path"));
        assert_eq!(args.text("path").as_deref(), Some("hel"));
        assert_eq!(
            args.string_length("path", LengthReadOptions::default()),
            Some(3)
        );
        assert!(!args.refresh());
        args.append("lo\"}");
        assert!(args.complete("path"));
        assert_eq!(args.text("path").as_deref(), Some("hello"));
    }

    #[test]
    fn decodes_escapes_and_keeps_valid_prefix_before_bad_escape() {
        let args = PartialArguments::from_text(r#"{"text":"a\nb\q"}"#);
        assert_eq!(args.text.clone(), r#"{"text":"a\nb\q"}"#);
        let mut args = args;
        assert_eq!(args.text("text").as_deref(), Some("a\nb"));
        assert!(!args.complete("text"));
    }

    #[test]
    fn reads_completed_non_string_values_only() {
        let mut streaming = PartialArguments::streaming();
        streaming.append("{\"count\":12");
        assert_eq!(streaming.value("count"), None);
        streaming.append(",\"flag\":true}");
        assert_eq!(streaming.value("count"), Some(json!(12)));
        assert_eq!(streaming.value("flag"), Some(json!(true)));
        assert_eq!(
            streaming.keys(),
            vec!["count".to_string(), "flag".to_string()]
        );
    }

    #[test]
    fn object_views_have_sealed_field_behavior() {
        let mut args = PartialArguments::from_object(json!({"s":"abcdef","n":4}));
        assert!(args.closed());
        assert_eq!(args.text_prefix("s", 3).as_deref(), Some("abc"));
        assert_eq!(args.value("n"), Some(json!(4)));
        assert_eq!(args.value("s"), None);
    }
}
