//! Chat-owned conversion from durable Session events to Chat view data
//! (`conversation-nodes/event-projection.ts`).

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u115a::model::AssistantBlock;

fn as_record(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn read_string<'a>(record: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    record
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn collect(source: &Map<String, Value>, member: &str, field: &str) -> Vec<String> {
    let mut seen = Vec::<String>::new();
    for entry in source
        .get(member)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(value) = entry
            .as_object()
            .and_then(|record| read_string(record, field))
            && !seen.iter().any(|existing| existing == value)
        {
            seen.push(value.to_owned());
        }
    }
    seen
}

fn joined(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| names.join(", "))
}

/// Which model-facing role a logged non-user message plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextRole {
    Inject,
    Recall,
}

impl ContextRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inject => "inject",
            Self::Recall => "recall",
        }
    }
}

/// Role and producer name presented for one logged non-user message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextProducerView {
    pub role: ContextRole,
    pub label: Option<String>,
}

/// Durable context forms Chat presents structurally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KnownContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

impl KnownContextForm {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Catalog => "catalog",
            Self::Snapshot => "snapshot",
            Self::Notice => "notice",
            Self::Relay => "relay",
            Self::Recall => "recall",
        }
    }
}

/// Read the target-supported presentation form from a durable message source.
pub fn context_form(source: &Value) -> Option<KnownContextForm> {
    let form = as_record(source).and_then(|record| read_string(record, "form"))?;
    match form {
        "instructions" => Some(KnownContextForm::Instructions),
        "catalog" => Some(KnownContextForm::Catalog),
        "snapshot" => Some(KnownContextForm::Snapshot),
        "notice" => Some(KnownContextForm::Notice),
        "relay" => Some(KnownContextForm::Relay),
        "recall" => Some(KnownContextForm::Recall),
        _ => None,
    }
}

/// Project a durable message source to the Chat row's role and producer label.
pub fn context_producer(source: &Value) -> ContextProducerView {
    let Some(record) = as_record(source) else {
        return ContextProducerView {
            role: ContextRole::Inject,
            label: None,
        };
    };
    let Some(kind) = read_string(record, "kind") else {
        return ContextProducerView {
            role: ContextRole::Inject,
            label: None,
        };
    };
    match kind {
        "session-reference" => ContextProducerView {
            role: ContextRole::Recall,
            label: joined(&collect(record, "references", "label"))
                .or_else(|| Some(kind.to_owned())),
        },
        "agent-instructions" => ContextProducerView {
            role: ContextRole::Inject,
            label: joined(&collect(record, "changes", "path")).or_else(|| Some(kind.to_owned())),
        },
        "skill-invocation" => ContextProducerView {
            role: ContextRole::Inject,
            label: read_string(record, "name")
                .map(str::to_owned)
                .or_else(|| Some(kind.to_owned())),
        },
        _ => ContextProducerView {
            role: ContextRole::Inject,
            label: Some(kind.to_owned()),
        },
    }
}

/// Read distinct labels cited by a durable cross-session recall source.
pub fn session_recall_labels(source: &Value) -> Vec<String> {
    let Some(record) = as_record(source) else {
        return Vec::new();
    };
    if read_string(record, "kind") != Some("session-reference") {
        return Vec::new();
    }
    collect(record, "references", "label")
}

/// Read the skill name a durable skill-invocation injection loaded.
pub fn skill_invocation_name(source: &Value) -> Option<String> {
    let record = as_record(source)?;
    if read_string(record, "kind") != Some("skill-invocation") {
        return None;
    }
    read_string(record, "name").map(str::to_owned)
}

/// Classify one finalized Assistant wire block for Chat rendering.
///
/// The input is the model/content JSON block (`type: text | reasoning | image |
/// tool-call`). Unknown merge-extensible blocks stay opaque.
pub fn to_assistant_block(block: &Value) -> AssistantBlock {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => AssistantBlock::Text {
            text: block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        Some("reasoning") => AssistantBlock::Reasoning {
            text: block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        Some("image") => AssistantBlock::Image {
            attachment: block.get("attachment").cloned().unwrap_or(Value::Null),
        },
        Some("tool-call") => AssistantBlock::ToolCall {
            call_id: block
                .get("id")
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string())
                })
                .unwrap_or_default(),
            name: block
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            args_raw: block
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        _ => AssistantBlock::Other {
            block: block.clone(),
        },
    }
}

/// Classify finalized Assistant content for Chat rendering, preserving order.
pub fn to_assistant_blocks(content: &[Value]) -> Vec<AssistantBlock> {
    content.iter().map(to_assistant_block).collect()
}

/// Create the initial Chat block for one streamed Assistant block kind.
pub fn empty_assistant_block(block_type: &str) -> AssistantBlock {
    match block_type {
        "text" => AssistantBlock::Text {
            text: String::new(),
        },
        "reasoning" => AssistantBlock::Reasoning {
            text: String::new(),
        },
        "tool-call" => AssistantBlock::ToolCall {
            call_id: String::new(),
            name: String::new(),
            args_raw: String::new(),
        },
        _ => AssistantBlock::Other { block: Value::Null },
    }
}

/// Display-safe failure fields retained by Chat projections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayFailure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

fn javascript_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

/// Convert a durable failure to locale-independent fields safe for Chat.
/// Provider AUTH messages may echo credentials, so only the stable code survives.
pub fn display_failure(failure: &Value) -> DisplayFailure {
    let Some(record) = failure.as_object() else {
        return DisplayFailure {
            code: None,
            message: javascript_string(failure),
        };
    };
    let code = record
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if code.as_deref() == Some("AUTH") {
        return DisplayFailure {
            code,
            message: String::new(),
        };
    }
    DisplayFailure {
        code,
        message: record
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| failure.to_string()),
    }
}

/// Whether a stream chunk carries visible model output for Chat timing.
pub fn is_token_delta(chunk: &Value) -> bool {
    match chunk.get("type").and_then(Value::as_str) {
        Some("text-delta" | "reasoning-delta") => chunk
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty()),
        Some("tool-call-delta") => {
            chunk
                .get("argumentsDelta")
                .and_then(Value::as_str)
                .is_some_and(|delta| !delta.is_empty())
                || chunk.get("name").is_some_and(|name| !name.is_null())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn context_producers_follow_durable_source_kinds() {
        let recall = json!({"kind":"session-reference","references":[{"label":"A"},{"label":"A"},{"label":"B"}]});
        assert_eq!(session_recall_labels(&recall), vec!["A", "B"]);
        let producer = context_producer(&recall);
        assert_eq!(producer.role, ContextRole::Recall);
        assert_eq!(producer.label.as_deref(), Some("A, B"));
        assert_eq!(
            context_producer(&json!({"kind":"skill-invocation","name":"review"}))
                .label
                .as_deref(),
            Some("review")
        );
        assert_eq!(
            context_producer(&json!({"kind":"foreign"}))
                .label
                .as_deref(),
            Some("foreign")
        );
    }

    #[test]
    fn display_failure_never_retains_auth_messages() {
        assert_eq!(
            display_failure(&json!({"code":"AUTH","message":"token abc"})),
            DisplayFailure {
                code: Some("AUTH".into()),
                message: String::new()
            }
        );
        assert_eq!(
            display_failure(&json!({"code":"RATE_LIMIT","message":"slow down"})).message,
            "slow down"
        );
    }

    #[test]
    fn assistant_wire_blocks_classify_exactly() {
        assert_eq!(
            to_assistant_block(&json!({"type":"tool-call","id":7,"name":"bash","arguments":"{}"})),
            AssistantBlock::ToolCall {
                call_id: "7".into(),
                name: "bash".into(),
                args_raw: "{}".into()
            }
        );
        assert!(matches!(
            empty_assistant_block("other"),
            AssistantBlock::Other { block: Value::Null }
        ));
    }
}
