//! Message value types, identity constructors, and text extraction.

use dsh_prelude::uuid::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{ContentBlock, MessageId, ToolCallId};

pub const CONTEXT_SUMMARY_MAX_CHARS: usize = 120;

/// Bound one notice summary to the durable one-line bound.
pub fn bound_context_summary(summary: &str) -> String {
    if summary.chars().count() <= CONTEXT_SUMMARY_MAX_CHARS {
        return summary.to_owned();
    }
    let mut out: String = summary
        .chars()
        .take(CONTEXT_SUMMARY_MAX_CHARS - 1)
        .collect();
    out.push('…');
    out
}

/// Provider/model identity and adapter-private replay data for an assistant message.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantProviderMetadata {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "replayState")]
    pub replay_state: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum MessageSource {
    #[serde(rename = "user")]
    User,
    #[serde(rename = "model")]
    Model {
        provider: String,
        model: String,
        #[serde(skip_serializing_if = "Option::is_none", rename = "replayState")]
        replay_state: Option<Value>,
    },
    #[serde(rename = "tool")]
    Tool {
        #[serde(rename = "callId")]
        call_id: ToolCallId,
    },
    #[serde(rename = "system-prompt")]
    SystemPrompt {
        #[serde(skip_serializing_if = "Option::is_none")]
        complete: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reset: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sections: Option<Vec<Value>>,
    },
    #[serde(other)]
    Other,
}

impl MessageSource {
    pub fn model(
        provider: impl Into<String>,
        model: impl Into<String>,
        replay_state: Option<Value>,
    ) -> Self {
        Self::Model {
            provider: provider.into(),
            model: model.into(),
            replay_state,
        }
    }
}

/// Conversation messages persisted by Session, discriminated by role.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "role")]
pub enum Message {
    #[serde(rename = "system")]
    System {
        id: MessageId,
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    #[serde(rename = "developer")]
    Developer {
        id: MessageId,
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    #[serde(rename = "user")]
    User {
        id: MessageId,
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    #[serde(rename = "assistant")]
    Assistant {
        id: MessageId,
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    #[serde(rename = "tool")]
    Tool {
        id: MessageId,
        content: Vec<ContentBlock>,
        source: MessageSource,
        #[serde(rename = "toolCallId")]
        tool_call_id: ToolCallId,
        #[serde(skip_serializing_if = "Option::is_none", rename = "isError")]
        is_error: Option<bool>,
    },
}

impl Message {
    pub fn id(&self) -> &str {
        match self {
            Self::System { id, .. }
            | Self::Developer { id, .. }
            | Self::User { id, .. }
            | Self::Assistant { id, .. }
            | Self::Tool { id, .. } => id,
        }
    }

    pub fn role(&self) -> &'static str {
        match self {
            Self::System { .. } => "system",
            Self::Developer { .. } => "developer",
            Self::User { .. } => "user",
            Self::Assistant { .. } => "assistant",
            Self::Tool { .. } => "tool",
        }
    }

    pub fn content(&self) -> &[ContentBlock] {
        match self {
            Self::System { content, .. }
            | Self::Developer { content, .. }
            | Self::User { content, .. }
            | Self::Assistant { content, .. }
            | Self::Tool { content, .. } => content,
        }
    }

    pub fn source(&self) -> &MessageSource {
        match self {
            Self::System { source, .. }
            | Self::Developer { source, .. }
            | Self::User { source, .. }
            | Self::Assistant { source, .. }
            | Self::Tool { source, .. } => source,
        }
    }

    pub fn with_content(&self, content: Vec<ContentBlock>) -> Self {
        match self.clone() {
            Self::System { id, source, .. } => Self::System {
                id,
                content,
                source,
            },
            Self::Developer { id, source, .. } => Self::Developer {
                id,
                content,
                source,
            },
            Self::User { id, source, .. } => Self::User {
                id,
                content,
                source,
            },
            Self::Assistant { id, source, .. } => Self::Assistant {
                id,
                content,
                source,
            },
            Self::Tool {
                id,
                source,
                tool_call_id,
                is_error,
                ..
            } => Self::Tool {
                id,
                content,
                source,
                tool_call_id,
                is_error,
            },
        }
    }
}

/// User input for one request: no durable identity or source.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RequestUserInput {
    pub role: String,
    pub content: Vec<ContentBlock>,
}

/// A durable message or request-only user input.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum RequestMessage {
    Message(Message),
    UserInput(RequestUserInput),
}

impl RequestMessage {
    pub fn role(&self) -> &str {
        match self {
            Self::Message(message) => message.role(),
            Self::UserInput(input) => &input.role,
        }
    }
    pub fn content(&self) -> &[ContentBlock] {
        match self {
            Self::Message(message) => message.content(),
            Self::UserInput(input) => &input.content,
        }
    }
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Message(message) => Some(message.id()),
            Self::UserInput(_) => None,
        }
    }
    pub fn message(&self) -> Option<&Message> {
        match self {
            Self::Message(message) => Some(message),
            Self::UserInput(_) => None,
        }
    }
    pub fn with_content(&self, content: Vec<ContentBlock>) -> Self {
        match self {
            Self::Message(message) => Self::Message(message.with_content(content)),
            Self::UserInput(input) => Self::UserInput(RequestUserInput {
                role: input.role.clone(),
                content,
            }),
        }
    }
}

fn fresh_id() -> MessageId {
    Uuid::new_v4().to_string()
}

pub fn create_user_message(content: Vec<ContentBlock>, source: MessageSource) -> Message {
    Message::User {
        id: fresh_id(),
        content,
        source,
    }
}

pub fn create_developer_message(content: Vec<ContentBlock>, source: MessageSource) -> Message {
    Message::Developer {
        id: fresh_id(),
        content,
        source,
    }
}

pub fn create_assistant_message(
    content: Vec<ContentBlock>,
    provider: impl Into<String>,
    model: impl Into<String>,
    replay_state: Option<Value>,
) -> Message {
    Message::Assistant {
        id: fresh_id(),
        content,
        source: MessageSource::model(provider, model, replay_state),
    }
}

pub fn create_system_message(text: impl Into<String>) -> Message {
    let text = text.into();
    Message::System {
        id: fresh_id(),
        content: if text.is_empty() {
            Vec::new()
        } else {
            vec![ContentBlock::Text { text }]
        },
        source: MessageSource::SystemPrompt {
            complete: None,
            reset: None,
            sections: None,
        },
    }
}

pub fn create_tool_result_message(
    call_id: ToolCallId,
    content: Vec<ContentBlock>,
    is_error: bool,
) -> Message {
    Message::Tool {
        id: fresh_id(),
        content,
        source: MessageSource::Tool {
            call_id: call_id.clone(),
        },
        tool_call_id: call_id,
        is_error: Some(is_error),
    }
}

/// Extract and join only text blocks in content order.
pub fn extract_text_content(content: &[ContentBlock], separator: &str, trim: bool) -> String {
    let mut parts = Vec::new();
    for block in content {
        if let ContentBlock::Text { text } = block {
            if trim {
                let text = text.trim();
                if !text.is_empty() {
                    parts.push(text.to_owned())
                }
            } else {
                parts.push(text.clone())
            }
        }
    }
    parts.join(separator)
}
