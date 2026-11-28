//! Canonical provider-neutral LLM vocabulary and exact JSON wire shapes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable identity carried by one message across inbox, log, and model-request boundaries.
pub type MessageId = String;
/// Correlates a model-issued tool call with its result.
pub type ToolCallId = String;
/// Provider-issued request identifier retained for diagnostics.
pub type ProviderRequestId = String;
/// Identity of one model streaming attempt.
pub type LlmAttemptId = String;
/// Adapter-owned identifier for one selectable reasoning effort.
pub type ReasoningEffortId = String;

/// Serializable provider or transport failure facts; policy decides retryability.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmFailure {
    pub message: String,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_retry_after_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<ProviderRequestId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offload_images: Option<u64>,
}

impl LlmFailure {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
            status: None,
            provider_retry_after_ms: None,
            request_id: None,
            offload_images: None,
        }
    }
}

/// Durable raster image metadata owned by the attachment service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Durable verbatim file metadata owned by the attachment service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub attachment_id: String,
    pub bytes: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
}

/// Exact encoded request image version.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestImageAttachment {
    pub attachment_id: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
}

/// Merge-extensible model content. Unknown future blocks are retained losslessly.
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
        offloaded: Option<bool>,
    },
    File {
        attachment: FileAttachmentRef,
    },
    ToolCall {
        id: ToolCallId,
        name: String,
        arguments: String,
    },
    ToolAddition {
        tool_name: String,
    },
    ToolRemoval {
        tool_name: String,
    },
    Other(Value),
}

impl Serialize for ContentBlock {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::Text { text } => serde_json::json!({"type":"text","text":text}),
            Self::Reasoning { text } => serde_json::json!({"type":"reasoning","text":text}),
            Self::Image {
                attachment,
                offloaded,
            } => {
                let mut value = serde_json::json!({"type":"image","attachment":attachment});
                if let Some(offloaded) = offloaded {
                    value["offloaded"] = serde_json::json!(offloaded);
                }
                value
            }
            Self::File { attachment } => serde_json::json!({"type":"file","attachment":attachment}),
            Self::ToolCall {
                id,
                name,
                arguments,
            } => serde_json::json!({"type":"tool-call","id":id,"name":name,"arguments":arguments}),
            Self::ToolAddition { tool_name } => {
                serde_json::json!({"type":"tool-addition","toolName":tool_name})
            }
            Self::ToolRemoval { tool_name } => {
                serde_json::json!({"type":"tool-removal","toolName":tool_name})
            }
            Self::Other(value) => value.clone(),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let error =
            |message: &str| serde::de::Error::custom(format!("invalid content block: {message}"));
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let string = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        match kind {
            "text" => Ok(Self::Text {
                text: string("text").ok_or_else(|| error("text requires text"))?,
            }),
            "reasoning" => Ok(Self::Reasoning {
                text: string("text").ok_or_else(|| error("reasoning requires text"))?,
            }),
            "image" => Ok(Self::Image {
                attachment: serde_json::from_value(
                    value
                        .get("attachment")
                        .cloned()
                        .ok_or_else(|| error("image requires attachment"))?,
                )
                .map_err(serde::de::Error::custom)?,
                offloaded: value.get("offloaded").and_then(Value::as_bool),
            }),
            "file" => Ok(Self::File {
                attachment: serde_json::from_value(
                    value
                        .get("attachment")
                        .cloned()
                        .ok_or_else(|| error("file requires attachment"))?,
                )
                .map_err(serde::de::Error::custom)?,
            }),
            "tool-call" => Ok(Self::ToolCall {
                id: string("id").ok_or_else(|| error("tool-call requires id"))?,
                name: string("name").ok_or_else(|| error("tool-call requires name"))?,
                arguments: string("arguments")
                    .ok_or_else(|| error("tool-call requires arguments"))?,
            }),
            "tool-addition" => Ok(Self::ToolAddition {
                tool_name: string("toolName")
                    .ok_or_else(|| error("tool-addition requires toolName"))?,
            }),
            "tool-removal" => Ok(Self::ToolRemoval {
                tool_name: string("toolName")
                    .ok_or_else(|| error("tool-removal requires toolName"))?,
            }),
            _ => Ok(Self::Other(value)),
        }
    }
}

impl ContentBlock {
    pub fn block_type(&self) -> &str {
        match self {
            Self::Text { .. } => "text",
            Self::Reasoning { .. } => "reasoning",
            Self::Image { .. } => "image",
            Self::File { .. } => "file",
            Self::ToolCall { .. } => "tool-call",
            Self::ToolAddition { .. } => "tool-addition",
            Self::ToolRemoval { .. } => "tool-removal",
            Self::Other(value) => value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text } | Self::Reasoning { text } => Some(text),
            _ => None,
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image { .. })
    }
    pub fn is_file(&self) -> bool {
        matches!(self, Self::File { .. })
    }

    pub fn as_image(&self) -> Option<(&ImageAttachmentRef, bool)> {
        match self {
            Self::Image {
                attachment,
                offloaded,
            } => Some((attachment, *offloaded == Some(true))),
            _ => None,
        }
    }

    pub fn as_file(&self) -> Option<&FileAttachmentRef> {
        match self {
            Self::File { attachment } => Some(attachment),
            _ => None,
        }
    }
}

/// Why a model response stopped. Unknown provider-specific reasons are preserved.
#[derive(Clone, Debug, PartialEq)]
pub enum FinishReason {
    Stop,
    ToolCalls,
    MaxTokens,
    Aborted { failure: LlmFailure },
    Error { failure: LlmFailure },
    Other(Value),
}

impl Serialize for FinishReason {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::Stop => serde_json::json!({"kind":"stop"}),
            Self::ToolCalls => serde_json::json!({"kind":"tool-calls"}),
            Self::MaxTokens => serde_json::json!({"kind":"max-tokens"}),
            Self::Aborted { failure } => serde_json::json!({"kind":"aborted","failure":failure}),
            Self::Error { failure } => serde_json::json!({"kind":"error","failure":failure}),
            Self::Other(value) => value.clone(),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FinishReason {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let failure = || {
            value
                .get("failure")
                .cloned()
                .and_then(|failure| serde_json::from_value(failure).ok())
        };
        match value.get("kind").and_then(Value::as_str) {
            Some("stop") => Ok(Self::Stop),
            Some("tool-calls") => Ok(Self::ToolCalls),
            Some("max-tokens") => Ok(Self::MaxTokens),
            Some("aborted") => Ok(Self::Aborted {
                failure: failure()
                    .ok_or_else(|| serde::de::Error::custom("aborted finish requires failure"))?,
            }),
            Some("error") => Ok(Self::Error {
                failure: failure()
                    .ok_or_else(|| serde::de::Error::custom("error finish requires failure"))?,
            }),
            _ => Ok(Self::Other(value)),
        }
    }
}

impl Default for FinishReason {
    fn default() -> Self {
        Self::Stop
    }
}

impl FinishReason {
    pub fn kind(&self) -> &str {
        match self {
            Self::Stop => "stop",
            Self::ToolCalls => "tool-calls",
            Self::MaxTokens => "max-tokens",
            Self::Aborted { .. } => "aborted",
            Self::Error { .. } => "error",
            Self::Other(value) => value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        }
    }
}

/// Token accounting for one model call. Counts are disjoint.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

impl TokenUsage {
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens
            + self.cache_read_tokens.unwrap_or(0)
            + self.cache_write_tokens.unwrap_or(0)
    }

    pub fn accounted_total(&self) -> u64 {
        self.prompt_tokens() + self.output_tokens
    }
}

/// Request price of one ordered image occurrence.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmImageRequestPrice {
    pub visual_tokens: u64,
    pub text: String,
}

/// Display metadata for one registered provider route.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LlmProviderInfo {
    pub id: String,
    pub name: String,
}

/// Provider model modality.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ModelModality {
    Text,
    Image,
}

impl ModelModality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }
}

/// Authentication a provider route performs without a credential reference.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LlmNativeAuth {
    pub env: Vec<String>,
    pub oauth: bool,
}

/// One provider route an adapter plugin can activate through configuration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmConfigurableProvider {
    pub provider: String,
    pub display_name: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "defaultBaseURL")]
    pub default_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURLEnv")]
    pub base_url_env: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_auth: Option<LlmNativeAuth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Draft endpoint interrogation.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelDiscoveryRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// One model an endpoint reports about itself.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmDiscoveredModel {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LlmModelBadgeTone {
    Neutral,
    Info,
    Success,
    Warning,
}

/// Localized text: either one literal or a lowercase-language map requiring `en`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum LocalizedText {
    Literal(String),
    Map(std::collections::BTreeMap<String, String>),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LlmModelBadge {
    pub text: LocalizedText,
    pub tone: LlmModelBadgeTone,
}

/// One adapter-discovered model.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelInfo {
    pub provider: String,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelContext {
    pub context_window: u64,
}

/// Request-image budget one exact image-capable route enforces.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LlmImageRequestBudget {
    pub representation: ImageBudgetRepresentation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_images: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_quantum: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count_quantum: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImageBudgetRepresentation {
    Raw,
    Base64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LlmReasoningEffortInfo {
    pub id: ReasoningEffortId,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelReasoningInfo {
    pub efforts: Vec<LlmReasoningEffortInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<ReasoningEffortId>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename = "in-history")]
pub struct SystemPromptUpdateInHistory;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ToolUpdate {
    InHistory,
    AdditionOnly,
}

impl ToolUpdate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InHistory => "in-history",
            Self::AdditionOnly => "addition-only",
        }
    }
}

/// Exact-route model metadata resolved by its owning adapter.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmResolvedModelInfo {
    pub provider: String,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<LlmModelContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<LlmModelReasoningInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<ToolUpdate>,
}

/// Adapter-private replay state.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReplayEnvelope {
    pub response: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Value>>,
}

/// Raw streaming protocol emitted by adapters.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum StreamChunk {
    #[serde(rename = "block-start")]
    BlockStart {
        index: usize,
        #[serde(rename = "blockType")]
        block_type: String,
    },
    #[serde(rename = "text-delta")]
    TextDelta { index: usize, text: String },
    #[serde(rename = "reasoning-delta")]
    ReasoningDelta { index: usize, text: String },
    #[serde(rename = "tool-call-delta")]
    ToolCallDelta {
        index: usize,
        id: ToolCallId,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "argumentsDelta")]
        arguments_delta: String,
    },
    #[serde(rename = "block-end")]
    BlockEnd { index: usize, block: ContentBlock },
    #[serde(rename = "usage")]
    Usage { usage: TokenUsage },
    #[serde(rename = "finish")]
    Finish {
        reason: FinishReason,
        #[serde(skip_serializing_if = "Option::is_none", rename = "replayState")]
        replay_state: Option<ReplayEnvelope>,
    },
}

impl StreamChunk {
    pub fn chunk_type(&self) -> &'static str {
        match self {
            Self::BlockStart { .. } => "block-start",
            Self::TextDelta { .. } => "text-delta",
            Self::ReasoningDelta { .. } => "reasoning-delta",
            Self::ToolCallDelta { .. } => "tool-call-delta",
            Self::BlockEnd { .. } => "block-end",
            Self::Usage { .. } => "usage",
            Self::Finish { .. } => "finish",
        }
    }
}

/// JSON-schema description of a tool, as sent to the model.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolSchema {
    #[serde(skip_serializing_if = "Option::is_none", rename = "deferLoading")]
    pub defer_loading: Option<bool>,
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Map<String, Value>,
}

/// Ordered tool history since the last declaration reset.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ToolHistory {
    pub tools: Vec<ToolSchema>,
    pub updates: Vec<ToolHistoryUpdate>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolHistoryUpdate {
    pub message_id: MessageId,
    pub additions: Vec<ToolSchema>,
}
