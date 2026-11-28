//! Migration unit `u004c`: session feedback vocabulary and `/feedback` semantics.
use dsh_prelude::serde::{Deserialize, Serialize};

pub const USAGE: &str = "Usage: /feedback <text>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FeedbackCategory {
    #[serde(rename = "task-result")]
    TaskResult,
    #[serde(rename = "instruction-following")]
    InstructionFollowing,
    #[serde(rename = "product-interaction")]
    ProductInteraction,
    #[serde(rename = "service-stability")]
    ServiceStability,
    #[serde(rename = "resource-cost")]
    ResourceCost,
    #[serde(rename = "security-privacy-permission")]
    SecurityPrivacyPermission,
    #[serde(rename = "other")]
    Other,
}

pub const FEEDBACK_CATEGORIES: [FeedbackCategory; 7] = [
    FeedbackCategory::TaskResult,
    FeedbackCategory::InstructionFollowing,
    FeedbackCategory::ProductInteraction,
    FeedbackCategory::ServiceStability,
    FeedbackCategory::ResourceCost,
    FeedbackCategory::SecurityPrivacyPermission,
    FeedbackCategory::Other,
];

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<FeedbackCategory>,
}

pub fn feedback_event_payload(entry: &FeedbackRecord) -> FeedbackRecord {
    FeedbackRecord {
        text: entry
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        category: entry.category,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFeedbackRecordRequest {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<FeedbackCategory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFeedbackRecorded {
    pub recorded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
pub enum SessionFeedbackFailure {
    #[serde(rename = "session-not-found")]
    SessionNotFound {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
}

pub type SessionFeedbackRecordResult = Result<SessionFeedbackRecorded, SessionFeedbackFailure>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedbackCommandResult {
    Error { text: String },
    Success { text: String, event: FeedbackRecord },
}

/// Pure `/feedback` execution; the Session owner appends the returned event.
pub fn execute_feedback_command(
    raw_input: &str,
    session_id: &str,
    anonymous_user: &str,
) -> FeedbackCommandResult {
    if raw_input.trim().is_empty() {
        return FeedbackCommandResult::Error {
            text: format!("Feedback text is required. {USAGE}"),
        };
    }
    FeedbackCommandResult::Success {
        text: format!(
            "Feedback recorded for session {session_id}\nAnonymous user: {anonymous_user}."
        ),
        event: feedback_event_payload(&FeedbackRecord {
            text: Some(raw_input.to_owned()),
            category: None,
        }),
    }
}
