//! Migration unit `u087a`: native DeepSeek provider adapter, exact wire serialization, streaming, discovery, and catalog behavior.

use std::collections::{BTreeMap, HashMap};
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
                        | ContentBlock::ToolRemoval { .. } => {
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

/// Serialize request body with exact OpenAI-compatible/DeepSeek extension fields.
pub fn serialize_request_body(options: &GenerateOptions) -> Result<Value, LlmError> {
    let mut body = Map::new();
    body.insert("model".into(), json!(options.model));
    body.insert(
        "messages".into(),
        json!(serialize_messages(
            &options.messages,
            options.system.as_deref()
        )?),
    );
    body.insert("stream".into(), json!(true));
    body.insert("stream_options".into(), json!({"include_usage":true}));
    if let Some(temperature) = options.temperature {
        body.insert("temperature".into(), json!(temperature));
    }
    if let Some(max_tokens) = options.max_tokens {
        body.insert("max_tokens".into(), json!(max_tokens));
    }
    if let Some(stop) = &options.stop {
        body.insert("stop".into(), json!(stop));
    }
    if let Some(tools) = &options.tools {
        body.insert("tools".into(), json!(tools.iter().map(|tool| json!({
            "type":"function",
            "function":{"name":tool.name,"description":tool.description,"parameters":tool.parameters}
        })).collect::<Vec<_>>()));
    }
    if let Some(effort) = &options.reasoning_effort {
        body.insert("reasoning_effort".into(), json!(effort));
    }
    Ok(Value::Object(body))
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

/// Stateful SSE data-line decoder preserving multiline events and `[DONE]` termination.
#[derive(Default)]
pub struct DeepSeekSseDecoder {
    buffer: String,
    data: Vec<String>,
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
                    chunks.extend(translate_deepseek_event(&value));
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
        Ok(translate_deepseek_event(&value))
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
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let response = self
            .client
            .post(url)
            .bearer_auth(key)
            .header(reqwest::header::USER_AGENT, &self.user_agent)
            .header(reqwest::header::ACCEPT, "text/event-stream")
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
