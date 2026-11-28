//! Migration unit `u084a`: pi-ai provider metadata, image policy, prefix binding, catalogs, and stream translation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use dsh_llm_llm::units::u085a::{
    ContentBlock, FinishReason, LlmError, LlmFailure, LlmModelInfo, ModelModality, StreamChunk,
    TokenUsage,
};

pub const DEFAULT_REQUEST_IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// Generated pi-ai provider defaults. The table is intentionally data-driven and can be extended
/// without logic changes; ordering follows upstream generated provider data.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiProviderInfo {
    pub id: String,
    pub env: Vec<String>,
    pub default_base_url: Option<String>,
}

pub fn provider_data() -> BTreeMap<&'static str, PiAiProviderInfo> {
    let entries = [
        (
            "anthropic",
            vec![
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_OAUTH_TOKEN",
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_FEDERATION_RULE_ID",
                "ANTHROPIC_ORGANIZATION_ID",
                "ANTHROPIC_IDENTITY_TOKEN_FILE",
                "ANTHROPIC_SERVICE_ACCOUNT_ID",
                "ANTHROPIC_WORKSPACE_ID",
            ],
            Some("https://api.anthropic.com"),
        ),
        (
            "openai",
            vec!["OPENAI_API_KEY"],
            Some("https://api.openai.com/v1"),
        ),
        (
            "deepseek",
            vec!["DEEPSEEK_API_KEY"],
            Some("https://api.deepseek.com"),
        ),
        (
            "google",
            vec!["GEMINI_API_KEY"],
            Some("https://generativelanguage.googleapis.com/v1beta"),
        ),
        ("xai", vec!["XAI_API_KEY"], Some("https://api.x.ai/v1")),
        (
            "groq",
            vec!["GROQ_API_KEY"],
            Some("https://api.groq.com/openai/v1"),
        ),
        (
            "mistral",
            vec!["MISTRAL_API_KEY"],
            Some("https://api.mistral.ai/v1"),
        ),
        (
            "openrouter",
            vec!["OPENROUTER_API_KEY"],
            Some("https://openrouter.ai/api/v1"),
        ),
        ("azure-openai", vec!["AZURE_OPENAI_API_KEY"], Some("")),
        (
            "bedrock",
            vec![
                "AWS_ACCESS_KEY_ID",
                "AWS_SECRET_ACCESS_KEY",
                "AWS_SESSION_TOKEN",
            ],
            Some(""),
        ),
    ];
    entries
        .into_iter()
        .map(|(id, env, url)| {
            (
                id,
                PiAiProviderInfo {
                    id: id.into(),
                    env: env.into_iter().map(str::to_owned).collect(),
                    default_base_url: url.filter(|url| !url.is_empty()).map(str::to_owned),
                },
            )
        })
        .collect()
}

/// Adapter-facing image resize profile.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiImageProfile {
    pub max_request_image_bytes: u64,
    pub request_image_budget_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_image_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiResizePolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
}

/// Exact pi-ai image byte-budget arithmetic: reserve base64 expansion before encoding.
pub fn max_image_bytes(
    profile: PiAiImageProfile,
    resize: Option<PiAiResizePolicy>,
) -> Result<u64, LlmError> {
    if profile.max_request_image_bytes == 0 || profile.request_image_budget_count == 0 {
        return Err(LlmError::new(
            "pi-ai image byte budget must have positive request bytes and occurrence count",
            "INVALID_CONFIG",
        ));
    }
    let catalog_bytes = resize
        .and_then(|resize| resize.max_bytes)
        .map(|bytes| bytes / 4 * 3);
    let allocated_bytes =
        profile.max_request_image_bytes / profile.request_image_budget_count / 4 * 3;
    let max = allocated_bytes.min(
        profile
            .max_image_bytes
            .or(catalog_bytes)
            .unwrap_or(DEFAULT_REQUEST_IMAGE_MAX_BYTES),
    );
    if max < 1 {
        return Err(LlmError::new(
            "pi-ai image byte budget cannot encode a nonempty base64 image; increase the image byte limits.",
            "INVALID_CONFIG",
        ));
    }
    Ok(max)
}

pub const DIGEST_SEED: &str = "dsh-llm-pi-ai/prefix-binding/v1";

fn chain(previous: &str, value: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(previous.as_bytes());
    hasher.update([0]);
    hasher.update(
        serde_json::to_string(value)
            .unwrap_or_else(|_| "null".into())
            .as_bytes(),
    );
    format!("{:x}", hasher.finalize())
}

/// Stable digest binding system prompt, tools, and exact messages to signed thinking.
pub fn prefix_digest(system: Option<&str>, tools: &Value, messages: &[Value]) -> String {
    let mut digest = DIGEST_SEED.to_owned();
    digest = chain(&digest, &json!(system));
    digest = chain(&digest, tools);
    for message in messages {
        digest = chain(&digest, message)
    }
    digest
}

/// Attach or strip Anthropic signed-thinking binding metadata according to exact prefix state.
pub fn bind_signed_thinking(
    messages: &mut [Value],
    digest: &str,
    manual_thinking: bool,
    final_open_tool_round: bool,
) {
    let message_count = messages.len();
    for (index, message) in messages.iter_mut().enumerate() {
        let is_assistant = message.get("role").and_then(Value::as_str) == Some("assistant");
        if !is_assistant {
            continue;
        }
        let stale = message.get("prefixDigest").and_then(Value::as_str) != Some(digest);
        let last = index + 1 == message_count;
        if stale && !(last && final_open_tool_round && manual_thinking) {
            if let Some(object) = message.as_object_mut() {
                object.remove("thinkingSignature");
                object.remove("prefixDigest");
            }
        } else if let Some(object) = message.as_object_mut() {
            object.insert("prefixDigest".into(), Value::String(digest.into()));
        }
    }
}

/// pi-ai API family used to interpret upstream chunks.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PiAiApi {
    OpenaiCompletions,
    OpenaiResponses,
    AnthropicMessages,
    GoogleGenerativeAi,
}

/// OpenAI-compatible usage JSON to disjoint canonical usage.
pub fn translate_usage(value: &Value) -> Option<TokenUsage> {
    let object = value.as_object()?;
    let input = object
        .get("prompt_tokens")
        .or_else(|| object.get("input_tokens"))?
        .as_u64()?;
    let output = object
        .get("completion_tokens")
        .or_else(|| object.get("output_tokens"))?
        .as_u64()?;
    let cache_read = object
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let reasoning = object
        .get("completion_tokens_details")
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    Some(TokenUsage {
        input_tokens: input.saturating_sub(cache_read.unwrap_or(0)),
        output_tokens: output,
        total_tokens: object.get("total_tokens").and_then(Value::as_u64),
        cache_read_tokens: cache_read,
        cache_write_tokens: None,
        reasoning_tokens: reasoning,
    })
}

fn finish_reason(reason: Option<&str>) -> FinishReason {
    match reason {
        Some("length") | Some("max_tokens") => FinishReason::MaxTokens,
        Some("tool_calls") | Some("tool_use") => FinishReason::ToolCalls,
        _ => FinishReason::Stop,
    }
}

/// Translate one upstream OpenAI/Anthropic-style JSON event into canonical chunks.
/// Unknown events are ignored by the adapter boundary after provider-specific filtering.
pub fn translate_event(api: PiAiApi, event: &Value) -> Vec<StreamChunk> {
    let mut out = Vec::new();
    if let Some(usage) = event.get("usage").and_then(translate_usage) {
        out.push(StreamChunk::Usage { usage })
    }
    match api {
        PiAiApi::OpenaiCompletions | PiAiApi::OpenaiResponses => {
            if let Some(choices) = event.get("choices").and_then(Value::as_array) {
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
                                let id = call
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                let name = call
                                    .get("function")
                                    .and_then(|f| f.get("name"))
                                    .and_then(Value::as_str)
                                    .map(str::to_owned);
                                let args = call
                                    .get("function")
                                    .and_then(|f| f.get("arguments"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                if !id.is_empty() || !args.is_empty() {
                                    out.push(StreamChunk::ToolCallDelta {
                                        index,
                                        id,
                                        name,
                                        arguments_delta: args.into(),
                                    });
                                }
                            }
                        }
                    }
                    if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                        out.push(StreamChunk::Finish {
                            reason: finish_reason(Some(reason)),
                            replay_state: None,
                        });
                    }
                }
            }
        }
        PiAiApi::AnthropicMessages => match event.get("type").and_then(Value::as_str) {
            Some("content_block_start") => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let kind = event
                    .get("content_block")
                    .and_then(|block| block.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("text");
                let block_type = match kind {
                    "thinking" => "reasoning",
                    "tool_use" => "tool-call",
                    other => other,
                };
                out.push(StreamChunk::BlockStart {
                    index,
                    block_type: block_type.into(),
                });
            }
            Some("content_block_delta") => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str) {
                            out.push(StreamChunk::TextDelta {
                                index,
                                text: text.into(),
                            })
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                            out.push(StreamChunk::ReasoningDelta {
                                index,
                                text: text.into(),
                            })
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(args) = delta.get("partial_json").and_then(Value::as_str) {
                            out.push(StreamChunk::ToolCallDelta {
                                index,
                                id: format!("toolu-{index}"),
                                name: None,
                                arguments_delta: args.into(),
                            })
                        }
                    }
                    _ => {}
                }
            }
            Some("message_delta") => {
                let reason = event
                    .get("delta")
                    .and_then(|delta| delta.get("stop_reason"))
                    .and_then(Value::as_str);
                if reason.is_some() {
                    out.push(StreamChunk::Finish {
                        reason: finish_reason(reason),
                        replay_state: None,
                    })
                }
            }
            _ => {}
        },
        PiAiApi::GoogleGenerativeAi => {
            if let Some(parts) = event
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                for (index, part) in parts.iter().enumerate() {
                    if let Some(text) = part
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                    {
                        out.push(StreamChunk::TextDelta {
                            index,
                            text: text.into(),
                        })
                    }
                }
            }
        }
    }
    out
}

/// Generic catalog entry helper for pi-ai providers.
pub fn model_info(provider: &str, id: &str, name: &str, image: bool) -> LlmModelInfo {
    LlmModelInfo {
        provider: provider.into(),
        id: id.into(),
        name: name.into(),
        description: None,
        input_modalities: Some(if image {
            vec![ModelModality::Text, ModelModality::Image]
        } else {
            vec![ModelModality::Text]
        }),
        badge: None,
    }
}

/// Normalize upstream errors with provider diagnostics retained in the message.
pub fn pi_ai_error(message: impl Into<String>) -> LlmFailure {
    LlmFailure::new(message, "PI_AI_ERROR")
}

/// Extract text parts from canonical content for provider serializers.
pub fn canonical_text_parts(content: &[ContentBlock]) -> Vec<String> {
    content
        .iter()
        .filter_map(|block| block.text().map(str::to_owned))
        .collect()
}
