//! DeepSeek's supported subset of the Anthropic Messages request protocol.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::types::DeepSeekFileId;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum WireImageSource {
    #[serde(rename = "base64")]
    Base64 { media_type: String, data: String },
    #[serde(rename = "file")]
    File { file_id: DeepSeekFileId },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum WireInput {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image { source: WireImageSource },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireToolReference {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
}

impl WireToolReference {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            kind: "tool_reference".into(),
            name: name.into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum WireBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image { source: WireImageSource },
    #[serde(rename = "tool_addition")]
    ToolAddition { tool: WireToolReference },
    #[serde(rename = "tool_removal")]
    ToolRemoval { tool: WireToolReference },
    #[serde(rename = "thinking")]
    Thinking {
        thinking: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    #[serde(rename = "tool_use")]
    ToolUse {
        id: String,
        name: String,
        input: Map<String, Value>,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_use_id: String,
        content: Vec<WireInput>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
    },
}

impl From<WireInput> for WireBlock {
    fn from(value: WireInput) -> Self {
        match value {
            WireInput::Text { text } => Self::Text { text },
            WireInput::Image { source } => Self::Image { source },
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WireRole {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireMessage {
    pub role: WireRole,
    pub content: Vec<WireBlock>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireThinking {
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireOutputConfig {
    pub effort: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireTool {
    pub name: String,
    pub description: String,
    pub input_schema: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_loading: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WireRequest {
    pub model: String,
    pub stream: bool,
    pub max_tokens: u64,
    pub messages: Vec<WireMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    pub thinking: WireThinking,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_config: Option<WireOutputConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_sequences: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<WireTool>>,
}
