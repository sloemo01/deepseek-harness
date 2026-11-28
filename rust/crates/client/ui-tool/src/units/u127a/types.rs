//! Shared Tool-call data types and workspace-path helpers.
//!
//! These are the Rust equivalents of the narrow record surfaces consumed by
//! `packages/client/ui-tool`. The values stay locale-neutral and JSON-shaped so
//! both native GPUI and a future browser-facing Rust renderer can reuse the
//! same derivations.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::{self, Map, Value};

/// Parameters passed to a conversation translator.
pub type TranslateParams = [(String, String)];

/// Translator supplied by the conversation locale owner.
///
/// The first argument is the locale key and the second contains named
/// interpolation values. Implementations are expected to apply the exact same
/// dictionary and plural formatting as the TypeScript `TranslateNS` seat.
pub type TranslateFn<'a> = dyn Fn(&str, &[(&str, String)]) -> String + 'a;

/// Invoke a translator without interpolation values.
pub fn tr(t: &TranslateFn<'_>, key: &str) -> String {
    t(key, &[])
}

/// Invoke a translator with interpolation values.
pub fn trp(t: &TranslateFn<'_>, key: &str, params: &[(&str, String)]) -> String {
    t(key, params)
}

/// Convenience interpolation conversion for integer counts.
pub fn count_param(name: &str, value: usize) -> (String, String) {
    (name.to_string(), value.to_string())
}

fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling accepted by the Host.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

/// Resolve a Workspace-relative path into the Host-facing spelling.
pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_string();
    }
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_string();
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    let mut relative = path;
    while let Some(rest) = relative
        .strip_prefix("./")
        .or_else(|| relative.strip_prefix(".\\"))
        .or_else(|| relative.strip_prefix('/'))
        .or_else(|| relative.strip_prefix('\\'))
    {
        relative = rest;
    }
    format!("{base}{separator}{relative}")
}

/// Abbreviate a POSIX home directory for display.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_string();
    };
    if is_windows_style_path(path) || is_windows_style_path(home) {
        return path.to_string();
    }
    let root = home.trim_end_matches('/');
    if root.is_empty() || root == "/" {
        return path.to_string();
    }
    if path.trim_end_matches('/') == root {
        return "~".to_string();
    }
    if let Some(rest) = path.strip_prefix(root) {
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// Strip the workspace root from a workspace-rooted absolute path.
pub fn relativize_to_cwd(text: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return text.to_string();
    };
    let root = cwd.trim_end_matches(['/', '\\']);
    for separator in ['/', '\\'] {
        let prefix = format!("{root}{separator}");
        if let Some(rest) = text.strip_prefix(&prefix) {
            return rest.to_string();
        }
    }
    text.to_string()
}

/// Display a path relative to the workspace and then abbreviate its POSIX home.
pub fn display_workspace_path(path: &str, cwd: Option<&str>, home: Option<&str>) -> String {
    abbreviate_home_path(&relativize_to_cwd(path, cwd), home)
}

/// Read one absolute location from opaque persisted result metadata.
pub fn recorded_absolute_path(meta: Option<&Value>, field: &str) -> Option<String> {
    let value = meta?.as_object()?.get(field)?.as_str()?;
    is_absolute_workspace_path(value).then(|| value.to_string())
}

/// One lazily scanned top-level argument view.
///
/// Complete calls normally use [`ToolArgs::from_text`], whose values are read
/// with `serde_json`. For incomplete streamed text the scanner recognizes
/// top-level fields and decodes valid string prefixes without throwing, which
/// is the behavior row summaries need while arguments are still arriving.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolArgs {
    object: Option<Map<String, Value>>,
    text: String,
    sealed: bool,
}

impl ToolArgs {
    /// The view of a call with no arguments available.
    pub fn empty() -> Self {
        Self::from_object(Map::new())
    }

    /// View finished argument text.
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let object = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.as_object().cloned());
        Self {
            object,
            text,
            sealed: true,
        }
    }

    /// View an already parsed argument payload.
    pub fn from_object(object: Map<String, Value>) -> Self {
        Self {
            object: Some(object),
            text: String::new(),
            sealed: true,
        }
    }

    /// View possibly incomplete streamed argument text.
    pub fn streaming(text: impl Into<String>) -> Self {
        Self {
            object: None,
            text: text.into(),
            sealed: false,
        }
    }

    /// Whether the outer object is complete or sealed.
    pub fn closed(&self) -> bool {
        self.sealed || scan_fields(&self.text).closed
    }

    /// List discovered fields in first-appearance order.
    pub fn keys(&self) -> Vec<String> {
        if let Some(object) = &self.object {
            object.keys().cloned().collect()
        } else {
            scan_fields(&self.text)
                .fields
                .into_iter()
                .map(|field| field.key)
                .collect()
        }
    }

    /// Whether a top-level field has appeared.
    pub fn has(&self, key: &str) -> bool {
        if let Some(object) = &self.object {
            object.contains_key(key)
        } else {
            scan_fields(&self.text)
                .fields
                .into_iter()
                .any(|field| field.key == key)
        }
    }

    /// Whether a field's closing delimiter has arrived and its value is valid.
    pub fn complete(&self, key: &str) -> bool {
        if let Some(object) = &self.object {
            return object.contains_key(key);
        }
        scan_fields(&self.text)
            .fields
            .into_iter()
            .find(|field| field.key == key)
            .is_some_and(|field| field.complete && field.valid)
    }

    /// Read a decoded string, including a streaming prefix.
    pub fn text(&self, key: &str) -> Option<String> {
        if let Some(object) = &self.object {
            return object.get(key)?.as_str().map(ToOwned::to_owned);
        }
        let scan = scan_fields(&self.text);
        let field = scan.fields.into_iter().find(|field| field.key == key)?;
        if field.kind != FieldKind::String {
            return None;
        }
        decode_json_string_prefix(&self.text[field.start..field.end.min(self.text.len())])
            .map(|decoded| decoded.text)
    }

    /// Read a bounded decoded string prefix.
    pub fn text_prefix(&self, key: &str, max_length: usize) -> Option<String> {
        let text = self.text(key)?;
        Some(text.chars().take(max_length.max(1)).collect())
    }

    /// Read a completed non-string argument.
    pub fn value(&self, key: &str) -> Option<Value> {
        if let Some(object) = &self.object {
            let value = object.get(key)?;
            return (!value.is_string()).then(|| value.clone());
        }
        let scan = scan_fields(&self.text);
        let field = scan.fields.into_iter().find(|field| field.key == key)?;
        if field.kind == FieldKind::String || !field.complete || !field.valid {
            return None;
        }
        serde_json::from_str(&self.text[field.start..field.end]).ok()
    }

    /// Read string length without requiring the caller to inspect the text.
    pub fn string_length(&self, key: &str) -> Option<usize> {
        self.text(key).map(|text| text.chars().count())
    }

    /// Whether a decoded string is longer than the supplied limit.
    pub fn string_exceeds(&self, key: &str, max_length: usize) -> bool {
        self.string_length(key)
            .is_some_and(|length| length > max_length)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    String,
    Value,
}

#[derive(Clone, Debug)]
struct FieldScan {
    key: String,
    kind: FieldKind,
    start: usize,
    end: usize,
    complete: bool,
    valid: bool,
}

#[derive(Clone, Debug, Default)]
struct ScanResult {
    fields: Vec<FieldScan>,
    closed: bool,
}

fn skip_ws(text: &str, mut at: usize) -> usize {
    while at < text.len() && matches!(text.as_bytes()[at], b' ' | b'\n' | b'\r' | b'\t') {
        at += 1;
    }
    at
}

fn scan_json_string_end(text: &str, quote: usize) -> Option<usize> {
    let mut escaped = false;
    for (at, ch) in text.char_indices().skip_while(|(at, _)| *at <= quote) {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(at);
        }
    }
    None
}

fn scan_value_end(text: &str, start: usize) -> Option<usize> {
    let mut stack: Vec<u8> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for (at, ch) in text.char_indices().skip_while(|(at, _)| *at < start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => stack.push(if ch == '{' { b'}' } else { b']' }),
            '}' | ']' => {
                if stack.pop() != Some(ch as u8) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(at + ch.len_utf8());
                }
            }
            ',' if stack.is_empty() => return Some(at),
            _ => {}
        }
        if stack.is_empty()
            && !matches!(ch, ' ' | '\n' | '\r' | '\t')
            && !matches!(ch, '"' | '{' | '[')
            && matches!(ch, '}' | ']')
        {
            return Some(at);
        }
    }
    None
}

fn scan_fields(text: &str) -> ScanResult {
    let mut result = ScanResult::default();
    let mut at = skip_ws(text, 0);
    if at >= text.len() || text.as_bytes()[at] != b'{' {
        return result;
    }
    at += 1;
    loop {
        at = skip_ws(text, at);
        if at >= text.len() {
            break;
        }
        if text.as_bytes()[at] == b'}' {
            result.closed = true;
            break;
        }
        if text.as_bytes()[at] != b'"' {
            break;
        }
        let Some(key_end_quote) = scan_json_string_end(text, at) else {
            break;
        };
        let key_raw = &text[at + 1..key_end_quote];
        let key = decode_json_string_prefix(key_raw)
            .filter(|decoded| decoded.valid)
            .map(|decoded| decoded.text);
        let Some(key) = key else { break };
        at = skip_ws(text, key_end_quote + 1);
        if at >= text.len() || text.as_bytes()[at] != b':' {
            break;
        }
        at = skip_ws(text, at + 1);
        if at >= text.len() {
            break;
        }
        if text.as_bytes()[at] == b'"' {
            let content_start = at + 1;
            if let Some(close) = scan_json_string_end(text, at) {
                let mut end = close;
                let after = skip_ws(text, close + 1);
                let complete = after < text.len() && matches!(text.as_bytes()[after], b',' | b'}');
                if complete {
                    end = close;
                }
                let raw = &text[content_start..close];
                let valid = decode_json_string_prefix(raw).is_some_and(|d| d.valid);
                result.fields.push(FieldScan {
                    key,
                    kind: FieldKind::String,
                    start: content_start,
                    end,
                    complete,
                    valid,
                });
                at = if complete { after + 1 } else { close + 1 };
            } else {
                result.fields.push(FieldScan {
                    key,
                    kind: FieldKind::String,
                    start: content_start,
                    end: text.len(),
                    complete: false,
                    valid: true,
                });
                break;
            }
        } else {
            let value_start = at;
            let Some(mut end) = scan_value_end(text, value_start) else {
                break;
            };
            let mut complete = false;
            let after = skip_ws(text, end);
            if after < text.len() && matches!(text.as_bytes()[after], b',' | b'}') {
                complete = true;
                end = after;
            }
            let raw = text[value_start..end].trim();
            let valid = serde_json::from_str::<Value>(raw).is_ok();
            result.fields.push(FieldScan {
                key,
                kind: FieldKind::Value,
                start: value_start,
                end: value_start + raw.len(),
                complete,
                valid,
            });
            if after >= text.len() {
                break;
            }
            at = after + 1;
            if text.as_bytes()[after] == b'}' {
                result.closed = true;
                break;
            }
        }
    }
    result
}

#[derive(Debug)]
struct DecodedPrefix {
    text: String,
    valid: bool,
}

fn hex_value(ch: char) -> Option<u32> {
    ch.to_digit(16)
}

fn decode_json_string_prefix(raw: &str) -> Option<DecodedPrefix> {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    let mut valid = true;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let Some(escaped) = chars.next() else {
                break;
            };
            let decoded = match escaped {
                '"' => Some('"'),
                '\\' => Some('\\'),
                '/' => Some('/'),
                'b' => Some('\u{0008}'),
                'f' => Some('\u{000c}'),
                'n' => Some('\n'),
                'r' => Some('\r'),
                't' => Some('\t'),
                'u' => {
                    let mut value = 0_u32;
                    let mut complete = true;
                    for _ in 0..4 {
                        if let Some(hex) = chars.next().and_then(hex_value) {
                            value = value * 16 + hex;
                        } else {
                            complete = false;
                            break;
                        }
                    }
                    if !complete {
                        break;
                    }
                    char::from_u32(value)
                }
                _ => {
                    valid = false;
                    None
                }
            };
            let Some(decoded) = decoded else {
                valid = false;
                break;
            };
            out.push(decoded);
        } else if ch.is_control() {
            valid = false;
            break;
        } else {
            out.push(ch);
        }
    }
    Some(DecodedPrefix { text: out, valid })
}

/// A structured error carried by a settled Tool result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolError {
    pub name: String,
    pub code: String,
    pub extra: BTreeMap<String, Value>,
}

impl ToolError {
    /// Read the optional Auto-review reason without requiring it to be typed.
    pub fn reason(&self) -> Option<String> {
        self.extra
            .get("reason")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    }
}

/// One settled-result content block, preserving its complete raw JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolContentBlock {
    pub kind: String,
    pub text: Option<String>,
    pub attachment: Option<Value>,
    pub extra: BTreeMap<String, Value>,
}

impl ToolContentBlock {
    /// Construct a text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".to_string(),
            text: Some(text.into()),
            attachment: None,
            extra: BTreeMap::new(),
        }
    }

    /// Reconstruct the exact JSON field set represented by this block.
    pub fn to_value(&self) -> Value {
        let mut record = Map::new();
        record.insert("type".to_string(), Value::String(self.kind.clone()));
        if let Some(text) = &self.text {
            record.insert("text".to_string(), Value::String(text.clone()));
        }
        if let Some(attachment) = &self.attachment {
            record.insert("attachment".to_string(), attachment.clone());
        }
        for (key, value) in &self.extra {
            record.insert(key.clone(), value.clone());
        }
        Value::Object(record)
    }

    /// Convert an unvalidated content JSON value.
    pub fn from_value(value: &Value) -> Option<Self> {
        {
            let record = value.as_object()?;
            let kind = record
                .get("type")
                .or_else(|| record.get("kind"))?
                .as_str()?
                .to_string();
            let text = record
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string);
            let attachment = record.get("attachment").cloned();
            let mut extra = BTreeMap::new();
            for (key, field) in record {
                if !matches!(key.as_str(), "type" | "kind" | "text" | "attachment") {
                    extra.insert(key.clone(), field.clone());
                }
            }
            Some(Self {
                kind,
                text,
                attachment,
                extra,
            })
        }
    }
}

/// Call head backfilled from the in-window `tool/call` event.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCallHead {
    pub name: String,
    pub args_raw: String,
}

/// One preparing, dispatched, or settled Tool block.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolCallBlock {
    /// A settled result node (`kind: "tool-result"`).
    Result(ToolResultNode),
    /// A running preparing or started call.
    Running(RunningToolCall),
}

/// Preparing or dispatched call data.
#[derive(Clone, Debug, PartialEq)]
pub struct RunningToolCall {
    pub phase: RunningPhase,
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub args: ToolArgs,
    pub args_raw: Option<String>,
    pub sub_calls: Vec<ToolCallBlock>,
}

/// Running lifecycle phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunningPhase {
    Preparing,
    Start,
}

/// A tool result paired, when in-window, with its call head.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResultNode {
    pub kind: String,
    pub seq: i64,
    pub time: i64,
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub args: ToolArgs,
    pub call: Option<ToolCallHead>,
    pub call_time: Option<i64>,
    pub content: Vec<ToolContentBlock>,
    pub is_error: bool,
    pub error: Option<ToolError>,
    pub meta: Option<Value>,
    pub sub_calls: Vec<ToolCallBlock>,
}

impl ToolCallBlock {
    /// Whether this is a settled result.
    pub fn is_result(&self) -> bool {
        matches!(self, Self::Result(_))
    }

    /// Result accessor.
    pub fn result(&self) -> Option<&ToolResultNode> {
        match self {
            Self::Result(result) => Some(result),
            Self::Running(_) => None,
        }
    }

    /// Running accessor.
    pub fn running(&self) -> Option<&RunningToolCall> {
        match self {
            Self::Running(running) => Some(running),
            Self::Result(_) => None,
        }
    }

    /// Shared call id.
    pub fn call_id(&self) -> &str {
        match self {
            Self::Result(result) => &result.call_id,
            Self::Running(running) => &running.call_id,
        }
    }

    /// Shared parent call id.
    pub fn parent_call_id(&self) -> Option<&str> {
        match self {
            Self::Result(result) => result.parent_call_id.as_deref(),
            Self::Running(running) => running.parent_call_id.as_deref(),
        }
    }

    /// Shared lazy argument view.
    pub fn args(&self) -> &ToolArgs {
        match self {
            Self::Result(result) => &result.args,
            Self::Running(running) => &running.args,
        }
    }

    /// Build a settled successful text result for tests and adapters.
    pub fn text_result(
        call_id: impl Into<String>,
        name: impl Into<String>,
        args_raw: impl Into<String>,
        text: impl Into<String>,
        meta: Option<Value>,
    ) -> Self {
        let name = name.into();
        let args_raw = args_raw.into();
        Self::Result(ToolResultNode {
            kind: "tool-result".to_string(),
            seq: 0,
            time: 0,
            call_id: call_id.into(),
            parent_call_id: None,
            name: name.clone(),
            args: ToolArgs::from_text(args_raw.clone()),
            call: Some(ToolCallHead { name, args_raw }),
            call_time: Some(0),
            content: vec![ToolContentBlock::text(text)],
            is_error: false,
            error: None,
            meta,
            sub_calls: Vec::new(),
        })
    }
}

/// Parse the call head paired with one immutable Tool block.
pub fn parsed_tool_call(block: &ToolCallBlock) -> Option<(String, Map<String, Value>)> {
    let (name, raw) = match block {
        ToolCallBlock::Running(running) if running.phase == RunningPhase::Preparing => return None,
        ToolCallBlock::Running(running) => (running.name.clone(), running.args_raw.clone()?),
        ToolCallBlock::Result(result) => {
            let call = result.call.as_ref()?;
            (call.name.clone(), call.args_raw.clone())
        }
    };
    let value = serde_json::from_str::<Value>(&raw).ok()?;
    let args = value.as_object()?.clone();
    Some((name, args))
}

/// Read the exact single text block consumed by first-party card derivations.
pub fn single_result_text(block: &ToolResultNode) -> Option<&str> {
    if block.content.len() != 1 {
        return None;
    }
    let only = block.content.first()?;
    (only.kind == "text").then_some(only.text.as_deref())?
}

/// Parse optional JSON without accepting a partial prefix.
pub fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}
