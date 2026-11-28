//! Message value types, identity constructors, exact source metadata, and text extraction.

use dsh_prelude::uuid::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::types::{ContentBlock, MessageId, ToolCallId};

pub const CONTEXT_SUMMARY_MAX_CHARS: usize = 120;

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_prefix(text: &str, units: usize) -> String {
    // Rust strings cannot represent the lone surrogate JavaScript can produce
    // when a UTF-16 slice bisects a surrogate pair. Retain the largest valid
    // scalar prefix; for all scalar-valued text this is exact JS slice semantics.
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if used + width > units {
            break;
        }
        out.push(ch);
        used += width;
    }
    out
}

/// Bound one notice summary to the durable one-line bound, measured like the
/// JavaScript oracle in UTF-16 code units.
pub fn bound_context_summary(summary: &str) -> String {
    if utf16_len(summary) <= CONTEXT_SUMMARY_MAX_CHARS {
        return summary.to_owned();
    }
    let mut out = utf16_prefix(summary, CONTEXT_SUMMARY_MAX_CHARS - 1);
    out.push('…');
    out
}

/// Provider/model identity and adapter-private replay data for an assistant message.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantProviderMetadata {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "replayState")]
    pub replay_state: Option<Value>,
}

/// One source's effective instructions and associated notices within a system message.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "state")]
pub enum SystemPromptSectionState {
    #[serde(rename = "active")]
    Active {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none", rename = "noticeIndex")]
        notice_index: Option<Vec<f64>>,
        order: f64,
        #[serde(rename = "contentIndex")]
        content_index: f64,
    },
    #[serde(rename = "retired")]
    Retired {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none", rename = "noticeIndex")]
        notice_index: Option<Vec<f64>>,
    },
}

/// The semantic kind of producer-supplied context.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

/// One named contribution to a snapshot-form context, in assembly order.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ContextSnapshotSection {
    pub name: String,
    pub text: String,
}

/// Producer-declared context form plus the fields that form requires.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "form")]
pub enum ContextFormed {
    #[serde(rename = "instructions")]
    Instructions,
    #[serde(rename = "catalog")]
    Catalog,
    #[serde(rename = "snapshot")]
    Snapshot {
        sections: Vec<ContextSnapshotSection>,
    },
    #[serde(rename = "notice")]
    Notice { summary: String },
    #[serde(rename = "relay")]
    Relay,
    #[serde(rename = "recall")]
    Recall,
}

fn object_insert(value: &mut Value, key: &str, field: Value) {
    if let Some(object) = value.as_object_mut() {
        object.insert(key.to_owned(), field);
    }
}

fn metadata_fields(value: &mut Value, provider: &str, model: &str, replay_state: Option<&Value>) {
    object_insert(value, "provider", Value::String(provider.to_owned()));
    object_insert(value, "model", Value::String(model.to_owned()));
    if let Some(replay_state) = replay_state {
        object_insert(value, "replayState", replay_state.clone());
    }
}

fn take_extra(object: &mut Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    let keys: Vec<String> = object
        .keys()
        .filter(|key| !known.contains(&key.as_str()))
        .cloned()
        .collect();
    let mut extra = Map::new();
    for key in keys {
        if let Some(value) = object.remove(&key) {
            extra.insert(key, value);
        }
    }
    extra
}

fn merge_extra(value: &mut Value, extra: &Map<String, Value>) {
    if let Some(object) = value.as_object_mut() {
        for (key, field) in extra {
            object.insert(key.clone(), field.clone());
        }
    }
}

/// Where a message came from. Known kinds keep producer-owned extension fields;
/// unknown merge-extended kinds round-trip losslessly as JSON.
#[derive(Clone, Debug, PartialEq)]
pub enum MessageSource {
    User {
        extra: Map<String, Value>,
    },
    Model {
        provider: String,
        model: String,
        replay_state: Option<Value>,
        extra: Map<String, Value>,
    },
    Tool {
        call_id: ToolCallId,
        extra: Map<String, Value>,
    },
    SystemPrompt {
        complete: Option<bool>,
        reset: Option<bool>,
        sections: Option<Vec<SystemPromptSectionState>>,
        extra: Map<String, Value>,
    },
    Other(Value),
}

impl MessageSource {
    pub fn user() -> Self {
        Self::User { extra: Map::new() }
    }

    pub fn model(
        provider: impl Into<String>,
        model: impl Into<String>,
        replay_state: Option<Value>,
    ) -> Self {
        Self::Model {
            provider: provider.into(),
            model: model.into(),
            replay_state,
            extra: Map::new(),
        }
    }

    pub fn tool(call_id: impl Into<ToolCallId>) -> Self {
        Self::Tool {
            call_id: call_id.into(),
            extra: Map::new(),
        }
    }

    pub fn system_prompt() -> Self {
        Self::SystemPrompt {
            complete: None,
            reset: None,
            sections: None,
            extra: Map::new(),
        }
    }

    pub fn kind(&self) -> &str {
        match self {
            Self::User { .. } => "user",
            Self::Model { .. } => "model",
            Self::Tool { .. } => "tool",
            Self::SystemPrompt { .. } => "system-prompt",
            Self::Other(value) => value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        }
    }

    pub fn replay_state(&self) -> Option<&Value> {
        match self {
            Self::Model { replay_state, .. } => replay_state.as_ref(),
            _ => None,
        }
    }

    pub fn provider(&self) -> Option<&str> {
        match self {
            Self::Model { provider, .. } => Some(provider),
            _ => None,
        }
    }
}

impl Serialize for MessageSource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut value = match self {
            Self::User { extra } => {
                let mut value = serde_json::json!({"kind":"user"});
                merge_extra(&mut value, extra);
                value
            }
            Self::Model {
                provider,
                model,
                replay_state,
                extra,
            } => {
                let mut value = serde_json::json!({"kind":"model"});
                metadata_fields(&mut value, provider, model, replay_state.as_ref());
                merge_extra(&mut value, extra);
                value
            }
            Self::Tool { call_id, extra } => {
                let mut value = serde_json::json!({"kind":"tool","callId":call_id});
                merge_extra(&mut value, extra);
                value
            }
            Self::SystemPrompt {
                complete,
                reset,
                sections,
                extra,
            } => {
                let mut value = serde_json::json!({"kind":"system-prompt"});
                if *complete == Some(true) {
                    object_insert(&mut value, "complete", Value::Bool(true));
                }
                if *reset == Some(true) {
                    object_insert(&mut value, "reset", Value::Bool(true));
                }
                if let Some(sections) = sections {
                    object_insert(
                        &mut value,
                        "sections",
                        serde_json::to_value(sections).map_err(serde::ser::Error::custom)?,
                    );
                }
                merge_extra(&mut value, extra);
                value
            }
            Self::Other(value) => value.clone(),
        };
        if !value.is_object() {
            value = serde_json::json!({"kind":"unknown"});
        }
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MessageSource {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let Some(mut object) = value.as_object().cloned() else {
            return Ok(Self::Other(value));
        };
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let string = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
        match kind.as_str() {
            "user" => {
                let extra = take_extra(&mut object, &["kind"]);
                Ok(Self::User { extra })
            }
            "model" => {
                let provider = string("provider")
                    .ok_or_else(|| serde::de::Error::custom("model source requires provider"))?;
                let model = string("model")
                    .ok_or_else(|| serde::de::Error::custom("model source requires model"))?;
                let replay_state = object.get("replayState").cloned();
                let extra = take_extra(&mut object, &["kind", "provider", "model", "replayState"]);
                Ok(Self::Model {
                    provider,
                    model,
                    replay_state,
                    extra,
                })
            }
            "tool" => {
                let call_id = string("callId")
                    .ok_or_else(|| serde::de::Error::custom("tool source requires callId"))?;
                let extra = take_extra(&mut object, &["kind", "callId"]);
                Ok(Self::Tool { call_id, extra })
            }
            "system-prompt" => {
                let sections = object
                    .get("sections")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(serde::de::Error::custom)?;
                let extra = take_extra(&mut object, &["kind", "complete", "reset", "sections"]);
                Ok(Self::SystemPrompt {
                    complete: object.get("complete").and_then(Value::as_bool),
                    reset: object.get("reset").and_then(Value::as_bool),
                    sections,
                    extra,
                })
            }
            _ => Ok(Self::Other(Value::Object(object))),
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

impl RequestUserInput {
    pub fn new(content: Vec<ContentBlock>) -> Self {
        Self {
            role: "user".to_owned(),
            content,
        }
    }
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

/// Detach a message whose identity already exists. Rust values already cannot
/// be mutated through shared references, so a deep clone is the native freeze.
pub fn freeze_message(message: &Message) -> Message {
    message.clone()
}

/// Complete role/content/source input for `create_message`, without identity.
#[derive(Clone, Debug, PartialEq)]
pub enum NewMessage {
    System {
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    Developer {
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    User {
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    Assistant {
        content: Vec<ContentBlock>,
        source: MessageSource,
    },
    Tool {
        content: Vec<ContentBlock>,
        source: MessageSource,
        tool_call_id: ToolCallId,
        is_error: Option<bool>,
    },
}

/// Create one identified, detached message before publication.
pub fn create_message(input: NewMessage) -> Message {
    let id = fresh_id();
    match input {
        NewMessage::System { content, source } => Message::System {
            id,
            content,
            source,
        },
        NewMessage::Developer { content, source } => Message::Developer {
            id,
            content,
            source,
        },
        NewMessage::User { content, source } => Message::User {
            id,
            content,
            source,
        },
        NewMessage::Assistant { content, source } => Message::Assistant {
            id,
            content,
            source,
        },
        NewMessage::Tool {
            content,
            source,
            tool_call_id,
            is_error,
        } => Message::Tool {
            id,
            content,
            source,
            tool_call_id,
            is_error,
        },
    }
}

pub fn create_user_message(content: Vec<ContentBlock>, source: MessageSource) -> Message {
    create_message(NewMessage::User { content, source })
}

pub fn create_developer_message(content: Vec<ContentBlock>, source: MessageSource) -> Message {
    create_message(NewMessage::Developer { content, source })
}

pub fn create_assistant_message(
    content: Vec<ContentBlock>,
    provider: impl Into<String>,
    model: impl Into<String>,
    replay_state: Option<Value>,
) -> Message {
    create_message(NewMessage::Assistant {
        content,
        source: MessageSource::model(provider, model, replay_state),
    })
}

pub fn create_system_message(text: impl Into<String>) -> Message {
    let text = text.into();
    create_message(NewMessage::System {
        content: if text.is_empty() {
            Vec::new()
        } else {
            vec![ContentBlock::Text {
                text,
                extra: Default::default(),
            }]
        },
        source: MessageSource::system_prompt(),
    })
}

/// Input whose acceptance creates one tool-result message.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResultMessageInput {
    pub call_id: ToolCallId,
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
}

pub fn create_tool_result_message(input: ToolResultMessageInput) -> Message {
    create_message(NewMessage::Tool {
        source: MessageSource::tool(input.call_id.clone()),
        tool_call_id: input.call_id,
        content: input.content,
        is_error: Some(input.is_error),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtractTextOptions<'a> {
    pub separator: &'a str,
    pub trim: bool,
}

/// Extract and join only text blocks in content order. Empty text blocks keep
/// their separators unless `trim` removes them; non-text blocks contribute neither.
pub fn extract_text_content(content: &[ContentBlock], options: ExtractTextOptions<'_>) -> String {
    let mut parts = Vec::new();
    for block in content {
        if let ContentBlock::Text { text, .. } = block {
            if options.trim {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_owned())
                }
            } else {
                parts.push(text.clone())
            }
        }
    }
    parts.join(options.separator)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u085b::types::ContentBlock;

    #[test]
    fn bounds_context_summary_in_utf16_units() {
        let exact = "x".repeat(CONTEXT_SUMMARY_MAX_CHARS);
        assert_eq!(bound_context_summary(&exact), exact);
        assert_eq!(
            bound_context_summary(&(exact.clone() + "x")),
            "x".repeat(CONTEXT_SUMMARY_MAX_CHARS - 1) + "…"
        );
    }

    #[test]
    fn text_extraction_preserves_empty_blocks_and_trimming_semantics() {
        let content = vec![
            ContentBlock::Text {
                text: " \talpha\n".into(),
                extra: Default::default(),
            },
            ContentBlock::Reasoning {
                text: "ignored".into(),
                extra: Default::default(),
            },
            ContentBlock::Text {
                text: "".into(),
                extra: Default::default(),
            },
            ContentBlock::Text {
                text: "β \r\n".into(),
                extra: Default::default(),
            },
        ];
        assert_eq!(
            extract_text_content(&content, ExtractTextOptions::default()),
            " \talpha\nβ \r\n"
        );
        assert_eq!(
            extract_text_content(
                &content,
                ExtractTextOptions {
                    separator: "::",
                    trim: false
                }
            ),
            " \talpha\n::::β \r\n"
        );
        assert_eq!(
            extract_text_content(
                &[
                    ContentBlock::Text {
                        text: " alpha ".into(),
                        extra: Default::default(),
                    },
                    ContentBlock::Text {
                        text: " ".into(),
                        extra: Default::default(),
                    },
                    ContentBlock::Text {
                        text: " beta ".into(),
                        extra: Default::default(),
                    },
                ],
                ExtractTextOptions {
                    separator: "\n\n",
                    trim: true
                }
            ),
            "alpha\n\nbeta"
        );
    }

    #[test]
    fn constructors_fix_roles_sources_and_tool_identity() {
        let system = create_system_message("rule");
        assert_eq!(system.role(), "system");
        assert_eq!(system.source().kind(), "system-prompt");

        let assistant = create_assistant_message(
            vec![ContentBlock::Text {
                text: "answer".into(),
                extra: Default::default(),
            }],
            "provider",
            "model",
            Some(serde_json::json!({"request":1})),
        );
        assert_eq!(assistant.role(), "assistant");
        assert_eq!(assistant.source().kind(), "model");
        assert_eq!(
            assistant.source().replay_state(),
            Some(&serde_json::json!({"request":1}))
        );

        let tool = create_tool_result_message(ToolResultMessageInput {
            call_id: "call-1".into(),
            content: vec![ContentBlock::Text {
                text: "result".into(),
                extra: Default::default(),
            }],
            is_error: false,
        });
        let json = serde_json::to_value(&tool).unwrap();
        assert_eq!(json["role"], "tool");
        assert_eq!(json["toolCallId"], "call-1");
        assert_eq!(json["isError"], false);
        assert_eq!(json["source"]["callId"], "call-1");
    }

    #[test]
    fn known_sources_retain_producer_extension_fields_and_unknown_sources_round_trip() {
        let mut extra = Map::new();
        extra.insert("form".into(), Value::String("notice".into()));
        extra.insert("summary".into(), Value::String("done".into()));
        let source = MessageSource::User { extra };
        let json = serde_json::to_value(&source).unwrap();
        assert_eq!(json["kind"], "user");
        assert_eq!(json["form"], "notice");
        assert_eq!(
            serde_json::from_value::<MessageSource>(json).unwrap(),
            source
        );

        let unknown = serde_json::json!({"kind":"test","nested":{"x":1}});
        assert_eq!(
            serde_json::from_value::<MessageSource>(unknown.clone()).unwrap(),
            MessageSource::Other(unknown)
        );
    }
}
