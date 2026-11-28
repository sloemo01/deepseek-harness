//! Canonical model-visible request prompt inspection.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Request configuration recorded for one provider call.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantRequestConfig {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
}

/// Stable provider/model identity reported for one completed request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantProviderMetadataView {
    pub provider: String,
    pub model: String,
}

/// Tool schemas are provider-owned JSON values at this contract boundary.
pub type ToolSchema = Value;
/// Assistant/content blocks are provider-owned JSON values at this layer.
pub type ContentBlock = Value;

/// Complete model-visible request state in force for an ordinary generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConversationPromptSnapshot {
    pub config: AssistantRequestConfig,
    pub system: String,
    pub tools: Vec<ToolSchema>,
}

/// Effective prompt or introduced system node, anchored at its establishing event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemPromptNode {
    pub seq: u64,
    pub time: u64,
    pub turn: u32,
    pub step: u32,
    pub text: String,
    pub update: bool,
}

/// Durable request/header event fields consumed by inspection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestHeaderEvent {
    pub seq: u64,
    pub time: u64,
    pub data: RequestHeaderEventData,
}

/// Request/header payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestHeaderEventData {
    pub reason: String,
    pub header: RequestHeader,
}

/// Durable full request header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestHeader {
    pub config: AssistantRequestConfig,
    #[serde(default)]
    pub tools: Vec<ToolSchema>,
}

/// System/tool change introduced while preparing one ordinary request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestPromptChange {
    pub seq: u64,
    pub time: u64,
    pub kind: RequestPromptChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Box<ConversationPromptSnapshot>>,
}

/// Model-visible prompt change classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestPromptChangeKind {
    Initial,
    System,
    Tools,
    SystemAndTools,
}

/// Canonical prompt snapshot and any model-visible change for one request header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestPromptInspection {
    pub prompt: ConversationPromptSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<RequestPromptChange>,
}

/// Canonicalize one request header against the system node in force and
/// classify the model-visible prompt change.
pub fn inspect_request_prompt(
    previous: Option<&ConversationPromptSnapshot>,
    event: &RequestHeaderEvent,
    system: Option<&SystemPromptNode>,
) -> RequestPromptInspection {
    let prompt = ConversationPromptSnapshot {
        config: event.data.header.config.clone(),
        system: system.map_or_else(String::new, |node| node.text.clone()),
        tools: event.data.header.tools.clone(),
    };
    if previous.is_none() && event.data.reason != "initial" {
        return RequestPromptInspection {
            prompt,
            change: None,
        };
    }
    let system_changed = previous.is_some_and(|previous| previous.system != prompt.system)
        && system.is_none_or(|node| !node.update);
    let tools_changed = previous.is_some_and(|previous| previous.tools != prompt.tools);
    if previous.is_some() && !system_changed && !tools_changed {
        return RequestPromptInspection {
            prompt,
            change: None,
        };
    }
    let (seq, time) = match system {
        Some(node) if previous.is_none() || system_changed => (node.seq, node.time),
        _ => (event.seq, event.time),
    };
    let kind = if previous.is_none() {
        RequestPromptChangeKind::Initial
    } else if system_changed && tools_changed {
        RequestPromptChangeKind::SystemAndTools
    } else if system_changed {
        RequestPromptChangeKind::System
    } else {
        RequestPromptChangeKind::Tools
    };
    RequestPromptInspection {
        prompt: prompt.clone(),
        change: Some(RequestPromptChange {
            seq,
            time,
            kind,
            previous: previous.cloned().map(Box::new),
        }),
    }
}

/// Lifecycle fields shared by ordinary generation and compaction requests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestViewBase {
    pub start_seq: u64,
    pub started_at: u64,
    pub completed_at: Option<u64>,
    pub status: RequestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_metadata: Option<AssistantProviderMetadataView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_config: Option<AssistantRequestConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_seq: Option<u64>,
}

/// Provider request lifecycle status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestStatus {
    Running,
    Complete,
    Error,
}

/// Provider request purpose recorded on request views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestPurpose {
    Assistant,
    Compaction,
}

/// One ordinary assistant generation assembled from durable request events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantRequestView {
    pub purpose: RequestPurpose,
    #[serde(flatten)]
    pub base: RequestViewBase,
    pub turn: u32,
    pub step: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<ConversationPromptSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_change: Option<RequestPromptChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay_ms: Option<u64>,
}

/// One compaction provider request, turn-owned or standalone between turns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionRequestView {
    pub purpose: RequestPurpose,
    #[serde(flatten)]
    pub base: RequestViewBase,
    pub turn: Option<u32>,
    pub step: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Vec<ContentBlock>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Vec<ContentBlock>>,
}

/// One provider request assembled from durable request lifecycle events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestView {
    Assistant(AssistantRequestView),
    Compaction(CompactionRequestView),
}

/// Request data consumed by the stage-oriented Trajectory layout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestInspectionSnapshot {
    pub requests: Vec<RequestView>,
    pub call_schemas: std::collections::BTreeMap<String, ToolSchema>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(reason: &str, tools: Vec<Value>) -> RequestHeaderEvent {
        RequestHeaderEvent {
            seq: 10,
            time: 20,
            data: RequestHeaderEventData {
                reason: reason.into(),
                header: RequestHeader {
                    config: AssistantRequestConfig {
                        provider: "deepseek".into(),
                        model: "chat".into(),
                        ..AssistantRequestConfig::default()
                    },
                    tools,
                },
            },
        }
    }

    #[test]
    fn initial_header_reports_system_origin() {
        let system = SystemPromptNode {
            seq: 3,
            time: 4,
            turn: 1,
            step: 1,
            text: "system".into(),
            update: false,
        };
        let inspection = inspect_request_prompt(None, &event("initial", vec![]), Some(&system));
        let change = inspection.change.unwrap();
        assert_eq!(change.kind, RequestPromptChangeKind::Initial);
        assert_eq!((change.seq, change.time), (3, 4));
        assert!(change.previous.is_none());
    }

    #[test]
    fn in_history_system_update_is_not_reported_again_by_header() {
        let first = inspect_request_prompt(None, &event("initial", vec![]), None).prompt;
        let system = SystemPromptNode {
            seq: 6,
            time: 7,
            turn: 1,
            step: 1,
            text: "new".into(),
            update: true,
        };
        let inspection =
            inspect_request_prompt(Some(&first), &event("loop", vec![]), Some(&system));
        assert!(inspection.change.is_none());
    }

    #[test]
    fn tool_changes_use_json_value_equality() {
        let first =
            inspect_request_prompt(None, &event("initial", vec![json!({"name":"a"})]), None).prompt;
        let inspection = inspect_request_prompt(
            Some(&first),
            &event("loop", vec![json!({"name":"b"})]),
            None,
        );
        assert_eq!(
            inspection.change.unwrap().kind,
            RequestPromptChangeKind::Tools
        );
    }
}
