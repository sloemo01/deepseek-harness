//! Conversation messages, identity, immutable construction helpers, and text extraction.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::uuid::Uuid;

use super::types::{ContentBlock, MessageId, ToolCallId};

pub const CONTEXT_SUMMARY_MAX_CHARS: usize = 120;

/// Bound one notice summary to 120 UTF-16 code units, as the TypeScript oracle does.
/// Rust strings cannot carry a lone surrogate created by cutting inside a pair;
/// at that unrepresentable boundary this uses the nearest valid Unicode boundary.
pub fn bound_context_summary(summary: &str) -> String {
    let units = summary.encode_utf16().count();
    if units <= CONTEXT_SUMMARY_MAX_CHARS {
        return summary.to_owned();
    }
    let mut taken = 0usize;
    let mut end = 0usize;
    for (index, ch) in summary.char_indices() {
        let width = ch.len_utf16();
        if taken + width >= CONTEXT_SUMMARY_MAX_CHARS {
            break;
        }
        taken += width;
        end = index + ch.len_utf8();
    }
    let mut output = summary[..end].to_owned();
    output.push('…');
    output
}

/// Exact provider/model attribution and adapter-private replay data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantProviderMetadata {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_state: Option<Value>,
}

/// Durable conversation message. `source` remains lossless JSON because the
/// source union is merge-extensible and producers own extension fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: MessageId,
    pub role: MessageRole,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<ToolCallId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

impl Message {
    pub fn new(role: MessageRole, content: Vec<ContentBlock>, source: Value) -> Self {
        Self {
            id: MessageId::trusted(Uuid::new_v4().to_string()),
            role,
            content,
            source,
            tool_call_id: None,
            is_error: None,
        }
    }

    pub fn system(text: impl Into<String>) -> Self {
        let text = text.into();
        Self::new(
            MessageRole::System,
            if text.is_empty() { Vec::new() } else { vec![ContentBlock::Text { text }] },
            dsh_prelude::serde_json::json!({"kind":"system-prompt"}),
        )
    }

    pub fn user(content: Vec<ContentBlock>, source: Value) -> Self {
        Self::new(MessageRole::User, content, source)
    }

    pub fn developer(content: Vec<ContentBlock>, source: Value) -> Self {
        Self::new(MessageRole::Developer, content, source)
    }

    pub fn assistant(content: Vec<ContentBlock>, metadata: AssistantProviderMetadata) -> Self {
        let mut source = dsh_prelude::serde_json::to_value(metadata).expect("metadata serializes");
        source.as_object_mut().expect("metadata object").insert("kind".to_owned(), Value::String("model".to_owned()));
        Self::new(MessageRole::Assistant, content, source)
    }

    pub fn tool_result(call_id: ToolCallId, content: Vec<ContentBlock>, is_error: bool) -> Self {
        let mut message = Self::new(
            MessageRole::Tool,
            content,
            dsh_prelude::serde_json::json!({"kind":"tool","callId":call_id}),
        );
        message.tool_call_id = Some(call_id);
        message.is_error = Some(is_error);
        message
    }

    /// Fresh immutable-by-value snapshot. Rust values are not aliased unless
    /// explicitly cloned, so the JS deep-freeze operation has no runtime form.
    pub fn freeze(message: Self) -> Self { message }
}

/// User input for one request; it intentionally has no durable identity/source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestUserInput {
    pub role: RequestUserRole,
    pub content: Vec<ContentBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestUserRole { User }

/// A durable conversation message or an identity-free user input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestMessage {
    Durable(Message),
    UserInput(RequestUserInput),
}

impl RequestMessage {
    pub fn role(&self) -> MessageRole {
        match self {
            Self::Durable(message) => message.role,
            Self::UserInput(_) => MessageRole::User,
        }
    }

    pub fn content(&self) -> &[ContentBlock] {
        match self {
            Self::Durable(message) => &message.content,
            Self::UserInput(input) => &input.content,
        }
    }

    pub fn durable(&self) -> Option<&Message> {
        match self { Self::Durable(message) => Some(message), _ => None }
    }

    pub fn with_content(&self, content: Vec<ContentBlock>) -> Self {
        match self {
            Self::Durable(message) => Self::Durable(Message { content, ..message.clone() }),
            Self::UserInput(input) => Self::UserInput(RequestUserInput { content, ..input.clone() }),
        }
    }
}

impl From<Message> for RequestMessage {
    fn from(value: Message) -> Self { Self::Durable(value) }
}

/// Extract and join only text blocks in content order.
pub fn extract_text_content(content: &[ContentBlock], separator: &str, trim: bool) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => {
                if trim {
                    let trimmed = text.trim();
                    (!trimmed.is_empty()).then_some(trimmed.to_owned())
                } else {
                    Some(text.clone())
                }
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(separator)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_bound_is_utf16_aware() {
        assert_eq!(bound_context_summary("abc"), "abc");
        let long = "x".repeat(121);
        assert_eq!(bound_context_summary(&long).encode_utf16().count(), 120);
    }

    #[test]
    fn constructors_set_roles_and_sources() {
        let system = Message::system("prompt");
        assert_eq!(system.role, MessageRole::System);
        assert_eq!(system.source["kind"], "system-prompt");
        let tool = Message::tool_result(ToolCallId::trusted("call"), vec![], true);
        assert_eq!(tool.tool_call_id.as_deref(), Some("call"));
    }
}
