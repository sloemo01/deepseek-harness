//! Bounded newline-delimited JSON projection for the one-shot runner.
//!
//! The projection is deliberately derived only from committed session events.
//! Live assistant frames may be retried or discarded, so they never appear in
//! the machine-readable stdout contract.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::{Map, Value, json};

/// Default per-string and per-key cap applied to bounded projected payloads.
pub const MAX_STRING_BYTES: usize = 8 * 1024;
/// Default cap on one serialized event, newline included.
pub const MAX_EVENT_BYTES: usize = 32 * 1024;
/// Maximum object/array nesting retained before the tail is cut.
pub const MAX_DEPTH: usize = 64;

const LINE_TERMINATOR_BYTES: usize = 1;

/// Truncate one UTF-8 string to `max_bytes` without splitting a character.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn bound_string(text: &str, max_bytes: usize, truncated: &mut bool) -> String {
    if text.len() <= max_bytes {
        text.to_owned()
    } else {
        *truncated = true;
        truncate_utf8(text, max_bytes)
    }
}

fn bound_value(value: &Value, max_bytes: usize, truncated: &mut bool, depth: usize) -> Value {
    match value {
        Value::String(text) => Value::String(bound_string(text, max_bytes, truncated)),
        Value::Array(items) => {
            if depth >= MAX_DEPTH {
                *truncated = true;
                return Value::String("[truncated: depth]".to_owned());
            }
            Value::Array(
                items
                    .iter()
                    .map(|item| bound_value(item, max_bytes, truncated, depth + 1))
                    .collect(),
            )
        }
        Value::Object(object) => {
            if depth >= MAX_DEPTH {
                *truncated = true;
                return Value::String("[truncated: depth]".to_owned());
            }
            let mut bounded = Map::new();
            for (key, item) in object {
                let key = bound_string(key, max_bytes, truncated);
                // Matching the JavaScript object contract, a pathological key
                // collision after truncation is last-wins.
                bounded.insert(key, bound_value(item, max_bytes, truncated, depth + 1));
            }
            Value::Object(bounded)
        }
        scalar => scalar.clone(),
    }
}

/// Bound every string and object key in `event`, flagging the copy when any
/// value was cut.
pub fn bound_json_event(event: &Value, max_string_bytes: usize) -> Value {
    let mut truncated = false;
    let mut bounded = bound_value(event, max_string_bytes, &mut truncated, 0);
    if truncated {
        if let Value::Object(object) = &mut bounded {
            object.insert("truncated".to_owned(), Value::Bool(true));
        }
    }
    bounded
}

fn scalar_copy(object: &Map<String, Value>) -> Map<String, Value> {
    let mut scalars = Map::new();
    for (key, value) in object {
        if !value.is_object() && !value.is_array() {
            scalars.insert(key.clone(), value.clone());
        }
    }
    scalars
}

/// Serialize one event under the per-string and complete-line byte limits.
///
/// The newline byte is reserved here because every NDJSON writer appends it.
/// If scalar fields alone exceed the line limit the emergency form contains
/// only `type` and `truncated`, matching the TypeScript stream contract.
pub fn bound_json_line_with_event_limit(
    event: &Value,
    max_string_bytes: usize,
    max_event_bytes: usize,
) -> String {
    let limit = max_event_bytes.saturating_sub(LINE_TERMINATOR_BYTES);
    let bounded = bound_json_event(event, max_string_bytes);
    let line = bounded.to_string();
    if line.len() <= limit {
        return line;
    }

    if let Value::Object(object) = &bounded {
        let scalars = scalar_copy(object);
        let scalar_line = Value::Object(scalars.clone()).to_string();
        if scalar_line.len() <= limit {
            return scalar_line;
        }
        let event_type = object
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("event");
        let mut emergency = Map::new();
        emergency.insert("type".to_owned(), Value::String(event_type.to_owned()));
        emergency.insert("truncated".to_owned(), Value::Bool(true));
        let emergency_line = Value::Object(emergency).to_string();
        if emergency_line.len() <= limit {
            return emergency_line;
        }
    }

    // Impossible for the documented limits, but finite custom limits are part
    // of the public helper. Return valid JSON even then.
    let fallback = json!({"type":"event","truncated":true}).to_string();
    truncate_utf8(&fallback, limit)
}

/// Serialize one projected payload with the production limits.
pub fn bound_json_line(event: &Value) -> String {
    bound_json_line_with_event_limit(event, MAX_STRING_BYTES, MAX_EVENT_BYTES)
}

/// Usage counters carried by a step. Unknown optional provider fields remain
/// absent unless at least one contributing attempt supplied them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

impl UsageTotals {
    /// Read the snake/camel spellings used by durable provider streams.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let number = |names: &[&str]| -> Option<u64> {
            names
                .iter()
                .find_map(|name| object.get(*name).and_then(Value::as_u64))
        };
        let input = number(&["inputTokens", "input_tokens"])?;
        let output = number(&["outputTokens", "output_tokens"])?;
        Some(Self {
            input_tokens: input,
            output_tokens: output,
            total_tokens: number(&["totalTokens", "total_tokens"]),
            cache_read_tokens: number(&["cacheReadTokens", "cache_read_tokens"]),
            cache_write_tokens: number(&["cacheWriteTokens", "cache_write_tokens"]),
            reasoning_tokens: number(&["reasoningTokens", "reasoning_tokens"]),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("inputTokens".into(), self.input_tokens.into());
        object.insert("outputTokens".into(), self.output_tokens.into());
        if let Some(value) = self.total_tokens {
            object.insert("totalTokens".into(), value.into());
        }
        if let Some(value) = self.cache_read_tokens {
            object.insert("cacheReadTokens".into(), value.into());
        }
        if let Some(value) = self.cache_write_tokens {
            object.insert("cacheWriteTokens".into(), value.into());
        }
        if let Some(value) = self.reasoning_tokens {
            object.insert("reasoningTokens".into(), value.into());
        }
        Value::Object(object)
    }

    fn add(&mut self, next: &Self) {
        self.input_tokens += next.input_tokens;
        self.output_tokens += next.output_tokens;
        self.total_tokens = match (self.total_tokens, next.total_tokens) {
            (Some(left), Some(right)) => Some(left + right),
            _ => None,
        };
        self.cache_read_tokens = match (self.cache_read_tokens, next.cache_read_tokens) {
            (Some(left), Some(right)) => Some(left + right),
            _ => None,
        };
        self.cache_write_tokens = match (self.cache_write_tokens, next.cache_write_tokens) {
            (Some(left), Some(right)) => Some(left + right),
            _ => None,
        };
        self.reasoning_tokens = match (self.reasoning_tokens, next.reasoning_tokens) {
            (Some(left), Some(right)) => Some(left + right),
            _ => None,
        };
    }
}

#[derive(Clone, Debug, Default)]
struct StepUsage {
    usage: Option<UsageTotals>,
    complete: bool,
}

impl StepUsage {
    fn fresh() -> Self {
        Self {
            usage: None,
            complete: true,
        }
    }

    fn add(&mut self, usage: Option<UsageTotals>) {
        match usage {
            None => self.complete = false,
            Some(next) => match &mut self.usage {
                Some(total) => total.add(&next),
                None => self.usage = Some(next),
            },
        }
    }
}

/// Parse a tool argument JSON string. Malformed durable input remains visible
/// as a string rather than dropping the tool call.
pub fn parse_tool_arguments(arguments: &str) -> Value {
    dsh_prelude::serde_json::from_str(arguments)
        .unwrap_or_else(|_| Value::String(arguments.to_owned()))
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    block.get("text").and_then(Value::as_str)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(""),
        other => other.to_string(),
    }
}

fn stream_usage(stream: &Value) -> Option<UsageTotals> {
    stream
        .get("usage")
        .and_then(UsageTotals::from_json)
        .or_else(|| UsageTotals::from_json(stream))
}

/// Pure, ordered session-event projector. The integration layer feeds durable
/// events in session order and owns the actual subscription/disposer.
pub struct JsonRunProjection {
    pub session_id: String,
    pub cwd: String,
    pub max_string_bytes: usize,
    lines: Vec<String>,
    step_usage: StepUsage,
    disposed: bool,
}

impl JsonRunProjection {
    /// Create a projection and capture its opening `session` record. This
    /// record must be emitted before task submission, as in the TypeScript
    /// implementation.
    pub fn new(session_id: impl Into<String>, cwd: impl Into<String>) -> Self {
        let session_id = session_id.into();
        let mut this = Self {
            session_id: session_id.clone(),
            cwd: cwd.into(),
            max_string_bytes: MAX_STRING_BYTES,
            lines: Vec::new(),
            step_usage: StepUsage::fresh(),
            disposed: false,
        };
        let cwd = this.cwd.clone();
        this.write(json!({"type":"session","sessionId":session_id,"cwd":cwd}));
        this
    }

    pub fn with_max_string_bytes(mut self, max_string_bytes: usize) -> Self {
        self.max_string_bytes = max_string_bytes;
        self
    }

    fn write(&mut self, event: Value) {
        let line = bound_json_line_with_event_limit(&event, self.max_string_bytes, MAX_EVENT_BYTES);
        self.lines.push(format!("{line}\n"));
    }

    /// Consume one durable session event. Events belonging to another session
    /// are ignored by the caller-facing subscription in the original design;
    /// this pure projector assumes the integration layer has already filtered.
    pub fn apply_event(&mut self, event: &Value) {
        if self.disposed {
            return;
        }
        let Some(event_type) = event.get("type").and_then(Value::as_str) else {
            return;
        };
        let data = event.get("data").cloned().unwrap_or(Value::Null);
        match event_type {
            "turn/start" => self.write(json!({
                "type":"status","phase":"turn_start","turn":data.get("turn").cloned().unwrap_or(Value::Null)
            })),
            "step/start" => self.write(json!({
                "type":"status","phase":"step_start","turn":data.get("turn").cloned().unwrap_or(Value::Null),
                "step":data.get("step").cloned().unwrap_or(Value::Null)
            })),
            "assistant/attempt" => {
                let usage = data.get("stream").and_then(stream_usage);
                self.step_usage.add(usage);
            }
            "assistant/message" => {
                let usage = data
                    .get("usage")
                    .and_then(UsageTotals::from_json)
                    .or_else(|| data.get("stream").and_then(stream_usage));
                self.step_usage.add(usage);
                if let Some(blocks) = data
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_array)
                {
                    for block in blocks {
                        match block.get("type").and_then(Value::as_str) {
                            Some("reasoning") => {
                                if let Some(text) = block.get("text").and_then(Value::as_str) {
                                    self.write(json!({"type":"thinking","text":text}));
                                }
                            }
                            Some("text") => {
                                if let Some(text) = block.get("text").and_then(Value::as_str) {
                                    self.write(json!({"type":"text","text":text}));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "step/end" => {
                let usage = std::mem::replace(&mut self.step_usage, StepUsage::fresh());
                let mut event = Map::new();
                event.insert("type".into(), "status".into());
                event.insert("phase".into(), "step_end".into());
                event.insert("turn".into(), data.get("turn").cloned().unwrap_or(Value::Null));
                event.insert("step".into(), data.get("step").cloned().unwrap_or(Value::Null));
                if usage.complete {
                    if let Some(total) = usage.usage {
                        event.insert("usage".into(), total.to_json());
                    }
                }
                self.write(Value::Object(event));
            }
            "turn/end" => self.write(json!({
                "type":"status","phase":"turn_end","turn":data.get("turn").cloned().unwrap_or(Value::Null),
                "reason":data.get("reason").cloned().unwrap_or(Value::Null)
            })),
            "tool/call" => {
                let arguments = data.get("arguments").and_then(Value::as_str).unwrap_or("");
                self.write(json!({
                    "type":"tool_call",
                    "callId":data.get("callId").cloned().unwrap_or(Value::Null),
                    "tool":data.get("name").cloned().unwrap_or(Value::Null),
                    "input":parse_tool_arguments(arguments),
                }));
            }
            "tool/result" => {
                if event.get("surfaceOp").and_then(Value::as_str) != Some("append") {
                    return;
                }
                let message = data.get("message").cloned().unwrap_or(Value::Null);
                let status = if message.get("isError").and_then(Value::as_bool) == Some(true) {
                    "error"
                } else {
                    "completed"
                };
                let result = result_text(message.get("content").unwrap_or(&Value::Null));
                let mut object = Map::new();
                object.insert("type".into(), "tool_result".into());
                object.insert(
                    "callId".into(),
                    message.get("toolCallId").cloned().unwrap_or(Value::Null),
                );
                object.insert("status".into(), status.into());
                object.insert("result".into(), result.into());
                if let Some(error) = data.get("error") {
                    object.insert("error".into(), error.clone());
                }
                self.write(Value::Object(object));
            }
            _ => {}
        }
    }

    /// Write the lossless terminal answer. Unlike intermediate records this
    /// line is intentionally not bounded: it is the caller's result.
    pub fn finish(&mut self, text: &str, reason: Option<&Value>) {
        if self.disposed {
            return;
        }
        let reason = reason.cloned().unwrap_or(Value::Null);
        self.lines.push(
            json!({"type":"final","sessionId":self.session_id,"reason":reason,"text":text})
                .to_string()
                + "\n",
        );
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }

    /// Drain exactly the bytes written so far, in order.
    pub fn drain_output(&mut self) -> String {
        std::mem::take(&mut self.lines).concat()
    }

    /// Inspect buffered bytes without consuming them; useful to integrations
    /// that copy into a process stream incrementally.
    pub fn buffered_output(&self) -> String {
        self.lines.concat()
    }
}

/// Aggregate the last assistant text and terminal reason since `first_seq`.
/// Input is already the durable event suffix for the owned interval.
pub fn summarize_events(events: &[Value]) -> (String, Option<Value>) {
    let mut started = false;
    let mut text = String::new();
    let mut reason = None;
    for event in events {
        match event.get("type").and_then(Value::as_str) {
            Some("turn/start") => {
                started = true;
                reason = None;
            }
            Some("assistant/message") if started => {
                let joined = event
                    .get("data")
                    .and_then(|data| data.get("message"))
                    .and_then(|message| message.get("content"))
                    .map(result_text)
                    .unwrap_or_default();
                if !joined.is_empty() {
                    text = joined;
                }
            }
            Some("turn/end") if started => {
                reason = event
                    .get("data")
                    .and_then(|data| data.get("reason"))
                    .cloned();
            }
            _ => {}
        }
    }
    (text, reason)
}

/// A stable projection of built-in preset localization keys.
pub fn sorted_keys(map: &BTreeMap<String, String>) -> Vec<String> {
    map.keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_truncation_never_splits_a_character() {
        assert_eq!(truncate_utf8("aé🙂", 2), "a");
        assert_eq!(truncate_utf8("aé🙂", 3), "aé");
    }

    #[test]
    fn long_strings_are_flagged() {
        let line = bound_json_line_with_event_limit(
            &json!({"type":"text","text":"x".repeat(100)}),
            4,
            32 * 1024,
        );
        assert!(line.contains("truncated"));
        assert!(line.contains("xxxx"));
    }

    #[test]
    fn malformed_tool_input_stays_visible() {
        assert_eq!(parse_tool_arguments("{bad"), Value::String("{bad}".into()));
    }
}
