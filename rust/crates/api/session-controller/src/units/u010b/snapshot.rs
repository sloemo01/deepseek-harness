//! Session-owned observable state excluding Conversation target data.
//!
//! These types are the JSON/browser contract from `client/contract/snapshot.ts`.
//! The object-layer implementation in unit `u003` uses equivalent native types;
//! this module keeps the exact serialized contract available to protocol and
//! presentation adapters.

use crate::units::u003::wire::{
    FileAttachmentRef, RemoteFailure, SessionId, SessionRequestId, SubagentAddress,
};
use serde::{Deserialize, Serialize};

/// One image displayed by a local submission echo before durable admission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSubmissionImage {
    /// Browser-owned preview URL; its lifecycle belongs to the submitter.
    pub preview_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// One attachment displayed by a local submission echo, in prompt order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum PendingSubmissionAttachment {
    Image(PendingSubmissionImage),
    File(FileAttachmentRef),
}

/// Client surface selected when a local submission begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingSubmissionPlacement {
    Transcript,
    Queued,
    Steering,
}

/// One local prompt-submission echo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSubmission {
    pub request_id: SessionRequestId,
    pub placement: PendingSubmissionPlacement,
    /// Client wall-clock milliseconds when the submission began.
    pub time: i64,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<PendingSubmissionAttachment>,
}

/// History-open lifecycle of a Session event window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenState {
    #[default]
    Cold,
    Loading,
    Open,
    Error,
}

/// History request status; `pendingConsumption` retains an unpublished ordinary page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryLoadStatus {
    #[default]
    Idle,
    Loading,
    PendingConsumption,
    Error,
}

/// Prompt operation whose failure is surfaced by Session consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptOperation {
    Send,
    Stop,
}

/// Send/stop failure surfaced by Session consumers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromptError {
    pub op: PromptOperation,
    pub error: RemoteFailure,
}

/// Subagent routing identity carried on the snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshotSubagent {
    pub address: SubagentAddress,
}

/// Immutable Session lifecycle and control snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub session_id: SessionId,
    #[serde(default)]
    pub pending_submissions: Vec<PendingSubmission>,
    pub running: bool,
    pub subagent: Option<SessionSnapshotSubagent>,
    pub removed: bool,
    pub open_state: OpenState,
    pub open_error: Option<RemoteFailure>,
    pub has_more: bool,
    pub history_was_partial: bool,
    pub loading_older: bool,
    pub history_load_status: HistoryLoadStatus,
    pub prompt_error: Option<PromptError>,
    pub blank: bool,
    pub last_agent_error: Option<String>,
    pub prompt_attempted: bool,
    pub awaiting_first_turn: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attachment_wire_shape_is_tag_value_pair() {
        let attachment = PendingSubmissionAttachment::Image(PendingSubmissionImage {
            preview_url: "blob:preview".into(),
            name: None,
            width: Some(2),
            height: Some(3),
        });
        assert_eq!(
            serde_json::to_value(&attachment).unwrap(),
            json!({"type":"image","value":{"previewUrl":"blob:preview","width":2,"height":3}})
        );
    }
}
