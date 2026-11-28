//! Session-stream decoding shared by the Trajectory definitions.
//!
//! These helpers stay at the durable/wire boundary: they validate only the
//! fields the state machines read and otherwise preserve payloads as JSON.

use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::event_projection::{
    AssistantBlock, ContentBlock, StreamChunk as FacadeStreamChunk,
    is_token_delta as facade_is_token_delta, to_assistant_block,
};

use super::contract::{js_string, json_number, json_str};

/// Provider token usage retained in exact event vocabulary.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct UsageValue {
    /// Input tokens.
    pub input_tokens: f64,
    /// Output tokens.
    pub output_tokens: f64,
    /// Input cache-read tokens.
    pub cache_read_tokens: Option<f64>,
    /// Input cache-write tokens.
    pub cache_write_tokens: Option<f64>,
    /// Reasoning tokens.
    pub reasoning_tokens: Option<f64>,
}

impl UsageValue {
    /// Parse the statically validated usage object carried by stream events.
    pub fn from_json(value: &JsonValue) -> Option<Self> {
        if !value.is_object() {
            return None;
        }
        Some(Self {
            input_tokens: json_number(value, "inputTokens")?,
            output_tokens: json_number(value, "outputTokens")?,
            cache_read_tokens: json_number(value, "cacheReadTokens"),
            cache_write_tokens: json_number(value, "cacheWriteTokens"),
            reasoning_tokens: json_number(value, "reasoningTokens"),
        })
    }

    /// Sum two usage reports, preserving optional dimensions only when either side carries them.
    pub fn add(current: Option<Self>, next: Self) -> Self {
        let Some(current) = current else {
            return next;
        };
        Self {
            input_tokens: current.input_tokens + next.input_tokens,
            output_tokens: current.output_tokens + next.output_tokens,
            cache_read_tokens: match (current.cache_read_tokens, next.cache_read_tokens) {
                (None, None) => None,
                (left, right) => Some(left.unwrap_or(0.0) + right.unwrap_or(0.0)),
            },
            cache_write_tokens: match (current.cache_write_tokens, next.cache_write_tokens) {
                (None, None) => None,
                (left, right) => Some(left.unwrap_or(0.0) + right.unwrap_or(0.0)),
            },
            reasoning_tokens: match (current.reasoning_tokens, next.reasoning_tokens) {
                (None, None) => None,
                (left, right) => Some(left.unwrap_or(0.0) + right.unwrap_or(0.0)),
            },
        }
    }

    /// Convert back to the JSON vocabulary used by request views.
    pub fn to_json(&self) -> JsonValue {
        let mut object = dsh_prelude::serde_json::Map::new();
        object.insert("inputTokens".to_string(), self.input_tokens.into());
        object.insert("outputTokens".to_string(), self.output_tokens.into());
        if let Some(value) = self.cache_read_tokens {
            object.insert("cacheReadTokens".to_string(), value.into());
        }
        if let Some(value) = self.cache_write_tokens {
            object.insert("cacheWriteTokens".to_string(), value.into());
        }
        if let Some(value) = self.reasoning_tokens {
            object.insert("reasoningTokens".to_string(), value.into());
        }
        JsonValue::Object(object)
    }
}

/// One typed stream chunk, with unclassified future chunks kept as JSON.
#[derive(Clone, PartialEq, Debug)]
pub enum StreamChunk {
    /// Start one indexed block.
    BlockStart {
        /// Block index.
        index: usize,
        /// Wire block type.
        block_type: String,
    },
    /// Visible text delta.
    TextDelta {
        /// Block index.
        index: usize,
        /// Delta text.
        text: String,
    },
    /// Reasoning delta.
    ReasoningDelta {
        /// Block index.
        index: usize,
        /// Delta text.
        text: String,
    },
    /// Tool-call delta.
    ToolCallDelta {
        /// Block index.
        index: usize,
        /// Tool-call id converted with JavaScript `String` semantics.
        id: String,
        /// Tool name when this delta carries it.
        name: Option<String>,
        /// Argument fragment.
        arguments_delta: String,
    },
    /// End one indexed block.
    BlockEnd {
        /// Block index.
        index: usize,
        /// Final block JSON.
        block: JsonValue,
    },
    /// Usage report.
    Usage {
        /// Usage value.
        usage: UsageValue,
    },
    /// Stream finish or any later merge-extensible chunk.
    Other(JsonValue),
}

fn json_usize(value: &JsonValue, key: &str) -> usize {
    json_number(value, key).unwrap_or(0.0).max(0.0) as usize
}

/// Parse one stream chunk from its wire JSON representation.
pub fn stream_chunk_from_json(value: &JsonValue) -> StreamChunk {
    let Some(chunk_type) = json_str(value, "type") else {
        return StreamChunk::Other(value.clone());
    };
    match chunk_type {
        "block-start" => StreamChunk::BlockStart {
            index: json_usize(value, "index"),
            block_type: json_str(value, "blockType").unwrap_or("").to_string(),
        },
        "text-delta" => StreamChunk::TextDelta {
            index: json_usize(value, "index"),
            text: json_str(value, "text").unwrap_or("").to_string(),
        },
        "reasoning-delta" => StreamChunk::ReasoningDelta {
            index: json_usize(value, "index"),
            text: json_str(value, "text").unwrap_or("").to_string(),
        },
        "tool-call-delta" => StreamChunk::ToolCallDelta {
            index: json_usize(value, "index"),
            id: value.get("id").map(js_string).unwrap_or_default(),
            name: json_str(value, "name").map(str::to_string),
            arguments_delta: json_str(value, "argumentsDelta").unwrap_or("").to_string(),
        },
        "block-end" => StreamChunk::BlockEnd {
            index: json_usize(value, "index"),
            block: value.get("block").cloned().unwrap_or(JsonValue::Null),
        },
        "usage" => value
            .get("usage")
            .and_then(UsageValue::from_json)
            .map(|usage| StreamChunk::Usage { usage })
            .unwrap_or_else(|| StreamChunk::Other(value.clone())),
        _ => StreamChunk::Other(value.clone()),
    }
}

/// Convert a finalized content-block JSON value to the shared projection block.
pub fn content_block_from_json(value: &JsonValue) -> ContentBlock {
    match json_str(value, "type") {
        Some("text") => ContentBlock::Text {
            text: json_str(value, "text").unwrap_or("").to_string(),
        },
        Some("reasoning") => ContentBlock::Reasoning {
            text: json_str(value, "text").unwrap_or("").to_string(),
        },
        Some("image") => ContentBlock::Image {
            attachment: value.get("attachment").cloned().unwrap_or(JsonValue::Null),
        },
        Some("tool-call") => ContentBlock::ToolCall {
            id: value.get("id").cloned().unwrap_or(JsonValue::Null),
            name: json_str(value, "name").unwrap_or("").to_string(),
            arguments: json_str(value, "arguments").unwrap_or("").to_string(),
        },
        _ => ContentBlock::Other(value.clone()),
    }
}

/// Convert one finalized assistant block.
pub fn assistant_block_from_json(value: &JsonValue) -> AssistantBlock {
    to_assistant_block(&content_block_from_json(value))
}

/// Convert finalized assistant content preserving source order.
pub fn assistant_blocks_from_json(content: &[JsonValue]) -> Vec<AssistantBlock> {
    content.iter().map(assistant_block_from_json).collect()
}

/// Whether a parsed stream chunk carries visible model output for timing.
pub fn is_token_delta(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } | StreamChunk::ReasoningDelta { text, .. } => {
            !text.is_empty()
        }
        StreamChunk::ToolCallDelta {
            arguments_delta,
            name,
            ..
        } => !arguments_delta.is_empty() || name.is_some(),
        _ => false,
    }
}

fn raw_chunk_is_token_delta(chunk: &JsonValue) -> bool {
    match json_str(chunk, "type") {
        Some("text-delta") | Some("reasoning-delta") => {
            json_str(chunk, "text").is_some_and(|text| !text.is_empty())
        }
        Some("tool-call-delta") => {
            json_str(chunk, "argumentsDelta").is_some_and(|text| !text.is_empty())
                || chunk.get("name").is_some_and(|name| !name.is_null())
        }
        _ => false,
    }
}

fn packed_first_token_time(
    members: &[JsonValue],
    dt: &[JsonValue],
    time0: f64,
    name_bearing_tool_run: bool,
) -> Option<f64> {
    if name_bearing_tool_run {
        return Some(time0);
    }
    let mut time = time0;
    for (index, member) in members.iter().enumerate() {
        if index > 0 {
            time += dt.get(index - 1).and_then(JsonValue::as_f64).unwrap_or(0.0);
        }
        if member.as_str().is_some_and(|text| !text.is_empty()) {
            return Some(time);
        }
    }
    None
}

/// Time of the first token in one compact assistant stream, exactly matching
/// `assistantStreamFirstTokenTime` without materializing the stream.
pub fn assistant_stream_first_token_time(stream: &JsonValue) -> Option<f64> {
    let records = stream.as_array()?;
    for record in records {
        let time = match json_str(record, "type") {
            Some("chunk") => {
                let chunk = record.get("chunk").unwrap_or(&JsonValue::Null);
                if raw_chunk_is_token_delta(chunk) {
                    json_number(record, "time")
                } else {
                    None
                }
            }
            Some("text-chunks") | Some("reasoning-chunks") => packed_first_token_time(
                record
                    .get("texts")
                    .and_then(JsonValue::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                record
                    .get("dt")
                    .and_then(JsonValue::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                json_number(record, "time0").unwrap_or(0.0),
                false,
            ),
            Some("tool-call-chunks") => packed_first_token_time(
                record
                    .get("args")
                    .and_then(JsonValue::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                record
                    .get("dt")
                    .and_then(JsonValue::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                json_number(record, "time0").unwrap_or(0.0),
                record.get("name").is_some_and(|name| !name.is_null()),
            ),
            _ => None,
        };
        if time.is_some() {
            return time;
        }
    }
    None
}

/// Convert one parsed stream chunk to the narrow facade form used by the
/// shared projection helper. Only used where behavior is already commonized.
pub fn facade_chunk(chunk: &StreamChunk) -> FacadeStreamChunk {
    match chunk {
        StreamChunk::TextDelta { text, .. } => FacadeStreamChunk::TextDelta { text: text.clone() },
        StreamChunk::ReasoningDelta { text, .. } => {
            FacadeStreamChunk::ReasoningDelta { text: text.clone() }
        }
        StreamChunk::ToolCallDelta {
            arguments_delta,
            name,
            ..
        } => FacadeStreamChunk::ToolCallDelta {
            arguments_delta: arguments_delta.clone(),
            name: name.clone(),
        },
        _ => FacadeStreamChunk::Other,
    }
}

/// Shared-helper parity check used by tests.
pub fn is_token_delta_shared(chunk: &StreamChunk) -> bool {
    facade_is_token_delta(&facade_chunk(chunk))
}
