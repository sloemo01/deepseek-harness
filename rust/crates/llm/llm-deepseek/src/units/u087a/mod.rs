//! Migration unit `u087a`: native DeepSeek provider adapter, exact wire serialization, streaming, discovery, and catalog behavior.

use std::collections::HashMap;
use std::sync::Arc;

use async_stream::stream;
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use dsh_llm_llm::units::u085a::*;

pub const PUBLIC_BASE_URL: &str = "https://api.deepseek.com";
pub const PROVIDER_ID: &str = "deepseek-official";
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 300_000;
pub const DEFAULT_CONTEXT_WINDOW: u64 = 1_000_000;
pub const DEFAULT_MODEL_CONTEXT_WINDOW: u64 = 1_048_576;
pub const DEFAULT_MAX_TOKENS: u64 = 256_000;
pub const DEFAULT_MAX_INLINE_REQUEST_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_IMAGE_OFFLOAD_BYTE_QUANTUM: u64 = 64 * 1024 * 1024;
pub const DEFAULT_INLINE_IMAGE_OFFLOAD_BYTE_QUANTUM: u64 = 10 * 1024 * 1024;
pub const DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM: u64 = 20;
pub const MESSAGES_FILES_BETA: &str = "files-api-2025-04-14";
pub const MESSAGES_TOOL_CHANGES_BETA: &str = "mid-conversation-tool-changes-2026-07-01";

/// Resolve the API root without duplicating an explicit provider version path.
pub fn messages_api_root(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if base.split('/').last() == Some("v1") {
        base.to_owned()
    } else {
        format!("{base}/v1")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekModelSpec {
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub image: bool,
}

/// Official built-in catalog. The account/API-key credential planes extend but never silently mutate it.
pub fn official_catalog() -> Vec<DeepSeekModelSpec> {
    vec![
        DeepSeekModelSpec {
            id: "deepseek-flash".into(),
            display_name: "DeepSeek-V4.1-Flash".into(),
            description: None,
            image: true,
        },
        DeepSeekModelSpec {
            id: "deepseek-v4-pro".into(),
            display_name: "DeepSeek-V4-Pro".into(),
            description: Some("Stronger agentic coding, knowledge, and difficult reasoning; suited to complex or quality-critical tasks at higher cost.".into()),
            image: true,
        },
    ]
}

pub fn reasoning_efforts(
    thinking_enabled: bool,
    configured: Option<&str>,
) -> LlmModelReasoningInfo {
    let all = vec![
        LlmReasoningEffortInfo {
            id: "off".into(),
            name: "Off".into(),
            description: Some("Use for simple tasks that do not need reasoning.".into()),
        },
        LlmReasoningEffortInfo {
            id: "low".into(),
            name: "Low".into(),
            description: Some("Prefer for routine or latency-sensitive tasks.".into()),
        },
        LlmReasoningEffortInfo {
            id: "high".into(),
            name: "High".into(),
            description: Some("The default balance for most tasks.".into()),
        },
        LlmReasoningEffortInfo {
            id: "max".into(),
            name: "Max".into(),
            description: Some("Reserve for the hardest quality-first tasks.".into()),
        },
    ];
    if !thinking_enabled {
        return LlmModelReasoningInfo {
            efforts: all.into_iter().take(1).collect(),
            default_effort: Some("off".into()),
        };
    }
    let default = configured
        .filter(|effort| ["off", "low", "high", "max"].contains(effort))
        .unwrap_or("high")
        .to_owned();
    LlmModelReasoningInfo {
        efforts: all,
        default_effort: Some(default),
    }
}

fn invalid_tool_arguments() -> Value {
    json!({})
}

fn serialize_tool_calls(content: &[ContentBlock]) -> Vec<Value> {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => Some(json!({
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": arguments,
                }
            })),
            _ => None,
        })
        .collect()
}

fn text_content(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn reasoning_content(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Reasoning { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Serialize canonical messages to DeepSeek chat-completions wire messages.
/// Empty assistant text and empty user/assistant messages are omitted; empty tool results retain ids.
pub fn serialize_messages(
    messages: &[RequestMessage],
    system: Option<&str>,
) -> Result<Vec<Value>, LlmError> {
    let mut out = Vec::new();
    if let Some(system) = system.filter(|system| !system.is_empty()) {
        out.push(json!({"role":"system","content":system}));
    }
    for message in messages {
        let role = message.role();
        let content = message.content();
        match role {
            "system" | "developer" => {
                let text = text_content(content);
                if !text.is_empty() {
                    out.push(json!({"role":"system","content":text}))
                }
            }
            "user" => {
                let mut parts = Vec::new();
                for block in content {
                    match block {
                        ContentBlock::Text { text } => {
                            parts.push(json!({"type":"text","text":text}))
                        }
                        ContentBlock::Image {
                            attachment,
                            offloaded,
                        } if *offloaded != Some(true) => {
                            parts.push(json!({"type":"image_ref","image_ref":{"attachment_id":attachment.attachment_id,"width":attachment.width,"height":attachment.height,"bytes":attachment.bytes,"media_type":attachment.media_type}}));
                        }
                        ContentBlock::Image { .. } => {}
                        ContentBlock::File { .. } => {
                            return Err(LlmError::new(
                                "DeepSeek serializer received an unprojected file block",
                                "UNSUPPORTED_CONTENT",
                            ));
                        }
                        ContentBlock::Reasoning { .. } => {}
                        ContentBlock::ToolCall { .. }
                        | ContentBlock::ToolAddition { .. }
                        | ContentBlock::ToolRemoval { .. }
                        | ContentBlock::Other(_) => {
                            return Err(LlmError::new(
                                format!(
                                    "DeepSeek serializer does not support user content block \"{}\"",
                                    block.block_type()
                                ),
                                "UNSUPPORTED_CONTENT",
                            ));
                        }
                    }
                }
                if !parts.is_empty() {
                    out.push(json!({"role":"user","content":parts}))
                }
            }
            "assistant" => {
                let text = text_content(content);
                let reasoning = reasoning_content(content);
                let tool_calls = serialize_tool_calls(content);
                if text.is_empty() && reasoning.is_empty() && tool_calls.is_empty() {
                    continue;
                }
                let mut object = Map::new();
                object.insert("role".into(), json!("assistant"));
                if !text.is_empty() {
                    object.insert("content".into(), json!(text));
                }
                if !reasoning.is_empty() {
                    object.insert("thinking".into(), json!(reasoning));
                }
                if !tool_calls.is_empty() {
                    object.insert("tool_calls".into(), json!(tool_calls));
                }
                if let Some(Message::Assistant {
                    source:
                        MessageSource::Model {
                            replay_state: Some(replay),
                            ..
                        },
                    ..
                }) = message.message()
                {
                    if let Some(signature) = replay.get("thinkingSignature") {
                        object.insert("thinking_signature".into(), signature.clone());
                    }
                }
                out.push(Value::Object(object));
            }
            "tool" => {
                let Some(id) = content
                    .iter()
                    .find_map(|block| match block {
                        ContentBlock::ToolCall { id, .. } => Some(id.clone()),
                        _ => None,
                    })
                    .or_else(|| match message.message() {
                        Some(Message::Tool { tool_call_id, .. }) => Some(tool_call_id.clone()),
                        _ => None,
                    })
                else {
                    return Err(LlmError::new(
                        "DeepSeek serializer tool result lacks tool call id",
                        "INVALID_REQUEST",
                    ));
                };
                let text = text_content(content);
                out.push(json!({"role":"tool","tool_call_id":id,"content":text}));
            }
            _ => {
                return Err(LlmError::new(
                    format!("DeepSeek serializer does not support role \"{role}\""),
                    "UNSUPPORTED_CONTENT",
                ));
            }
        }
    }
    Ok(out)
}

/// Serialize the exact DeepSeek Messages request body. Images must already be resolved to
/// request versions; file-referenced ids are optional per attachment. The algorithm preserves
/// in-history system/tool updates, coalesces adjacent same-role turns, and validates immediate
/// tool-result pairing.
pub fn serialize_messages_request_body(
    options: &GenerateOptions,
    images: &HashMap<String, RequestImageAttachment>,
    file_ids: Option<&HashMap<String, String>>,
) -> Result<Value, LlmError> {
    fn unsupported(message: impl Into<String>) -> LlmError {
        LlmError::new(message, "UNSUPPORTED_CONTENT")
    }
    let input_blocks = |blocks: &[ContentBlock]| -> Result<Vec<Value>, LlmError> {
        let mut out = Vec::new();
        for block in blocks {
            match block {
                ContentBlock::Text { text } if !text.is_empty() => {
                    out.push(json!({"type":"text","text":text}))
                }
                ContentBlock::Text { .. }
                | ContentBlock::Reasoning { .. }
                | ContentBlock::ToolCall { .. } => {}
                ContentBlock::Image {
                    attachment,
                    offloaded,
                } if *offloaded != Some(true) => {
                    let version = images.get(&attachment.attachment_id).ok_or_else(|| {
                        LlmError::new(
                            "DeepSeek Messages request image is missing",
                            "INVALID_REQUEST",
                        )
                    })?;
                    let file_id = file_ids.map(|ids| ids.get(&attachment.attachment_id).cloned());
                    if file_ids.is_some() && file_id == Some(None) {
                        return Err(LlmError::new(
                            "DeepSeek Messages request file id is missing",
                            "INVALID_REQUEST",
                        ));
                    }
                    let file_id = file_id.flatten();
                    out.push(json!({"type":"text","text":request_image_handle_text(attachment, version.width, version.height, None)}));
                    if let Some(file_id) = file_id {
                        out.push(
                            json!({"type":"image","source":{"type":"file","file_id":file_id}}),
                        );
                    } else {
                        let data = version.data_base64.clone().ok_or_else(|| {
                            LlmError::new(
                                "DeepSeek Messages request image bytes are missing",
                                "INVALID_REQUEST",
                            )
                        })?;
                        out.push(json!({"type":"image","source":{"type":"base64","media_type":version.media_type,"data":data}}));
                    }
                }
                ContentBlock::Image { .. } => {}
                other => {
                    return Err(unsupported(format!(
                        "DeepSeek Messages cannot represent user/tool-result content {}",
                        other.block_type()
                    )));
                }
            }
        }
        Ok(out)
    };

    let mut messages: Vec<Value> = Vec::new();
    let mut system_updates: Vec<Value> = Vec::new();
    let mut history_system = String::new();
    let flush_updates =
        |messages: &mut Vec<Value>, updates: &mut Vec<Value>| -> Result<(), LlmError> {
            if updates.is_empty() {
                return Ok(());
            }
            if messages
                .last()
                .and_then(|m| m.get("role"))
                .and_then(Value::as_str)
                != Some("user")
            {
                return Err(unsupported(
                    "system update without a preceding user or tool-result turn",
                ));
            }
            messages.append(updates);
            Ok(())
        };

    for message in &options.messages {
        let role = message.role();
        let content = message.content();
        if role == "developer" {
            let mut blocks = Vec::new();
            for block in content {
                match block {
                    ContentBlock::Text { text } if !text.is_empty() => blocks.push(json!({"type":"text","text":text})),
                    ContentBlock::Text { .. } => {}
                    ContentBlock::ToolAddition { tool_name } => blocks.push(json!({"type":"tool_addition","tool":{"type":"tool_reference","name":tool_name}})),
                    ContentBlock::ToolRemoval { tool_name } => blocks.push(json!({"type":"tool_removal","tool":{"type":"tool_reference","name":tool_name}})),
                    other => return Err(unsupported(format!("DeepSeek Messages cannot represent developer content {}", other.block_type()))),
                }
            }
            if !blocks.is_empty() {
                system_updates.push(json!({"role":"system","content":blocks}))
            }
            continue;
        }
        if content.iter().any(|block| {
            matches!(
                block,
                ContentBlock::ToolAddition { .. } | ContentBlock::ToolRemoval { .. }
            )
        }) {
            return Err(unsupported("tool-change blocks outside developer messages"));
        }
        if role == "system" {
            if content
                .iter()
                .any(|block| !matches!(block, ContentBlock::Text { .. }))
            {
                return Err(unsupported("non-text system message"));
            }
            let text = content
                .iter()
                .filter_map(|block| block.text().map(str::trim))
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            if text.is_empty() {
                continue;
            }
            if !messages.is_empty() {
                system_updates
                    .push(json!({"role":"system","content":[{"type":"text","text":text}]}))
            } else {
                if !history_system.is_empty() {
                    history_system.push_str("\n\n");
                }
                history_system.push_str(&text);
            }
            continue;
        }
        let mut blocks = Vec::new();
        match role {
            "assistant" => {
                for block in content {
                    match block {
                        ContentBlock::Text { text } if !text.is_empty() => blocks.push(json!({"type":"text","text":text})),
                        ContentBlock::Text { .. } => {}
                        ContentBlock::Reasoning { text } => blocks.push(json!({"type":"thinking","thinking":text})),
                        ContentBlock::ToolCall { id, name, arguments } => blocks.push(json!({"type":"tool_use","id":id,"name":name,"input":parse_tool_arguments_or_empty(arguments)})),
                        other => return Err(unsupported(format!("DeepSeek Messages cannot represent assistant content {}", other.block_type()))),
                    }
                }
                if blocks.is_empty() {
                    continue;
                }
                flush_updates(&mut messages, &mut system_updates)?;
            }
            "tool" => {
                let Some(Message::Tool {
                    tool_call_id,
                    is_error,
                    ..
                }) = message.message()
                else {
                    return Err(LlmError::new(
                        "DeepSeek Messages tool result requires durable tool identity",
                        "INVALID_REQUEST",
                    ));
                };
                let mut result = json!({"type":"tool_result","tool_use_id":tool_call_id,"content":input_blocks(content)?});
                if let Some(error) = is_error {
                    result["is_error"] = json!(error);
                }
                blocks.push(result);
            }
            "user" => {
                for block in content {
                    blocks.extend(input_blocks(std::slice::from_ref(block))?)
                }
                if blocks.is_empty() {
                    continue;
                }
            }
            other => {
                return Err(unsupported(format!(
                    "DeepSeek Messages cannot represent role {other}"
                )));
            }
        }
        let wire_role = if role == "tool" { "user" } else { role };
        let same_role = messages
            .last()
            .and_then(|m| m.get("role"))
            .and_then(Value::as_str)
            == Some(wire_role);
        if same_role {
            if let Some(array) = messages
                .last_mut()
                .and_then(|m| m.get_mut("content"))
                .and_then(Value::as_array_mut)
            {
                array.extend(blocks)
            }
        } else {
            messages.push(json!({"role":wire_role,"content":blocks}));
        }
    }
    flush_updates(&mut messages, &mut system_updates)?;

    let mut pending = std::collections::HashSet::<String>::new();
    for message in &mut messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let blocks = message
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if role == "assistant" {
            pending = blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
                .filter_map(|block| block.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            let calls = blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
                .count();
            if pending.len() != calls {
                return Err(LlmError::new(
                    "DeepSeek Messages duplicate tool call id",
                    "INVALID_REQUEST",
                ));
            }
        } else if role == "user" {
            let results: Vec<_> = blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
                .cloned()
                .collect();
            for result in &results {
                let id = result
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !pending.remove(id) {
                    return Err(LlmError::new(
                        "DeepSeek Messages tool result has no matching call",
                        "INVALID_REQUEST",
                    ));
                }
            }
            if !pending.is_empty() {
                return Err(LlmError::new(
                    "DeepSeek Messages tool calls need immediate results",
                    "INVALID_REQUEST",
                ));
            }
            let rest: Vec<_> = blocks
                .into_iter()
                .filter(|block| block.get("type").and_then(Value::as_str) != Some("tool_result"))
                .collect();
            message["content"] = json!(results.into_iter().chain(rest).collect::<Vec<_>>());
        }
    }
    if !pending.is_empty() {
        return Err(LlmError::new(
            "DeepSeek Messages history ends with unresolved tools",
            "INVALID_REQUEST",
        ));
    }

    let effort = options.reasoning_effort.as_deref().unwrap_or("high");
    if !["off", "low", "high", "max"].contains(&effort) {
        return Err(LlmError::new(
            format!("DeepSeek Messages does not support reasoning effort {effort}"),
            "UNSUPPORTED_REASONING_EFFORT",
        ));
    }
    let system = [
        options.system.as_deref().unwrap_or(""),
        history_system.as_str(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    let mut body = Map::new();
    body.insert("model".into(), json!(options.model));
    body.insert("stream".into(), json!(true));
    body.insert(
        "max_tokens".into(),
        json!(options.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS)),
    );
    body.insert("messages".into(), json!(messages));
    body.insert(
        "thinking".into(),
        json!({"type":if effort == "off" { "disabled" } else { "enabled" }}),
    );
    if effort != "off" {
        body.insert("output_config".into(), json!({"effort":effort}));
    }
    if !system.is_empty() {
        body.insert("system".into(), json!(system));
    }
    if let Some(temperature) = options.temperature {
        body.insert("temperature".into(), json!(temperature));
    }
    if let Some(stop) = &options.stop {
        body.insert("stop_sequences".into(), json!(stop));
    }
    if let Some(tools) = &options.tools {
        body.insert("tools".into(), json!(tools.iter().map(|tool| {
            let mut wire = json!({"name":tool.name,"description":tool.description,"input_schema":tool.parameters});
            if tool.defer_loading == Some(true) { wire["defer_loading"] = json!(true); }
            wire
        }).collect::<Vec<_>>()));
    }
    Ok(Value::Object(body))
}

/// Serialize one request without Files API reuse. Inline image versions must be supplied by
/// the caller when retained image blocks are present.
pub fn serialize_request_body(options: &GenerateOptions) -> Result<Value, LlmError> {
    serialize_messages_request_body(options, &HashMap::new(), None)
}

/// Translate one DeepSeek/OpenAI-compatible streaming JSON chunk into canonical chunks.
pub fn translate_deepseek_event(value: &Value) -> Vec<StreamChunk> {
    let mut out = Vec::new();
    if let Some(usage) = value.get("usage") {
        let input = usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output = usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cached = usage
            .get("prompt_cache_hit_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let written = usage
            .get("prompt_cache_miss_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        out.push(StreamChunk::Usage {
            usage: TokenUsage {
                input_tokens: input.saturating_sub(cached).saturating_sub(written),
                output_tokens: output,
                total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
                cache_read_tokens: (cached > 0).then_some(cached),
                cache_write_tokens: (written > 0).then_some(written),
                reasoning_tokens: usage
                    .get("completion_tokens_details")
                    .and_then(|details| details.get("reasoning_tokens"))
                    .and_then(Value::as_u64),
            },
        });
    }
    if let Some(choices) = value.get("choices").and_then(Value::as_array) {
        for choice in choices {
            let index = choice.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            if let Some(delta) = choice.get("delta") {
                if let Some(text) = delta
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    out.push(StreamChunk::TextDelta {
                        index,
                        text: text.into(),
                    });
                }
                if let Some(text) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("thinking"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    out.push(StreamChunk::ReasoningDelta {
                        index,
                        text: text.into(),
                    });
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        let id = call.get("id").and_then(Value::as_str).unwrap_or_default();
                        let name = call
                            .get("function")
                            .and_then(|function| function.get("name"))
                            .and_then(Value::as_str);
                        let arguments = call
                            .get("function")
                            .and_then(|function| function.get("arguments"))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !id.is_empty() || !arguments.is_empty() {
                            out.push(StreamChunk::ToolCallDelta {
                                index,
                                id: id.into(),
                                name: name.map(str::to_owned),
                                arguments_delta: arguments.into(),
                            });
                        }
                    }
                }
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                let reason = match reason {
                    "length" => FinishReason::MaxTokens,
                    "tool_calls" => FinishReason::ToolCalls,
                    _ => FinishReason::Stop,
                };
                out.push(StreamChunk::Finish {
                    reason,
                    replay_state: None,
                });
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
struct WireBlockState {
    canonical_index: usize,
    block: ContentBlock,
    json: String,
    signature: String,
    closed: bool,
}

/// Stateful exact Anthropic-compatible Messages event translator.
#[derive(Default)]
pub struct DeepSeekMessagesTranslator {
    blocks: HashMap<usize, WireBlockState>,
    usage: TokenUsage,
    started: bool,
    reason: Option<FinishReason>,
    refusal: Option<LlmFailure>,
}

fn malformed(detail: impl Into<String>) -> LlmError {
    LlmError::new(
        format!("DeepSeek Messages stream: {}", detail.into()),
        "MALFORMED_RESPONSE",
    )
}
fn wire_string(value: Option<&Value>) -> Result<String, LlmError> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            LlmError::new(
                "DeepSeek Messages expected a string field",
                "MALFORMED_RESPONSE",
            )
        })
}
fn event_index(event: &Value) -> Result<usize, LlmError> {
    event
        .get("index")
        .and_then(Value::as_u64)
        .map(|index| index as usize)
        .ok_or_else(|| malformed("invalid block index"))
}
fn update_usage(usage: &mut TokenUsage, raw: Option<&Value>) -> Result<(), LlmError> {
    let Some(raw) = raw else { return Ok(()) };
    for (wire, assign) in [
        ("input_tokens", 0usize),
        ("output_tokens", 1),
        ("cache_read_input_tokens", 2),
        ("cache_creation_input_tokens", 3),
    ] {
        if let Some(value) = raw.get(wire) {
            let Some(number) = value.as_u64() else {
                return Err(malformed(format!("invalid {wire}")));
            };
            match assign {
                0 => usage.input_tokens = number,
                1 => usage.output_tokens = number,
                2 => usage.cache_read_tokens = Some(number),
                _ => usage.cache_write_tokens = Some(number),
            }
        }
    }
    Ok(())
}

impl DeepSeekMessagesTranslator {
    pub fn push(&mut self, event: &Value) -> Result<Vec<StreamChunk>, LlmError> {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "message_start" {
            if self.started {
                return Err(malformed("duplicate message_start"));
            }
            update_usage(
                &mut self.usage,
                event.get("message").and_then(|m| m.get("usage")),
            )?;
            self.started = true;
            return Ok(vec![]);
        }
        if ![
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop",
        ]
        .contains(&kind)
        {
            return Ok(vec![]);
        }
        if !self.started {
            return Err(malformed("event precedes message_start"));
        }
        match kind {
            "content_block_start" => {
                let wire_index = event_index(event)?;
                if self.blocks.contains_key(&wire_index) || self.reason.is_some() {
                    return Err(malformed(
                        "block starts after settlement or repeats an index",
                    ));
                }
                let native = event.get("content_block").cloned().unwrap_or(Value::Null);
                let canonical_index = self.blocks.len();
                let (block, initial, signature) = match native.get("type").and_then(Value::as_str) {
                    Some("text") => (
                        ContentBlock::Text {
                            text: wire_string(native.get("text"))?,
                        },
                        Some(("text", wire_string(native.get("text"))?)),
                        String::new(),
                    ),
                    Some("thinking") => (
                        ContentBlock::Reasoning {
                            text: wire_string(native.get("thinking"))?,
                        },
                        Some(("reasoning", wire_string(native.get("thinking"))?)),
                        native
                            .get("signature")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    ),
                    Some("tool_use") => {
                        let id = wire_string(native.get("id"))?;
                        let name = wire_string(native.get("name"))?;
                        if id.is_empty() || name.is_empty() {
                            return Err(malformed("empty tool identity"));
                        }
                        let input_object = native
                            .get("input")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        let input =
                            serde_json::to_string(&input_object).unwrap_or_else(|_| "{}".into());
                        (
                            ContentBlock::ToolCall {
                                id,
                                name,
                                arguments: input,
                            },
                            None,
                            String::new(),
                        )
                    }
                    other => {
                        return Err(LlmError::new(
                            format!(
                                "DeepSeek Messages does not support response block {}",
                                other.unwrap_or("<missing>")
                            ),
                            "UNSUPPORTED_CONTENT",
                        ));
                    }
                };
                let mut chunks = vec![StreamChunk::BlockStart {
                    index: canonical_index,
                    block_type: block.block_type().into(),
                }];
                if let ContentBlock::ToolCall { id, name, .. } = &block {
                    chunks.push(StreamChunk::ToolCallDelta {
                        index: canonical_index,
                        id: id.clone(),
                        name: Some(name.clone()),
                        arguments_delta: String::new(),
                    });
                } else if let Some((kind, text)) = initial.filter(|(_, text)| !text.is_empty()) {
                    chunks.push(if kind == "text" {
                        StreamChunk::TextDelta {
                            index: canonical_index,
                            text,
                        }
                    } else {
                        StreamChunk::ReasoningDelta {
                            index: canonical_index,
                            text,
                        }
                    });
                }
                self.blocks.insert(
                    wire_index,
                    WireBlockState {
                        canonical_index,
                        block,
                        json: String::new(),
                        signature,
                        closed: false,
                    },
                );
                Ok(chunks)
            }
            "content_block_delta" | "content_block_stop" => {
                let wire_index = event_index(event)?;
                let Some(state) = self.blocks.get_mut(&wire_index) else {
                    return Err(malformed("delta/stop without an open block"));
                };
                if state.closed {
                    return Err(malformed("delta/stop without an open block"));
                }
                if kind == "content_block_stop" {
                    state.closed = true;
                    if let ContentBlock::ToolCall { arguments, .. } = &mut state.block {
                        if !state.json.is_empty() {
                            *arguments = state.json.clone()
                        }
                    }
                    return Ok(vec![StreamChunk::BlockEnd {
                        index: state.canonical_index,
                        block: state.block.clone(),
                    }]);
                }
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        let text = wire_string(delta.get("text"))?;
                        if let ContentBlock::Text { text: existing } = &mut state.block {
                            existing.push_str(&text)
                        } else {
                            return Err(malformed("unsupported delta text_delta for non-text"));
                        }
                        Ok(vec![StreamChunk::TextDelta {
                            index: state.canonical_index,
                            text,
                        }])
                    }
                    Some("thinking_delta") => {
                        let text = wire_string(delta.get("thinking"))?;
                        if let ContentBlock::Reasoning { text: existing } = &mut state.block {
                            existing.push_str(&text)
                        } else {
                            return Err(malformed(
                                "unsupported delta thinking_delta for non-thinking",
                            ));
                        }
                        Ok(vec![StreamChunk::ReasoningDelta {
                            index: state.canonical_index,
                            text,
                        }])
                    }
                    Some("signature_delta") => {
                        state
                            .signature
                            .push_str(&wire_string(delta.get("signature"))?);
                        Ok(vec![])
                    }
                    Some("input_json_delta") => {
                        let arguments_delta = wire_string(delta.get("partial_json"))?;
                        state.json.push_str(&arguments_delta);
                        let ContentBlock::ToolCall { id, .. } = &state.block else {
                            return Err(malformed(
                                "unsupported delta input_json_delta for non-tool",
                            ));
                        };
                        Ok(vec![StreamChunk::ToolCallDelta {
                            index: state.canonical_index,
                            id: id.clone(),
                            name: None,
                            arguments_delta,
                        }])
                    }
                    other => Err(malformed(format!(
                        "unsupported delta {}",
                        other.unwrap_or("<missing>")
                    ))),
                }
            }
            "message_delta" => {
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                if let Some(reason) = delta.get("stop_reason").and_then(Value::as_str) {
                    if reason == "refusal" {
                        let explanation = delta
                            .get("stop_details")
                            .and_then(|details| details.get("explanation"))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        self.refusal = Some(LlmFailure::new(
                            format!(
                                "DeepSeek refused to answer under its content safety review{}",
                                if explanation.is_empty() {
                                    String::new()
                                } else {
                                    format!(": {explanation}")
                                }
                            ),
                            "CONTENT_REFUSED",
                        ));
                    } else {
                        self.reason = Some(match reason {
                            "end_turn" | "stop_sequence" => FinishReason::Stop,
                            "tool_use" => FinishReason::ToolCalls,
                            "max_tokens" => FinishReason::MaxTokens,
                            other => {
                                return Err(malformed(format!("unsupported stop reason {other}")));
                            }
                        });
                    }
                }
                update_usage(&mut self.usage, event.get("usage"))?;
                Ok(vec![])
            }
            _ => {
                self.usage.total_tokens = Some(self.usage.accounted_total());
                let mut chunks = vec![StreamChunk::Usage { usage: self.usage }];
                if let Some(failure) = self.refusal.clone() {
                    chunks.push(StreamChunk::Finish {
                        reason: FinishReason::Error { failure },
                        replay_state: None,
                    });
                    return Ok(chunks);
                }
                let Some(reason) = self.reason.clone() else {
                    return Err(malformed(
                        "message_stop without settled blocks and stop reason",
                    ));
                };
                if self.blocks.values().any(|block| !block.closed) {
                    return Err(malformed(
                        "message_stop without settled blocks and stop reason",
                    ));
                }
                if self.blocks.is_empty() && reason.kind() == "stop" {
                    return Err(LlmError::new(
                        "DeepSeek Messages returned no content",
                        "EMPTY_RESPONSE",
                    ));
                }
                if reason.kind() != "max-tokens" {
                    for state in self.blocks.values() {
                        if let ContentBlock::ToolCall { arguments, .. } = &state.block {
                            if serde_json::from_str::<Value>(arguments)
                                .ok()
                                .and_then(|v| v.as_object().cloned())
                                .is_none()
                            {
                                return Err(malformed("tool input is invalid JSON"));
                            }
                        }
                    }
                }
                let replay_blocks: Vec<Value> = self
                    .blocks
                    .values()
                    .map(|state| match &state.block {
                        ContentBlock::Reasoning { .. } if !state.signature.is_empty() => {
                            json!({"type":"reasoning","signature":state.signature})
                        }
                        ContentBlock::Reasoning { .. } => json!({"type":"reasoning"}),
                        ContentBlock::Text { .. } => json!({"type":"text"}),
                        ContentBlock::ToolCall { .. } => json!({"type":"tool-call"}),
                        other => json!({"type":other.block_type()}),
                    })
                    .collect();
                chunks.push(StreamChunk::Finish {
                    reason,
                    replay_state: Some(ReplayEnvelope {
                        response: json!({"protocol":"deepseek-messages"}),
                        blocks: Some(replay_blocks),
                    }),
                });
                Ok(chunks)
            }
        }
    }
}

/// Stateful SSE data-line decoder preserving multiline events and `[DONE]` termination.
#[derive(Default)]
pub struct DeepSeekSseDecoder {
    buffer: String,
    data: Vec<String>,
    translator: DeepSeekMessagesTranslator,
}

impl DeepSeekSseDecoder {
    pub fn push_text(&mut self, text: &str) -> Result<Vec<StreamChunk>, LlmError> {
        let mut chunks = Vec::new();
        self.buffer.push_str(text);
        while let Some(position) = self.buffer.find('\n') {
            let mut line = self.buffer.drain(..=position).collect::<String>();
            if line.ends_with('\n') {
                line.pop();
            }
            if line.ends_with('\r') {
                line.pop();
            }
            if line.is_empty() {
                if !self.data.is_empty() {
                    let data = self.data.join("\n");
                    self.data.clear();
                    if data == "[DONE]" {
                        continue;
                    }
                    let value: Value = serde_json::from_str(&data).map_err(|error| {
                        LlmError::new(
                            format!("DeepSeek stream returned malformed JSON: {error}"),
                            "MALFORMED_RESPONSE",
                        )
                    })?;
                    chunks.extend(self.translator.push(&value)?);
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data
                    .push(data.strip_prefix(' ').unwrap_or(data).to_owned());
            }
        }
        Ok(chunks)
    }

    pub fn finish(&mut self) -> Result<Vec<StreamChunk>, LlmError> {
        if self.data.is_empty() {
            return Ok(vec![]);
        }
        let data = self.data.join("\n");
        self.data.clear();
        if data == "[DONE]" {
            return Ok(vec![]);
        }
        let value: Value = serde_json::from_str(&data).map_err(|error| {
            LlmError::new(
                format!("DeepSeek stream returned malformed JSON: {error}"),
                "MALFORMED_RESPONSE",
            )
        })?;
        self.translator.push(&value)
    }
}

/// Native DeepSeek adapter. Credential acquisition is a narrow facade supplied by account/API-key planes.
pub struct DeepSeekAdapter {
    pub provider: String,
    pub display_name: String,
    pub base_url: String,
    pub api_key: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    pub catalog: Vec<DeepSeekModelSpec>,
    pub routes: Vec<LlmConfigurableProvider>,
    pub user_agent: String,
    pub client: reqwest::Client,
}

impl DeepSeekAdapter {
    pub fn new(api_key: Arc<dyn Fn() -> Option<String> + Send + Sync>) -> Self {
        Self {
            provider: PROVIDER_ID.into(),
            display_name: "DeepSeek".into(),
            base_url: PUBLIC_BASE_URL.into(),
            api_key,
            catalog: official_catalog(),
            routes: vec![LlmConfigurableProvider {
                provider: PROVIDER_ID.into(),
                display_name: "DeepSeek".into(),
                settings_ns: "llm".into(),
                settings_path: vec!["providers".into(), PROVIDER_ID.into()],
                declared: Some(true),
                default_base_url: Some(PUBLIC_BASE_URL.into()),
                base_url_env: None,
                native_auth: None,
                error: None,
            }],
            user_agent: "deepseek-harness/0 (+https://github.com/deepseek-ai/deepseek-harness)"
                .into(),
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl LlmAdapter for DeepSeekAdapter {
    fn providers(&self) -> &[LlmConfigurableProvider] {
        &self.routes
    }

    fn provider_info(&self, provider: &str) -> Option<LlmProviderInfo> {
        (provider == self.provider).then(|| LlmProviderInfo {
            id: self.provider.clone(),
            name: self.display_name.clone(),
        })
    }

    async fn discover_models(
        &self,
        request: &LlmModelDiscoveryRequest,
    ) -> Result<Option<Vec<LlmDiscoveredModel>>, LlmError> {
        let base = request
            .base_url
            .clone()
            .unwrap_or_else(|| self.base_url.clone());
        let key = request
            .api_key
            .clone()
            .or_else(|| (self.api_key)())
            .ok_or_else(|| {
                LlmError::new(
                    "DeepSeek model discovery requires an API key",
                    "MISSING_CREDENTIAL",
                )
            })?;
        let response = self
            .client
            .get(format!("{}/models", base.trim_end_matches('/')))
            .bearer_auth(key)
            .header(reqwest::header::USER_AGENT, &self.user_agent)
            .send()
            .await
            .map_err(|error| {
                LlmError::new(
                    format!("DeepSeek model discovery failed: {error}"),
                    "DISCOVERY_FAILED",
                )
            })?;
        if !response.status().is_success() {
            return Err(LlmError::new(
                format!(
                    "DeepSeek model discovery failed with HTTP {}",
                    response.status()
                ),
                "DISCOVERY_FAILED",
            ));
        }
        let value: Value = response.json().await.map_err(|error| {
            LlmError::new(
                format!("DeepSeek model discovery returned malformed JSON: {error}"),
                "MALFORMED_RESPONSE",
            )
        })?;
        let mut models = Vec::new();
        for model in value
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let Some(id) = model
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let official = self.catalog.iter().find(|entry| entry.id == id);
            models.push(LlmDiscoveredModel {
                id: id.into(),
                name: official.map(|entry| entry.display_name.clone()),
                context_window: Some(DEFAULT_MODEL_CONTEXT_WINDOW),
                max_tokens: Some(DEFAULT_MAX_TOKENS),
                input_modalities: Some(if official.is_some_and(|entry| entry.image) {
                    vec![ModelModality::Text, ModelModality::Image]
                } else {
                    vec![ModelModality::Text]
                }),
            });
        }
        Ok(Some(models))
    }

    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        if provider != self.provider {
            return Err(LlmError::new(
                format!("DeepSeek adapter does not own provider \"{provider}\""),
                "NO_ADAPTER",
            ));
        }
        let entry = self.catalog.iter().find(|entry| entry.id == model);
        Ok(LlmResolvedModelInfo {
            provider: provider.into(),
            id: model.into(),
            name: entry
                .map(|entry| entry.display_name.clone())
                .unwrap_or_else(|| model.into()),
            description: entry.and_then(|entry| entry.description.clone()),
            input_modalities: Some(if entry.is_some_and(|entry| entry.image) {
                vec![ModelModality::Text, ModelModality::Image]
            } else {
                vec![ModelModality::Text]
            }),
            badge: None,
            context: Some(LlmModelContext {
                context_window: DEFAULT_MODEL_CONTEXT_WINDOW,
            }),
            default_max_tokens: Some(DEFAULT_MAX_TOKENS),
            reasoning: Some(reasoning_efforts(true, None)),
            system_prompt_update: Some("in-history".into()),
            tool_update: Some(ToolUpdate::AdditionOnly),
        })
    }

    async fn stream(
        &self,
        options: GenerateOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError> {
        let key = (self.api_key)().ok_or_else(|| LlmError::new(format!("llm-deepseek: no API key for provider route \"{}\"; store a DeepSeek API key before using this provider.", self.provider), "MISSING_CREDENTIAL"))?;
        let body = serialize_request_body(&options)?;
        let root = messages_api_root(&self.base_url);
        let url = format!("{root}/messages");
        let response = self
            .client
            .post(url)
            .bearer_auth(key)
            .header(reqwest::header::USER_AGENT, &self.user_agent)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|error| {
                LlmError::new(format!("DeepSeek request failed: {error}"), "TRANSPORT")
            })?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            let code = match status.as_u16() {
                401 | 403 => "AUTH",
                429 => "RATE_LIMIT",
                400 => "INVALID_REQUEST",
                500..=599 => "SERVER",
                _ => "TRANSPORT",
            };
            return Err(LlmError::new(
                format!("DeepSeek request failed with HTTP {status}: {text}"),
                code,
            )
            .status(status.as_u16()));
        }
        let cancellation = options.signal.clone();
        let mut byte_stream = response.bytes_stream();
        let stream = stream! {
            let mut decoder = DeepSeekSseDecoder::default();
            let mut finished = false;
            while let Some(item) = byte_stream.next().await {
                if cancellation.as_ref().is_some_and(|token| token.is_cancelled()) {
                    yield StreamChunk::Finish { reason: FinishReason::Aborted { failure: LlmFailure::new("DeepSeek stream aborted", "ABORTED") }, replay_state: None };
                    finished = true;
                    break;
                }
                match item {
                    Ok(bytes) => {
                        match std::str::from_utf8(&bytes) {
                            Ok(text) => match decoder.push_text(text) {
                                Ok(events) => for chunk in events {
                                    if matches!(chunk, StreamChunk::Finish { .. }) { finished = true; }
                                    yield chunk;
                                    if finished { break; }
                                },
                                Err(error) => {
                                    yield StreamChunk::Finish { reason: FinishReason::Error { failure: error.failure }, replay_state: None };
                                    finished = true;
                                    break;
                                }
                            },
                            Err(_) => {
                                yield StreamChunk::Finish { reason: FinishReason::Error { failure: LlmFailure::new("DeepSeek stream emitted non-UTF8 bytes", "MALFORMED_RESPONSE") }, replay_state: None };
                                finished = true;
                                break;
                            }
                        }
                    }
                    Err(error) => {
                        yield StreamChunk::Finish { reason: FinishReason::Error { failure: LlmFailure::new(format!("DeepSeek stream transport failed: {error}"), "STREAM_CLOSED") }, replay_state: None };
                        finished = true;
                        break;
                    }
                }
                if finished { break; }
            }
            if !finished {
                match decoder.finish() {
                    Ok(events) => {
                        let mut emitted_finish = false;
                        for chunk in events {
                            if matches!(chunk, StreamChunk::Finish { .. }) { emitted_finish = true; }
                            yield chunk;
                        }
                        if !emitted_finish {
                            yield StreamChunk::Finish { reason: FinishReason::Error { failure: LlmFailure::new("DeepSeek stream closed before finish", "STREAM_CLOSED") }, replay_state: None };
                        }
                    }
                    Err(error) => yield StreamChunk::Finish { reason: FinishReason::Error { failure: error.failure }, replay_state: None },
                }
            }
        };
        Ok(Box::pin(stream))
    }
}

/// Exact image budget enforced before request image attachment encoding/offload decisions.
pub fn deepseek_image_budget() -> LlmImageRequestBudget {
    LlmImageRequestBudget {
        representation: ImageBudgetRepresentation::Base64,
        max_bytes: Some(DEFAULT_MAX_INLINE_REQUEST_IMAGE_BYTES),
        max_images: None,
        byte_quantum: Some(DEFAULT_IMAGE_OFFLOAD_BYTE_QUANTUM),
        count_quantum: Some(DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM),
    }
}

/// Validate one exact request image version against DeepSeek's hard per-image cap.
pub fn validate_image_version(image: &RequestImageAttachment) -> Result<(), LlmError> {
    if image.bytes > MAX_IMAGE_BYTES {
        return Err(LlmError::new(
            format!(
                "DeepSeek image {} is {} bytes, exceeding the {} byte per-image limit",
                image.attachment_id, image.bytes, MAX_IMAGE_BYTES
            ),
            "INVALID_REQUEST",
        ));
    }
    Ok(())
}

/// Parse invalid historical tool-call JSON into `{}` rather than rejecting the request.
pub fn parse_tool_arguments_or_empty(arguments: &str) -> Value {
    serde_json::from_str(arguments).unwrap_or_else(|_| invalid_tool_arguments())
}
