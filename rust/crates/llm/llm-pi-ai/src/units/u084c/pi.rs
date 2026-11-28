//! Structural pi-ai vocabulary used by the migration units.
//!
//! The TypeScript adapter delegates inference to pi-ai. The Rust rewrite keeps
//! the same durable and request-adjacent value shapes here while protocol
//! dispatch is integrated behind the provider seam. Optional fields use
//! pi-ai's camelCase wire spelling and unknown object members are retained.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Api = String;
pub type ProviderId = String;
pub type ModelThinkingLevel = String;

pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiCost {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
}

impl PiCost {
    pub fn zero() -> Self {
        Self {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            total: Some(0.0),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total_tokens: u64,
    pub cost: PiCost,
}

impl PiUsage {
    pub fn zero() -> Self {
        Self {
            input: 0,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            total_tokens: 0,
            cost: PiCost::zero(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum PiAssistantContent {
    #[serde(rename = "text")]
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none", rename = "textSignature")]
        text_signature: Option<String>,
    },
    #[serde(rename = "thinking")]
    Thinking {
        thinking: String,
        #[serde(skip_serializing_if = "Option::is_none", rename = "thinkingSignature")]
        thinking_signature: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        redacted: Option<bool>,
    },
    #[serde(rename = "toolCall")]
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
        #[serde(skip_serializing_if = "Option::is_none", rename = "thoughtSignature")]
        thought_signature: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        namespace: Option<String>,
    },
}

impl PiAssistantContent {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Thinking { .. } => "thinking",
            Self::ToolCall { .. } => "toolCall",
        }
    }

    pub fn signed(&self) -> bool {
        match self {
            Self::Thinking {
                thinking_signature,
                redacted,
                ..
            } => {
                *redacted == Some(true)
                    || thinking_signature.as_deref().is_some_and(|s| !s.is_empty())
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAssistantMessage {
    pub role: String,
    pub content: Vec<PiAssistantContent>,
    pub api: Api,
    pub provider: ProviderId,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "responseModel")]
    pub response_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "responseId")]
    pub response_id: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "providerThinkingLevel"
    )]
    pub provider_thinking_level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "thinkingLevel")]
    pub thinking_level: Option<String>,
    pub usage: PiUsage,
    #[serde(rename = "stopReason")]
    pub stop_reason: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "errorMessage")]
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "rawStopReason")]
    pub raw_stop_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "endTurn")]
    pub end_turn: Option<bool>,
    pub timestamp: f64,
    #[serde(skip_serializing_if = "Option::is_none", rename = "durationMs")]
    pub duration_ms: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PiAssistantMessage {
    pub fn foreign(provider: String, model: String, content: Vec<PiAssistantContent>) -> Self {
        let has_tool = content
            .iter()
            .any(|block| matches!(block, PiAssistantContent::ToolCall { .. }));
        Self {
            role: "assistant".into(),
            content,
            api: "dsh-foreign".into(),
            provider,
            model,
            response_model: None,
            response_id: None,
            provider_thinking_level: None,
            thinking_level: None,
            usage: PiUsage::zero(),
            stop_reason: if has_tool { "toolUse" } else { "stop" }.into(),
            error_message: None,
            raw_stop_reason: None,
            end_turn: None,
            timestamp: 0.0,
            duration_ms: None,
            extra: Map::new(),
        }
    }

    /// pi-ai's own usage-based context-overflow heuristic: non-error output
    /// whose input plus output fills the configured window is overflow even
    /// when the provider still says stop/length.
    pub fn usage_overflow(&self, context_window: Option<u64>) -> bool {
        let Some(context_window) = context_window else {
            return false;
        };
        if self.stop_reason == "error" || context_window == 0 {
            return false;
        }
        self.usage.input + self.usage.output >= context_window
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PiMessage {
    System {
        content: Value,
        tools_added: Option<Vec<Value>>,
        tools_removed: Option<Vec<Value>>,
        timestamp: f64,
    },
    User {
        content: Value,
        timestamp: f64,
    },
    Assistant(PiAssistantMessage),
    ToolResult {
        tool_call_id: String,
        tool_name: String,
        content: Vec<Value>,
        is_error: bool,
        timestamp: f64,
    },
}

impl Serialize for PiMessage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::System {
                content,
                tools_added,
                tools_removed,
                timestamp,
            } => {
                let mut object = Map::new();
                object.insert("role".into(), Value::String("system".into()));
                object.insert("content".into(), content.clone());
                if let Some(tools) = tools_added {
                    object.insert("toolsAdded".into(), Value::Array(tools.clone()));
                }
                if let Some(tools) = tools_removed {
                    object.insert("toolsRemoved".into(), Value::Array(tools.clone()));
                }
                object.insert("timestamp".into(), serde_json::json!(timestamp));
                Value::Object(object)
            }
            Self::User { content, timestamp } => serde_json::json!({
                "role": "user",
                "content": content,
                "timestamp": timestamp,
            }),
            Self::Assistant(message) => {
                serde_json::to_value(message).map_err(serde::ser::Error::custom)?
            }
            Self::ToolResult {
                tool_call_id,
                tool_name,
                content,
                is_error,
                timestamp,
            } => serde_json::json!({
                "role": "toolResult",
                "toolCallId": tool_call_id,
                "toolName": tool_name,
                "content": content,
                "isError": is_error,
                "timestamp": timestamp,
            }),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PiMessage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let role = value
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let string = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    serde::de::Error::custom(format!("pi message {role} requires string {key}"))
                })
        };
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        match role {
            "system" => Ok(Self::System {
                content: value.get("content").cloned().unwrap_or(Value::Null),
                tools_added: value
                    .get("toolsAdded")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(serde::de::Error::custom)?,
                tools_removed: value
                    .get("toolsRemoved")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(serde::de::Error::custom)?,
                timestamp,
            }),
            "user" => Ok(Self::User {
                content: value.get("content").cloned().unwrap_or(Value::Null),
                timestamp,
            }),
            "assistant" => serde_json::from_value(value)
                .map(Self::Assistant)
                .map_err(serde::de::Error::custom),
            "toolResult" => Ok(Self::ToolResult {
                tool_call_id: string("toolCallId")?,
                tool_name: string("toolName")?,
                content: value
                    .get("content")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(serde::de::Error::custom)?
                    .unwrap_or_default(),
                is_error: value
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                timestamp,
            }),
            _ => Err(serde::de::Error::custom("unknown pi message role")),
        }
    }
}

impl PiMessage {
    pub fn role(&self) -> &'static str {
        match self {
            Self::System { .. } => "system",
            Self::User { .. } => "user",
            Self::Assistant(_) => "assistant",
            Self::ToolResult { .. } => "toolResult",
        }
    }

    pub fn as_assistant(&self) -> Option<&PiAssistantMessage> {
        match self {
            Self::Assistant(message) => Some(message),
            _ => None,
        }
    }

    pub fn as_assistant_mut(&mut self) -> Option<&mut PiAssistantMessage> {
        match self {
            Self::Assistant(message) => Some(message),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiContext {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "systemPrompt"
    )]
    pub system_prompt: Option<String>,
    pub messages: Vec<PiMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
}

/// Materialized chat model. `extra` retains pi-ai fields this rewrite does not
/// interpret yet, matching the TypeScript implementation's spread-first rule.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiModel {
    pub id: String,
    pub name: String,
    pub api: Api,
    pub provider: ProviderId,
    #[serde(rename = "baseUrl")]
    pub base_url: String,
    pub input: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "inputLimits"
    )]
    pub input_limits: Option<Value>,
    pub cost: PiCost,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "type")]
    pub model_type: Option<String>,
    pub reasoning: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "thinkingLevelMap"
    )]
    pub thinking_level_map: Option<BTreeMap<String, Option<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "promptCache"
    )]
    pub prompt_cache: Option<Value>,
    #[serde(rename = "contextWindow")]
    pub context_window: u64,
    #[serde(rename = "maxTokens")]
    pub max_tokens: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "samplingParams"
    )]
    pub sampling_params: Option<Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "samplingParamsByThinkingLevel"
    )]
    pub sampling_params_by_thinking_level: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<Map<String, Value>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PiModel {
    pub fn zero_cost() -> PiCost {
        PiCost {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            total: None,
        }
    }

    pub fn compat_flag(&self, key: &str) -> bool {
        self.compat
            .as_ref()
            .and_then(|compat| compat.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

/// Serializable facts of a provider. Protocol dispatch itself is a behavior
/// hook supplied by integration; catalog reuse preserves that hook opaquely.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiProvider {
    pub id: ProviderId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "baseUrl")]
    pub base_url: Option<String>,
    pub auth: Value,
    #[serde(default)]
    pub models: Vec<PiModel>,
    /// Catalog implementation identity retained for integration dispatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
}

impl PiProvider {
    pub fn has_oauth(&self) -> bool {
        self.auth.get("oauth").is_some_and(|value| !value.is_null())
    }
}
