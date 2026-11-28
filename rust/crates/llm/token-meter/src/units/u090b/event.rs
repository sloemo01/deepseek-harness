//! Session-envelope and request-header vocabulary needed by token metering.
//!
//! The Rust migration does not yet have the TypeScript `Session` object's
//! merge-extensible event type hierarchy. This module keeps the durable JSON
//! envelope lossless while exposing the narrow typed operations the meter needs.

use dsh_llm_llm::units::u085a::{
    AssistantStreamRecord, BlockAssembler, ContentBlock, LlmCallConfig, Message, TokenUsage,
    ToolSchema, assemble_assistant_stream, call_config_equals,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub type SessionSeq = u64;
pub type SessionLogOffset = u64;
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Effective config fields materialized from an exact adapter.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpochAdapterDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<bool>,
}

/// Canonical request envelope retained by request/header events.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EpochHeader {
    pub config: LlmCallConfig,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_defaults: Option<EpochAdapterDefaults>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolSchema>>,
}

/// Canonicalize an envelope: drop retired/extraneous fields, empty tools, and
/// adapter defaults that do not materialize either supported scalar.
pub fn canonical_header(header: &EpochHeader) -> EpochHeader {
    EpochHeader {
        config: header.config.clone(),
        adapter_defaults: header.adapter_defaults.filter(|defaults| {
            defaults.reasoning_effort == Some(true) || defaults.max_tokens == Some(true)
        }),
        tools: header
            .tools
            .as_ref()
            .filter(|tools| !tools.is_empty())
            .cloned(),
    }
}

/// Decode and canonicalize one durable header value.
pub fn canonical_header_value(value: &Value) -> Result<EpochHeader, String> {
    let header: EpochHeader = serde_json::from_value(value.clone())
        .map_err(|error| format!("token meter: invalid request header: {error}"))?;
    Ok(canonical_header(&header))
}

fn same_schema(left: &ToolSchema, right: &ToolSchema) -> bool {
    // The TypeScript comparison is canonical JSON text equality. serde_json's
    // preserve_order representation gives the same deterministic comparison for
    // schemas assembled through one native pipeline.
    serde_json::to_string(left).ok() == serde_json::to_string(right).ok()
}

/// Field-wise equality over canonical headers; tool schemas compare in order.
pub fn header_equals(left: &EpochHeader, right: &EpochHeader) -> bool {
    if !call_config_equals(&left.config, &right.config) {
        return false;
    }
    let defaults_equal = match (&left.adapter_defaults, &right.adapter_defaults) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.reasoning_effort == right.reasoning_effort && left.max_tokens == right.max_tokens
        }
        _ => false,
    };
    if !defaults_equal {
        return false;
    }
    let left_tools = left.tools.as_deref().unwrap_or(&[]);
    let right_tools = right.tools.as_deref().unwrap_or(&[]);
    left_tools.len() == right_tools.len()
        && left_tools
            .iter()
            .zip(right_tools)
            .all(|(left, right)| same_schema(left, right))
}

/// Compare optional envelopes so a headerless estimate can track later deltas.
pub fn optional_header_equals(left: Option<&EpochHeader>, right: Option<&EpochHeader>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => header_equals(left, right),
        _ => false,
    }
}

/// Positional surface operation carried outside an event's data payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceOp {
    Append,
    Replace {
        start_seq: SessionSeq,
        end_seq: SessionSeq,
    },
}

impl Serialize for SurfaceOp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Append => serializer.serialize_str("append"),
            Self::Replace { start_seq, end_seq } => serde_json::json!({
                "op": "replace",
                "startSeq": start_seq,
                "endSeq": end_seq,
            })
            .serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceOp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.as_str() == Some("append") {
            return Ok(Self::Append);
        }
        let object = value
            .as_object()
            .ok_or_else(|| serde::de::Error::custom("invalid surfaceOp"))?;
        if object.get("op").and_then(Value::as_str) != Some("replace") {
            return Err(serde::de::Error::custom("invalid surfaceOp"));
        }
        let seq = |key: &str| {
            object
                .get(key)
                .and_then(json_safe_u64)
                .ok_or_else(|| serde::de::Error::custom(format!("invalid surfaceOp {key}")))
        };
        Ok(Self::Replace {
            start_seq: seq("startSeq")?,
            end_seq: seq("endSeq")?,
        })
    }
}

/// Lossless committed session-event envelope consumed by token-meter folds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenMeterEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: SessionSeq,
    pub time: i64,
    #[serde(default)]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
}

impl TokenMeterEvent {
    pub fn new(kind: impl Into<String>, seq: SessionSeq, data: Value) -> Self {
        Self {
            kind: kind.into(),
            seq,
            time: seq as i64,
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }
    }

    pub fn surface(mut self, op: SurfaceOp) -> Self {
        self.surface_op = serde_json::to_value(op).ok();
        self
    }

    pub fn parsed_surface_op(&self) -> Result<Option<SurfaceOp>, String> {
        self.surface_op
            .clone()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| {
                format!(
                    "token surface: event at seq {} carries an invalid surfaceOp: {error}",
                    self.seq
                )
            })
    }
}

pub fn is_surface_eligible_type(kind: &str) -> bool {
    matches!(
        kind,
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

/// Whether an event is both surface-eligible and carrying its required marker.
pub fn is_surface_event(event: &TokenMeterEvent) -> bool {
    is_surface_eligible_type(&event.kind) && event.surface_op.is_some()
}

/// Project one event into the durable model-visible message it derives.
pub fn derive_event_message(event: &TokenMeterEvent) -> Result<Option<Message>, String> {
    let malformed = |error: serde_json::Error| {
        format!(
            "token meter: {} at seq {} carries a malformed message: {error}",
            event.kind, event.seq
        )
    };
    match event.kind.as_str() {
        "user/message" => serde_json::from_value(event.data.clone())
            .map(Some)
            .map_err(malformed),
        "system/message" | "developer/message" | "assistant/message" => {
            let Some(raw) = event.data.get("message").cloned() else {
                return Err(format!(
                    "token meter: {} at seq {} carries a malformed message: missing message",
                    event.kind, event.seq
                ));
            };
            let message: Message = serde_json::from_value(raw).map_err(malformed)?;
            if message.content().is_empty() {
                Ok(None)
            } else {
                Ok(Some(message))
            }
        }
        "tool/result" => {
            let Some(raw) = event.data.get("message").cloned() else {
                return Err(format!(
                    "token meter: tool/result at seq {} carries a malformed message: missing message",
                    event.seq
                ));
            };
            serde_json::from_value(raw).map(Some).map_err(malformed)
        }
        _ => Ok(None),
    }
}

fn compact_record_type(record: &Value) -> Option<&str> {
    record.get("type").and_then(Value::as_str)
}

/// Return the last raw chunk of a never-packed compact-stream type.
pub fn last_stream_chunk_value<'a>(stream: &'a [Value], chunk_type: &str) -> Option<&'a Value> {
    stream.iter().rev().find_map(|record| {
        if compact_record_type(record) != Some("chunk") {
            return None;
        }
        let chunk = record.get("chunk")?;
        (chunk.get("type").and_then(Value::as_str) == Some(chunk_type)).then_some(chunk)
    })
}

/// Extract the final usage sample embedded in a compact assistant stream.
pub fn stream_usage_value(stream: &[Value]) -> Option<Value> {
    last_stream_chunk_value(stream, "usage")?
        .get("usage")
        .cloned()
}

/// Validate and assemble the content blocks of one compact assistant stream.
pub fn assemble_stream_blocks(stream: &[Value]) -> Result<Vec<ContentBlock>, String> {
    for record in stream {
        match compact_record_type(record) {
            Some("chunk" | "text-chunks" | "reasoning-chunks" | "tool-call-chunks") => {}
            other => {
                let rendered = other.map_or_else(
                    || "undefined".to_owned(),
                    |kind| serde_json::to_string(kind).unwrap_or_else(|_| "undefined".into()),
                );
                return Err(format!(
                    "unreachable variant in assembleAssistantStream: {rendered}"
                ));
            }
        }
    }
    let records: Vec<AssistantStreamRecord> = serde_json::from_value(Value::Array(stream.to_vec()))
        .map_err(|error| format!("invalid assistant stream: {error}"))?;
    let mut assembler = BlockAssembler::new();
    assemble_assistant_stream(&records, &mut assembler);
    assembler.try_blocks()
}

fn data_stream(data: &Value) -> Option<Vec<Value>> {
    data.get("stream")?.as_array().cloned()
}

/// Extract a usage sample from assistant/message or assistant/attempt data.
///
/// An explicitly present assistant/message `usage` field wins over the stream;
/// otherwise the last embedded usage chunk is the sample.
pub fn usage_of_event(event: &TokenMeterEvent) -> Option<Value> {
    if event.kind == "assistant/message"
        && let Some(object) = event.data.as_object()
        && let Some(usage) = object.get("usage")
        && !usage.is_null()
    {
        return Some(usage.clone());
    }
    if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
        return None;
    }
    data_stream(&event.data).and_then(|stream| stream_usage_value(&stream))
}

/// Decode the integer-valued provider usage shape used by the native runtime.
/// JSON integral spellings such as `1.0` are the same JavaScript number as `1`;
/// unknown provider-specific fields remain only in the original raw value.
pub fn parse_token_usage_value(value: &Value) -> Option<TokenUsage> {
    let object = value.as_object()?;
    let required = |key: &str| object.get(key).and_then(json_safe_u64);
    let optional = |key: &str| match object.get(key) {
        None => Some(None),
        Some(value) => json_safe_u64(value).map(Some),
    };
    Some(TokenUsage {
        input_tokens: required("inputTokens")?,
        output_tokens: required("outputTokens")?,
        total_tokens: optional("totalTokens")?,
        cache_read_tokens: optional("cacheReadTokens")?,
        cache_write_tokens: optional("cacheWriteTokens")?,
        reasoning_tokens: optional("reasoningTokens")?,
    })
}

/// Format a JavaScript number the way template interpolation renders the
/// integer and simple fractional values used by lifecycle diagnostics.
pub fn format_js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        format!("{value:.0}")
    } else {
        let mut rendered = format!("{value}");
        if rendered == "-0" {
            rendered = "0".into();
        }
        rendered
    }
}

pub fn numeric_field(data: &Value, key: &str) -> Option<f64> {
    data.get(key).and_then(Value::as_f64)
}

/// Interpret a JSON number with JavaScript's safe-nonnegative-integer semantics.
/// In particular, the JSON spellings `1` and `1.0` denote the same JS number.
pub fn json_safe_u64(value: &Value) -> Option<u64> {
    if let Some(number) = value.as_u64() {
        return (number <= MAX_SAFE_INTEGER).then_some(number);
    }
    let number = value.as_f64()?;
    if number.is_finite()
        && number.fract() == 0.0
        && number >= 0.0
        && number <= MAX_SAFE_INTEGER as f64
    {
        Some(number as u64)
    } else {
        None
    }
}

pub fn u64_field(data: &Value, key: &str) -> Option<u64> {
    data.get(key).and_then(json_safe_u64)
}
