//! Provider-neutral model vocabulary and wire-compatible serde forms.

use dsh_attachment_attachment::units::u009a::{FileAttachmentRef, ImageAttachmentRef};
use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use dsh_prelude::serde_json::{Map, Value};

macro_rules! branded_string {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, TypeValidationError> {
                let value = value.into();
                if value.is_empty() {
                    return Err(TypeValidationError::Empty(stringify!($name)));
                }
                Ok(Self(value))
            }

            /// Construct from an already validated durable/wire value. Brands are
            /// compile-time identities in Rust, so no runtime marker is attached.
            pub fn trusted(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str { &self.0 }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
        }
    };
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TypeValidationError {
    #[error("{0} must be a non-empty string")]
    Empty(&'static str),
}

branded_string!(MessageId);
branded_string!(ToolCallId);
branded_string!(ProviderRequestId);
branded_string!(LlmAttemptId);
branded_string!(ReasoningEffortId);
branded_string!(SessionId);

/// Serializable provider or transport failure facts; policy decides retryability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmFailure {
    pub message: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_retry_after_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<ProviderRequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offload_images: Option<u32>,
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

    pub fn validate(&self) -> Result<(), TypeValidationError> {
        if self.message.is_empty() || self.code.is_empty() {
            return Err(TypeValidationError::Empty("LlmFailure message/code"));
        }
        if let Some(status) = self.status {
            if !(100..=599).contains(&status) {
                return Err(TypeValidationError::Empty("LlmFailure status range"));
            }
        }
        if self.provider_retry_after_ms.is_some_and(|value| !value.is_finite() || value <= 0.0) {
            return Err(TypeValidationError::Empty("LlmFailure providerRetryAfterMs"));
        }
        Ok(())
    }
}

/// Merge-extensible model content block. Unknown plugin blocks round-trip
/// losslessly as `Unknown`; consumers switch on known variants and fall through.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBlock {
    Text { text: String },
    Reasoning { text: String },
    Image { attachment: ImageAttachmentRef, offloaded: bool },
    File { attachment: FileAttachmentRef },
    ToolCall { id: ToolCallId, name: String, arguments: String },
    ToolAddition { tool_name: String },
    ToolRemoval { tool_name: String },
    Unknown(Value),
}

impl ContentBlock {
    pub fn kind(&self) -> &str {
        match self {
            Self::Text { .. } => "text",
            Self::Reasoning { .. } => "reasoning",
            Self::Image { .. } => "image",
            Self::File { .. } => "file",
            Self::ToolCall { .. } => "tool-call",
            Self::ToolAddition { .. } => "tool-addition",
            Self::ToolRemoval { .. } => "tool-removal",
            Self::Unknown(value) => value.get("type").and_then(Value::as_str).unwrap_or("unknown"),
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text } | Self::Reasoning { text } => Some(text),
            _ => None,
        }
    }
}

fn object_with_type(kind: &str) -> Map<String, Value> {
    let mut object = Map::new();
    object.insert("type".to_owned(), Value::String(kind.to_owned()));
    object
}

impl Serialize for ContentBlock {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = object_with_type(self.kind());
        match self {
            Self::Text { text } | Self::Reasoning { text } => {
                object.insert("text".to_owned(), Value::String(text.clone()));
            }
            Self::Image { attachment, offloaded } => {
                object.insert("attachment".to_owned(), dsh_prelude::serde_json::to_value(attachment).map_err(dsh_prelude::serde::ser::Error::custom)?);
                if *offloaded {
                    object.insert("offloaded".to_owned(), Value::Bool(true));
                }
            }
            Self::File { attachment } => {
                object.insert("attachment".to_owned(), dsh_prelude::serde_json::to_value(attachment).map_err(dsh_prelude::serde::ser::Error::custom)?);
            }
            Self::ToolCall { id, name, arguments } => {
                object.insert("id".to_owned(), Value::String(id.to_string()));
                object.insert("name".to_owned(), Value::String(name.clone()));
                object.insert("arguments".to_owned(), Value::String(arguments.clone()));
            }
            Self::ToolAddition { tool_name } | Self::ToolRemoval { tool_name } => {
                object.insert("toolName".to_owned(), Value::String(tool_name.clone()));
            }
            Self::Unknown(value) => return value.serialize(serializer),
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        fn field(value: &Value, name: &str) -> Result<Value, String> {
            value.get(name).cloned().ok_or_else(|| format!("content block is missing {name}"))
        }
        fn string(value: &Value, name: &str) -> Result<String, String> {
            field(value, name)?.as_str().map(str::to_owned).ok_or_else(|| format!("content block field {name} must be a string"))
        }
        fn decode<T: for<'a> Deserialize<'a>>(value: &Value, name: &str) -> Result<T, String> {
            dsh_prelude::serde_json::from_value(field(value, name)?).map_err(|error| format!("content block field {name}: {error}"))
        }
        (match kind {
            "text" => string(&value, "text").map(|text| Self::Text { text }),
            "reasoning" => string(&value, "text").map(|text| Self::Reasoning { text }),
            "image" => decode::<ImageAttachmentRef>(&value, "attachment").map(|attachment| Self::Image {
                attachment,
                offloaded: value.get("offloaded") == Some(&Value::Bool(true)),
            }),
            "file" => decode::<FileAttachmentRef>(&value, "attachment").map(|attachment| Self::File { attachment }),
            "tool-call" => (|| {
                Ok(Self::ToolCall {
                    id: ToolCallId::trusted(string(&value, "id")?),
                    name: string(&value, "name")?,
                    arguments: string(&value, "arguments")?,
                })
            })(),
            "tool-addition" => string(&value, "toolName").map(|tool_name| Self::ToolAddition { tool_name }),
            "tool-removal" => string(&value, "toolName").map(|tool_name| Self::ToolRemoval { tool_name }),
            _ => Ok(Self::Unknown(value)),
        }).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Why a model response stopped. Unknown extension reasons round-trip through `Other`.
#[derive(Debug, Clone, PartialEq)]
pub enum FinishReason {
    Stop,
    ToolCalls,
    MaxTokens,
    Aborted { failure: LlmFailure },
    Error { failure: LlmFailure },
    Other(Value),
}

impl FinishReason {
    pub fn kind(&self) -> &str {
        match self {
            Self::Stop => "stop",
            Self::ToolCalls => "tool-calls",
            Self::MaxTokens => "max-tokens",
            Self::Aborted { .. } => "aborted",
            Self::Error { .. } => "error",
            Self::Other(value) => value.get("kind").and_then(Value::as_str).unwrap_or("unknown"),
        }
    }
}

impl Serialize for FinishReason {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = Map::new();
        object.insert("kind".to_owned(), Value::String(self.kind().to_owned()));
        match self {
            Self::Aborted { failure } | Self::Error { failure } => {
                object.insert("failure".to_owned(), dsh_prelude::serde_json::to_value(failure).map_err(dsh_prelude::serde::ser::Error::custom)?);
            }
            Self::Other(value) => return value.serialize(serializer),
            _ => {}
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FinishReason {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
        let failure = || {
            dsh_prelude::serde_json::from_value::<LlmFailure>(value.get("failure").cloned().unwrap_or(Value::Null))
                .map_err(dsh_prelude::serde::de::Error::custom)
        };
        match kind {
            "stop" => Ok(Self::Stop),
            "tool-calls" => Ok(Self::ToolCalls),
            "max-tokens" => Ok(Self::MaxTokens),
            "aborted" => failure().map(|failure| Self::Aborted { failure }),
            "error" => failure().map(|failure| Self::Error { failure }),
            _ => Ok(Self::Other(value)),
        }
    }
}

/// Disjoint token accounting for one model call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmImageRequestPrice {
    pub visual_tokens: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmProviderInfo {
    pub id: String,
    pub name: String,
}

pub type ModelModality = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmConfigurableProvider {
    pub provider: String,
    pub display_name: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_url_env: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_auth: Option<LlmNativeAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmNativeAuth {
    pub env: Vec<String>,
    pub oauth: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelDiscoveryRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmDiscoveredModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmModelBadge {
    pub text: Value,
    pub tone: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelInfo {
    pub provider: String,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelContext {
    pub context_window: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmImageRequestBudget {
    pub representation: ImageBudgetRepresentation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_images: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_quantum: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_quantum: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageBudgetRepresentation { Raw, Base64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmReasoningEffortInfo {
    pub id: ReasoningEffortId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelReasoningInfo {
    pub efforts: Vec<LlmReasoningEffortInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<ReasoningEffortId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemPromptUpdate { #[serde(rename = "in-history")] InHistory }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolUpdate {
    #[serde(rename = "in-history")] InHistory,
    #[serde(rename = "addition-only")] AdditionOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmResolvedModelInfo {
    #[serde(flatten)]
    pub info: LlmModelInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<LlmModelContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<LlmModelReasoningInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<SystemPromptUpdate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<ToolUpdate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayEnvelope {
    pub response: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Value>>,
}

/// Raw streaming protocol emitted by adapters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StreamChunk {
    #[serde(rename = "block-start")]
    BlockStart { index: usize, #[serde(rename = "blockType")] block_type: String },
    #[serde(rename = "text-delta")]
    TextDelta { index: usize, text: String },
    #[serde(rename = "reasoning-delta")]
    ReasoningDelta { index: usize, text: String },
    #[serde(rename = "tool-call-delta")]
    ToolCallDelta {
        index: usize,
        id: ToolCallId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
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
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "replayState")]
        replay_state: Option<ReplayEnvelope>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSchema {
    #[serde(default, skip_serializing_if = "is_not_true")]
    pub defer_loading: bool,
    pub name: String,
    pub description: String,
    pub parameters: Map<String, Value>,
}

fn is_not_true(value: &bool) -> bool { !*value }

impl ToolSchema {
    pub fn immediate(mut self) -> Self {
        self.defer_loading = false;
        self
    }

    pub fn deferred(mut self) -> Self {
        self.defer_loading = true;
        self
    }
}

/// One resolved addition series in a folded tool history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolHistoryUpdate {
    pub message_id: MessageId,
    pub additions: Vec<ToolSchema>,
}

/// Logged tool declarations and update identities since the last declaration reset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolHistory {
    pub tools: Vec<ToolSchema>,
    pub updates: Vec<ToolHistoryUpdate>,
}

/// A fully assembled single model request. Cancellation is runtime-owned and
/// therefore deliberately outside the serializable request value.
#[derive(Debug, Clone, PartialEq)]
pub struct GenerateOptions {
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<ReasoningEffortId>,
    pub messages: Vec<crate::units::u085a::message::RequestMessage>,
    pub system: Option<String>,
    pub tools: Option<Vec<ToolSchema>>,
    pub tool_history: Option<ToolHistory>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub stop: Option<Vec<String>>,
    pub session_id: Option<SessionId>,
    pub purpose: Option<String>,
}
