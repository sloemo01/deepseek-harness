//! Published performance model types shared by the statistics fold, totals,
//! aggregation, and snapshot builder. Mirrors `stats-contract.ts` plus the
//! LLM message/stream fragments the fold reads.

use dsh_prelude::serde_json::{self, Value};
use serde::{Deserialize, Serialize};

/// Token usage counts one assistant message reported.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsUsage {
    #[serde(
        rename = "inputTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub input_tokens: Option<f64>,
    #[serde(
        rename = "outputTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub output_tokens: Option<f64>,
    #[serde(
        rename = "cacheReadTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_read_tokens: Option<f64>,
    #[serde(
        rename = "cacheWriteTokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_write_tokens: Option<f64>,
}

/// Immutable bytes and intrinsic display metadata owned by the attachment service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageAttachmentRef {
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    #[serde(rename = "mediaType")]
    pub media_type: String,
    pub bytes: f64,
    pub width: f64,
    pub height: f64,
}

/// One content block of a conversation message. Merge-extensible in the
/// source; unknown block kinds survive as raw JSON so the fold can ignore them.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentBlock {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Image {
        attachment: ImageAttachmentRef,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
    },
    Unknown(Value),
}

impl ContentBlock {
    /// Block type discriminator as carried on the wire.
    pub fn block_type(&self) -> &str {
        match self {
            ContentBlock::Text { .. } => "text",
            ContentBlock::Reasoning { .. } => "reasoning",
            ContentBlock::Image { .. } => "image",
            ContentBlock::ToolCall { .. } => "tool-call",
            ContentBlock::Unknown(value) => value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        }
    }
}

impl Serialize for ContentBlock {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            ContentBlock::Text { text } => {
                serde_json::json!({ "type": "text", "text": text }).serialize(serializer)
            }
            ContentBlock::Reasoning { text } => {
                serde_json::json!({ "type": "reasoning", "text": text }).serialize(serializer)
            }
            ContentBlock::Image { attachment } => {
                serde_json::json!({ "type": "image", "attachment": attachment })
                    .serialize(serializer)
            }
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => serde_json::json!({
                "type": "tool-call",
                "id": id,
                "name": name,
                "arguments": arguments,
            })
            .serialize(serializer),
            ContentBlock::Unknown(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let block = match kind {
            "text" => ContentBlock::Text {
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            "reasoning" => ContentBlock::Reasoning {
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            "image" => match value.get("attachment").cloned() {
                Some(raw) => match serde_json::from_value::<ImageAttachmentRef>(raw) {
                    Ok(attachment) => ContentBlock::Image { attachment },
                    Err(_) => ContentBlock::Unknown(value),
                },
                None => ContentBlock::Unknown(value),
            },
            "tool-call" => ContentBlock::ToolCall {
                id: value
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                arguments: value.get("arguments").cloned().unwrap_or(Value::Null),
            },
            _ => ContentBlock::Unknown(value),
        };
        Ok(block)
    }
}

/// Extract and join only text blocks in content order.
/// `separator` defaults to an empty string; `trim` trims each block and omits
/// blocks left empty, so they add no separator.
pub fn extract_text_content(
    content: &[ContentBlock],
    separator: Option<&str>,
    trim: bool,
) -> String {
    let mut texts: Vec<String> = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    if trim {
        texts = texts
            .iter()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .collect();
    }
    texts.join(separator.unwrap_or(""))
}

/// One model-stream chunk, as embedded in live chunk events and compact streams.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamChunk {
    BlockStart {
        index: i64,
        block_type: String,
    },
    TextDelta {
        index: i64,
        text: String,
    },
    ReasoningDelta {
        index: i64,
        text: String,
    },
    ToolCallDelta {
        index: i64,
        id: String,
        name: Option<String>,
        arguments_delta: String,
    },
    BlockEnd {
        index: i64,
        block: Box<ContentBlock>,
    },
    Usage {
        usage: StatsUsage,
    },
    Finish {
        reason: Value,
    },
    Unknown(Value),
}

/// Whether one chunk carries the model's first output token for latency measurement.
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

impl Serialize for StreamChunk {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            StreamChunk::BlockStart { index, block_type } => serde_json::json!({
                "type": "block-start", "index": index, "blockType": block_type,
            }),
            StreamChunk::TextDelta { index, text } => serde_json::json!({
                "type": "text-delta", "index": index, "text": text,
            }),
            StreamChunk::ReasoningDelta { index, text } => serde_json::json!({
                "type": "reasoning-delta", "index": index, "text": text,
            }),
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let mut object = serde_json::json!({
                    "type": "tool-call-delta",
                    "index": index,
                    "id": id,
                    "argumentsDelta": arguments_delta,
                });
                if let Some(name) = name {
                    object["name"] = Value::String(name.clone());
                }
                object
            }
            StreamChunk::BlockEnd { index, block } => serde_json::json!({
                "type": "block-end", "index": index, "block": block,
            }),
            StreamChunk::Usage { usage } => serde_json::json!({
                "type": "usage", "usage": usage,
            }),
            StreamChunk::Finish { reason } => serde_json::json!({
                "type": "finish", "reason": reason,
            }),
            StreamChunk::Unknown(value) => value.clone(),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StreamChunk {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(stream_chunk_from_value(value))
    }
}

/// Lossy-tolerant chunk parse shared by live chunks and compact stream records.
pub fn stream_chunk_from_value(value: Value) -> StreamChunk {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let index = value.get("index").and_then(Value::as_i64).unwrap_or(0);
    match kind {
        "block-start" => StreamChunk::BlockStart {
            index,
            block_type: value
                .get("blockType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        "text-delta" => StreamChunk::TextDelta {
            index,
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        "reasoning-delta" => StreamChunk::ReasoningDelta {
            index,
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        "tool-call-delta" => StreamChunk::ToolCallDelta {
            index,
            id: value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            name: value
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string),
            arguments_delta: value
                .get("argumentsDelta")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        "block-end" => {
            let block = match value.get("block").cloned() {
                Some(raw) => serde_json::from_value::<ContentBlock>(raw)
                    .unwrap_or(ContentBlock::Unknown(Value::Null)),
                None => ContentBlock::Unknown(Value::Null),
            };
            StreamChunk::BlockEnd {
                index,
                block: Box::new(block),
            }
        }
        "usage" => {
            let usage = value
                .get("usage")
                .cloned()
                .and_then(|raw| serde_json::from_value::<StatsUsage>(raw).ok())
                .unwrap_or_default();
            StreamChunk::Usage { usage }
        }
        "finish" => StreamChunk::Finish {
            reason: value.get("reason").cloned().unwrap_or(Value::Null),
        },
        _ => StreamChunk::Unknown(value),
    }
}

/// Lossless compact record embedded in durable Assistant attempt events.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantStreamRecord {
    TextChunks {
        time0: f64,
        index: i64,
        dt: Vec<f64>,
        texts: Vec<String>,
    },
    ReasoningChunks {
        time0: f64,
        index: i64,
        dt: Vec<f64>,
        texts: Vec<String>,
    },
    ToolCallChunks {
        time0: f64,
        index: i64,
        dt: Vec<f64>,
        id: String,
        name: Option<String>,
        args: Vec<String>,
    },
    Chunk {
        time: f64,
        chunk: StreamChunk,
    },
}

/// One packed delta run: every compact record except a raw `chunk`.
impl AssistantStreamRecord {
    fn run_parts(&self) -> Option<(f64, &[f64], &[String], bool)> {
        match self {
            AssistantStreamRecord::TextChunks {
                time0, dt, texts, ..
            }
            | AssistantStreamRecord::ReasoningChunks {
                time0, dt, texts, ..
            } => Some((*time0, dt, texts, false)),
            AssistantStreamRecord::ToolCallChunks {
                time0,
                dt,
                args,
                name,
                ..
            } => Some((*time0, dt, args, name.is_some())),
            AssistantStreamRecord::Chunk { .. } => None,
        }
    }
}

/// Time of the first member of one packed run that the token-delta rule accepts.
fn run_first_token_time(record: &AssistantStreamRecord) -> Option<f64> {
    let (time0, dt, fragments, name_bearing) = record.run_parts()?;
    if name_bearing {
        return Some(time0);
    }
    let mut time = time0;
    for (index, fragment) in fragments.iter().enumerate() {
        if index > 0 {
            time += dt.get(index - 1).copied().unwrap_or(0.0);
        }
        if !fragment.is_empty() {
            return Some(time);
        }
    }
    None
}

/// Time of the first token in one compact stream, stopping at the first
/// qualifying member.
pub fn assistant_stream_first_token_time(stream: &[AssistantStreamRecord]) -> Option<f64> {
    for record in stream {
        let time = match record {
            AssistantStreamRecord::Chunk { time, chunk } => {
                if is_token_delta(chunk) {
                    Some(*time)
                } else {
                    None
                }
            }
            _ => run_first_token_time(record),
        };
        if time.is_some() {
            return time;
        }
    }
    None
}

impl Serialize for AssistantStreamRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            AssistantStreamRecord::TextChunks {
                time0,
                index,
                dt,
                texts,
            } => serde_json::json!({
                "type": "text-chunks", "time0": time0, "index": index, "dt": dt, "texts": texts,
            }),
            AssistantStreamRecord::ReasoningChunks {
                time0,
                index,
                dt,
                texts,
            } => serde_json::json!({
                "type": "reasoning-chunks", "time0": time0, "index": index, "dt": dt, "texts": texts,
            }),
            AssistantStreamRecord::ToolCallChunks {
                time0,
                index,
                dt,
                id,
                name,
                args,
            } => {
                let mut object = serde_json::json!({
                    "type": "tool-call-chunks", "time0": time0, "index": index,
                    "dt": dt, "id": id, "args": args,
                });
                if let Some(name) = name {
                    object["name"] = Value::String(name.clone());
                }
                object
            }
            AssistantStreamRecord::Chunk { time, chunk } => serde_json::json!({
                "type": "chunk", "time": time, "chunk": chunk,
            }),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AssistantStreamRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let time0 = value.get("time0").and_then(Value::as_f64).unwrap_or(0.0);
        let index = value.get("index").and_then(Value::as_i64).unwrap_or(0);
        let dt: Vec<f64> = value
            .get("dt")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let strings = |key: &str| -> Vec<String> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let record = match kind {
            "text-chunks" => AssistantStreamRecord::TextChunks {
                time0,
                index,
                dt,
                texts: strings("texts"),
            },
            "reasoning-chunks" => AssistantStreamRecord::ReasoningChunks {
                time0,
                index,
                dt,
                texts: strings("texts"),
            },
            "tool-call-chunks" => AssistantStreamRecord::ToolCallChunks {
                time0,
                index,
                dt,
                id: value
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                args: strings("args"),
            },
            "chunk" => {
                let chunk = value
                    .get("chunk")
                    .cloned()
                    .map(stream_chunk_from_value)
                    .unwrap_or(StreamChunk::Unknown(Value::Null));
                AssistantStreamRecord::Chunk {
                    time: value.get("time").and_then(Value::as_f64).unwrap_or(0.0),
                    chunk,
                }
            }
            _ => {
                return Err(serde::de::Error::custom(format!(
                    "unknown assistant stream record type: {kind}"
                )));
            }
        };
        Ok(record)
    }
}

/// Producer source of one user message; the fold reads only `kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageSource {
    pub kind: String,
    #[serde(rename = "callId", default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
}

/// One user-role message from the Session log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserMessage {
    pub content: Vec<ContentBlock>,
    pub source: MessageSource,
}

/// One assistant-role message from the Session log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub content: Vec<ContentBlock>,
}

/// One tool-result message answering a tool call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResultMessage {
    pub content: Vec<ContentBlock>,
    pub source: MessageSource,
    #[serde(rename = "isError", default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

/// One recorded tool call of a step, including its result size and preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsCall {
    #[serde(rename = "callId")]
    pub call_id: String,
    pub seq: i64,
    pub name: Option<String>,
    pub hint: Option<String>,
    pub chars: Option<f64>,
    pub lines: Option<f64>,
    pub error: bool,
    pub added: Option<f64>,
    pub removed: Option<f64>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub args: Option<String>,
    /// Code-Mode dispatch recorded inside a `run_code` call.
    pub inner: bool,
    /// Result text kept for the accordion panel.
    pub text: Option<String>,
    pub truncated: bool,
    /// Measured tool duration, or null while the result is missing.
    pub ms: Option<f64>,
    /// Wall-clock start of the call, for the non-overlapping tool-span union.
    #[serde(rename = "startedAt")]
    pub started_at: Option<f64>,
    /// Wall-clock end of the call, present only after its result settled.
    #[serde(rename = "endedAt")]
    pub ended_at: Option<f64>,
}

/// Tool call tally shown as one pill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsToolCount {
    pub name: String,
    pub count: f64,
}

/// Per-step state folded from the event stream.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsStepState {
    pub turn: i64,
    pub step: i64,
    pub start_seq: Option<i64>,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub ended: bool,
    pub first_token_time: Option<f64>,
    pub message_time: Option<f64>,
    pub usage: Option<StatsUsage>,
    pub interrupted: bool,
    pub tool_pairs: i64,
    pub tool_ms: f64,
    pub tool_open: i64,
    pub tool_missing: i64,
    /// Open call start times keyed by call id, in first-event order.
    pub pending: Vec<(String, f64)>,
    /// Tool tallies keyed by name, in first-call order.
    pub tools: Vec<(String, f64)>,
    /// Calls keyed by call id, in first-event order.
    pub calls: Vec<(String, StatsCall)>,
    /// Code-Mode dispatch start times keyed by sub call id.
    pub starts: Vec<(String, f64)>,
    pub retries: i64,
    pub tool_errors: i64,
    /// Turn-level marker kind; step states leave this null.
    pub mark: Option<StepMark>,
    pub prompt: Option<String>,
    /// Durable image references the prompt attached, in message order.
    pub images: Vec<ImageAttachmentRef>,
    pub closed: bool,
    pub close_kind: Option<String>,
    /// Producer source kind of the trigger prompt Context.
    pub trigger: Option<String>,
    /// Sender agent name parsed from a team/agent message, or null.
    pub trigger_sender: Option<String>,
    /// Trimmed one-message answer text, for the Did column preview.
    pub answer: Option<String>,
    /// Full answer body kept for expansion, bounded by the fold budget.
    pub answer_body: Option<String>,
    /// Whether the stored answer body lost trailing characters.
    pub answer_truncated: bool,
}

/// Turn-level marker kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepMark {
    #[serde(rename = "prompt")]
    Prompt,
    #[serde(rename = "end")]
    End,
}

/// Measured metrics of one step.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatsStepMetrics {
    pub turn: i64,
    pub step: i64,
    #[serde(rename = "startTime")]
    pub start_time: Option<f64>,
    #[serde(rename = "endTime")]
    pub end_time: Option<f64>,
    pub context: Option<f64>,
    pub ttft: Option<f64>,
    pub model: Option<f64>,
    pub decode: Option<f64>,
    pub tps: Option<f64>,
    pub output: Option<f64>,
    pub tool: Option<f64>,
    /// Union of the paired calls' wall intervals; tool calls may run in parallel.
    #[serde(rename = "toolWall")]
    pub tool_wall: Option<f64>,
    pub tools: Vec<StatsToolCount>,
    pub calls: Vec<StatsCall>,
    #[serde(rename = "toolOutput")]
    pub tool_output: Option<f64>,
    pub retries: i64,
    #[serde(rename = "toolErrors")]
    pub tool_errors: i64,
    pub answer: Option<String>,
    #[serde(rename = "answerBody")]
    pub answer_body: Option<String>,
    #[serde(rename = "answerTruncated")]
    pub answer_truncated: bool,
    #[serde(rename = "cacheRead")]
    pub cache_read: Option<f64>,
    #[serde(rename = "cacheWrite")]
    pub cache_write: Option<f64>,
    #[serde(rename = "cacheHit")]
    pub cache_hit: Option<f64>,
    pub wall: Option<f64>,
    #[serde(rename = "toolPending")]
    pub tool_pending: i64,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    #[serde(rename = "ttftPending", skip_serializing_if = "Option::is_none")]
    pub ttft_pending: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<StepMark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<ImageAttachmentRef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    #[serde(rename = "closeKind", skip_serializing_if = "Option::is_none")]
    pub close_kind: Option<String>,
}

/// Non-step event kinds the Statistics table can explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatsEventKind {
    #[serde(rename = "request-header")]
    RequestHeader,
    #[serde(rename = "system-prompt")]
    SystemPrompt,
    #[serde(rename = "tool-set")]
    ToolSet,
    #[serde(rename = "context-prune")]
    ContextPrune,
    #[serde(rename = "request-context")]
    RequestContext,
    #[serde(rename = "model-retry")]
    ModelRetry,
    #[serde(rename = "model-attempt")]
    ModelAttempt,
    #[serde(rename = "context-refresh")]
    ContextRefresh,
    #[serde(rename = "approval")]
    Approval,
}

/// One synthetic event row: request admission, prompt/tool changes, or a model-free prune.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsEventMetrics {
    pub kind: StatsEventKind,
    pub turn: Option<i64>,
    pub step: Option<i64>,
    pub time: f64,
    pub reason: Option<String>,
    pub series: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(rename = "toolCount")]
    pub tool_count: Option<i64>,
    #[serde(rename = "surfaceOp")]
    pub surface_op: Option<String>,
    pub chars: Option<f64>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    #[serde(rename = "shadowedTokens")]
    pub shadowed_tokens: Option<f64>,
    pub status: Option<String>,
    pub retry: Option<i64>,
    #[serde(rename = "delayMs")]
    pub delay_ms: Option<f64>,
    pub error: Option<String>,
    pub label: Option<String>,
}

/// One completed or running compaction transaction with its model-call facts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsCompactionMetrics {
    #[serde(rename = "compactionId")]
    pub compaction_id: String,
    pub turn: Option<i64>,
    #[serde(rename = "startTime")]
    pub start_time: f64,
    #[serde(rename = "endTime")]
    pub end_time: Option<f64>,
    pub wall: Option<f64>,
    pub running: bool,
    pub context: Option<f64>,
    pub output: Option<f64>,
    #[serde(rename = "cacheHit")]
    pub cache_hit: Option<f64>,
    #[serde(rename = "cacheRead")]
    pub cache_read: Option<f64>,
    #[serde(rename = "cacheWrite")]
    pub cache_write: Option<f64>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(rename = "shadowedTokens")]
    pub shadowed_tokens: Option<f64>,
    #[serde(rename = "summaryChars")]
    pub summary_chars: Option<f64>,
    pub error: Option<String>,
}

/// Aggregate of one turn.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatsTurnMetrics {
    pub turn: i64,
    pub steps: Vec<StatsStepMetrics>,
    #[serde(rename = "startTime")]
    pub start_time: Option<f64>,
    pub context: Option<f64>,
    pub ttft: Option<f64>,
    #[serde(rename = "ttftPending")]
    pub ttft_pending: i64,
    pub model: Option<f64>,
    #[serde(rename = "modelPending")]
    pub model_pending: i64,
    pub decode: Option<f64>,
    pub tps: Option<f64>,
    pub output: Option<f64>,
    pub tool: Option<f64>,
    /// Union of the turn's step tool spans; steps never overlap.
    #[serde(rename = "toolWall")]
    pub tool_wall: Option<f64>,
    #[serde(rename = "toolPending")]
    pub tool_pending: i64,
    pub tools: Vec<StatsToolCount>,
    #[serde(rename = "cacheHit")]
    pub cache_hit: Option<f64>,
    #[serde(rename = "cacheRead")]
    pub cache_read: Option<f64>,
    #[serde(rename = "cacheWrite")]
    pub cache_write: Option<f64>,
    #[serde(rename = "cacheContext")]
    pub cache_context: Option<f64>,
    pub retries: i64,
    #[serde(rename = "toolErrors")]
    pub tool_errors: i64,
    #[serde(rename = "toolOutput")]
    pub tool_output: f64,
    #[serde(rename = "lastStepWall")]
    pub last_step_wall: Option<f64>,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    pub wall: Option<f64>,
    /// Compaction transactions recorded in this turn, in start order.
    pub compactions: Vec<StatsCompactionMetrics>,
    /// Non-step event rows recorded in this turn, in event order.
    pub events: Vec<StatsEventMetrics>,
    pub prompt: Option<String>,
    /// Durable image references the prompt attached, in message order.
    #[serde(rename = "promptImages")]
    pub prompt_images: Vec<ImageAttachmentRef>,
    /// Producer source kind that opened the turn (`user`, `agent-message`, ...).
    #[serde(rename = "promptSource")]
    pub prompt_source: Option<String>,
    /// Sender agent name of an automated trigger, or null.
    #[serde(rename = "promptSender")]
    pub prompt_sender: Option<String>,
    /// Last answer preview measured in the turn.
    pub answer: Option<String>,
}

/// One published node: a step's metrics or a turn-level marker.
#[derive(Clone, Debug, PartialEq)]
pub enum StatsContribution {
    Step {
        metrics: StatsStepMetrics,
    },
    /// Inner tool calls one Code-Mode root call dispatched; merged into its step.
    Inner {
        turn: i64,
        step: i64,
        calls: Vec<StatsCall>,
    },
    Prompt {
        turn: i64,
        prompt: Option<String>,
        images: Vec<ImageAttachmentRef>,
        source: String,
        sender: Option<String>,
    },
    Compaction {
        metrics: StatsCompactionMetrics,
    },
    Event {
        metrics: StatsEventMetrics,
    },
    End {
        turn: i64,
        close_kind: Option<String>,
        end_time: Option<f64>,
    },
}

/// View node carried from the Definitions into the target builder.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsViewNode {
    pub key: String,
    pub anchor_seq: i64,
    pub data: StatsContribution,
}

/// Snapshot published to the view component.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsSnapshot {
    pub turns: Vec<StatsTurnMetrics>,
    pub step_count: usize,
}

/// Totals over the turns loaded in the current window.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StatsTotals {
    #[serde(rename = "turnCount")]
    pub turn_count: i64,
    #[serde(rename = "stepCount")]
    pub step_count: i64,
    pub context: Option<f64>,
    pub output: Option<f64>,
    #[serde(rename = "cacheHit")]
    pub cache_hit: Option<f64>,
    #[serde(rename = "cacheRead")]
    pub cache_read: Option<f64>,
    #[serde(rename = "cacheWrite")]
    pub cache_write: Option<f64>,
    #[serde(rename = "cacheContext")]
    pub cache_context: Option<f64>,
    pub ttft: Option<f64>,
    #[serde(rename = "ttftPending")]
    pub ttft_pending: i64,
    pub model: Option<f64>,
    #[serde(rename = "modelPending")]
    pub model_pending: i64,
    pub tps: Option<f64>,
    pub tool: Option<f64>,
    #[serde(rename = "toolPending")]
    pub tool_pending: i64,
    #[serde(rename = "toolWall")]
    pub tool_wall: Option<f64>,
    pub wall: Option<f64>,
}

/// Whole-log turn/step counts and wall times, projected host-side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionStatsProjection {
    pub turns: i64,
    pub steps: i64,
    #[serde(rename = "llmMs")]
    pub llm_ms: f64,
    #[serde(rename = "toolMs")]
    pub tool_ms: f64,
    #[serde(rename = "ttftMs")]
    pub ttft_ms: f64,
    #[serde(rename = "ttftSteps")]
    pub ttft_steps: i64,
    #[serde(rename = "decodeMs")]
    pub decode_ms: f64,
    #[serde(rename = "decodeTokens")]
    pub decode_tokens: f64,
}

/// Whole-log prompt and output token projection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenUsageProjection {
    #[serde(rename = "uncachedInputTokens")]
    pub uncached_input_tokens: f64,
    #[serde(rename = "outputTokens")]
    pub output_tokens: f64,
    #[serde(rename = "cacheReadTokens")]
    pub cache_read_tokens: f64,
    #[serde(rename = "cacheWriteTokens")]
    pub cache_write_tokens: f64,
}
