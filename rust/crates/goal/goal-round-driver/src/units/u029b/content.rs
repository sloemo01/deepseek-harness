//! Provider-neutral content blocks needed by goal-round messages.
//!
//! This mirrors the canonical `dsh-llm` content vocabulary inside the owned
//! migration boundary. Unknown future blocks are retained losslessly.

use dsh_prelude::serde::{self, Deserialize, Serialize};
use dsh_prelude::serde_json;
use dsh_prelude::serde_json::{Value, json};

/// Stable identity carried by one message across inbox, log, and model-request boundaries.
pub type MessageId = String;
/// Correlates a model-issued tool call with its result.
pub type ToolCallId = String;

/// Durable raster image metadata owned by the attachment service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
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
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub attachment_id: String,
    pub bytes: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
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
            Self::Text { text } => json!({"type":"text","text":text}),
            Self::Reasoning { text } => json!({"type":"reasoning","text":text}),
            Self::Image {
                attachment,
                offloaded,
            } => {
                let mut value = json!({"type":"image","attachment":attachment});
                if let Some(offloaded) = offloaded {
                    value["offloaded"] = json!(offloaded);
                }
                value
            }
            Self::File { attachment } => json!({"type":"file","attachment":attachment}),
            Self::ToolCall {
                id,
                name,
                arguments,
            } => json!({"type":"tool-call","id":id,"name":name,"arguments":arguments}),
            Self::ToolAddition { tool_name } => {
                json!({"type":"tool-addition","toolName":tool_name})
            }
            Self::ToolRemoval { tool_name } => {
                json!({"type":"tool-removal","toolName":tool_name})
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
}
