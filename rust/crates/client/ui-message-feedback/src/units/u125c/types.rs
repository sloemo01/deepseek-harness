use serde::{Deserialize, Serialize};

pub type SessionId = String;
pub type MessageId = String;
pub type MessageFeedbackVersion = String;

/// Fixed durable feedback category taxonomy, in presentation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeedbackCategory {
    TaskResult,
    InstructionFollowing,
    ProductInteraction,
    ServiceStability,
    ResourceCost,
    SecurityPrivacyPermission,
    Other,
}

impl FeedbackCategory {
    pub const ALL: [Self; 7] = [
        Self::TaskResult,
        Self::InstructionFollowing,
        Self::ProductInteraction,
        Self::ServiceStability,
        Self::ResourceCost,
        Self::SecurityPrivacyPermission,
        Self::Other,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::TaskResult => "task-result",
            Self::InstructionFollowing => "instruction-following",
            Self::ProductInteraction => "product-interaction",
            Self::ServiceStability => "service-stability",
            Self::ResourceCost => "resource-cost",
            Self::SecurityPrivacyPermission => "security-privacy-permission",
            Self::Other => "other",
        }
    }
}

/// One recorded human remark. Both members may be absent: the submission still
/// records that the human asked for the session to be reviewed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackRecord {
    pub text: Option<String>,
    pub category: Option<FeedbackCategory>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageFeedbackRating {
    Positive,
    Negative,
}

/// Current feedback value and its opaque compare-and-set token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageFeedbackItem {
    pub message_id: MessageId,
    pub rating: MessageFeedbackRating,
    pub note: Option<String>,
    pub category: Option<FeedbackCategory>,
    pub version: MessageFeedbackVersion,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Stable failure shape rendered by controls and routed by reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageFeedbackError {
    pub code: String,
    pub message: String,
    /// Authoritative item carried by `version-conflict` replies.
    pub current: Option<MessageFeedbackItem>,
}

pub type MessageFeedbackActionResult = Result<(), MessageFeedbackError>;

impl MessageFeedbackError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            current: None,
        }
    }

    pub fn conflict(current: Option<MessageFeedbackItem>) -> Self {
        Self {
            code: "version-conflict".to_owned(),
            message: describe_conflict(),
            current,
        }
    }
}

fn describe_conflict() -> String {
    "feedback changed elsewhere".to_owned()
}
