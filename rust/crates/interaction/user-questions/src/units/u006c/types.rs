//! Client-safe question, answer, projection, and reply-message vocabulary.
//!
//! The field names and omission rules in this module are the durable/wire
//! contract of `packages/interaction/user-questions/src/types.ts`. Runtime
//! only process-local values (`Agent`, `AbortSignal`) live in `service.rs`.

use dsh_core::ids::ToolCallId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Stable identity carried by one message across inbox, log, and model-request boundaries.
pub type MessageId = String;

/// One selectable answer offered to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskUserQuestionOption {
    /// User-facing label.
    pub label: String,
    /// Optional extra context rendered by capable UIs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A localized string with required English fallback and locale-keyed overrides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalizedText {
    /// English copy.
    pub en: String,
    /// Additional locale copies, keyed by locale tag.
    #[serde(flatten)]
    pub translations: BTreeMap<String, String>,
}

/// Human-recognition metadata for an approval subject. This is never an authorization identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalSubject {
    /// Display name.
    pub name: String,
    /// Optional icon URL admitted by the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Localized fixed-card copy for an approval question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDisplay {
    /// Localized question.
    pub question: LocalizedText,
    /// Localized detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<LocalizedText>,
    /// Localized limited-grant label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<LocalizedText>,
}

/// Caller-declared presentation intent. It changes presentation only, never answer encoding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum AskUserQuestionIntent {
    /// A plan submitted for review; `detail` is the reviewed plan markdown.
    #[serde(rename = "plan-review")]
    PlanReview {
        /// The option label that approves the plan.
        approve: String,
        /// Logged tool invocation whose arguments contain the reviewed plan.
        #[serde(default, rename = "callId", skip_serializing_if = "Option::is_none")]
        call_id: Option<ToolCallId>,
    },
    /// A blocking permission decision with fixed actions and no free-text answer.
    #[serde(rename = "approval")]
    Approval {
        /// Option label granting the described scope.
        approve: String,
        /// Option label refusing the requested access.
        reject: String,
        /// Optional persistent grant offered only when the caller supports it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        always: Option<String>,
        /// Human-recognition metadata.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<ApprovalSubject>,
        /// Localized fixed-card copy.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<ApprovalDisplay>,
    },
}

impl AskUserQuestionIntent {
    /// The approval/plan action labels in validation order.
    pub fn action_labels(&self) -> Vec<&str> {
        match self {
            Self::PlanReview { approve, .. } => vec![approve],
            Self::Approval {
                approve,
                reject,
                always,
                ..
            } => {
                let mut labels = vec![approve.as_str(), reject.as_str()];
                if let Some(always) = always {
                    labels.push(always);
                }
                labels
            }
        }
    }

    /// Stable intent tag used in validation diagnostics.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::PlanReview { .. } => "plan-review",
            Self::Approval { .. } => "approval",
        }
    }
}

/// One question in a user-questions request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserQuestionItem {
    /// Stable caller-provided question id, echoed in the answer.
    pub id: String,
    /// The question to display.
    pub question: String,
    /// Optional supporting detail rendered with the question but kept out of option labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Optional short heading/group label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// Optional choices the UI can render as a menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<AskUserQuestionOption>>,
    /// Whether more than one option may be selected. Defaults to single-select.
    #[serde(
        default,
        rename = "multiSelect",
        skip_serializing_if = "Option::is_none"
    )]
    pub multi_select: Option<bool>,
    /// Optional presentation intent for capable UIs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<AskUserQuestionIntent>,
}

/// Answer to one question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskUserQuestionAnswerItem {
    /// The answered question id.
    pub id: String,
    /// Selected option labels. May accompany custom text for a multi-select question.
    pub selected: Vec<String>,
    /// Optional free-text "Other" answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
}

/// The human's structured answer batch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskUserQuestionAnswer {
    /// Structured answers keyed by question id.
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// `open` while the tool call may still return the answer; `continued` once it can only arrive as a new turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserQuestionState {
    /// The foreground call may still settle with the answer.
    Open,
    /// The answer can now arrive only as a steered late reply.
    Continued,
}

/// One unanswered timed `ask_user_question` call reconstructed from the Session log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUserQuestion {
    /// Timed tool call identity.
    pub call_id: ToolCallId,
    /// Questions in service vocabulary.
    pub questions: Vec<AskUserQuestionItem>,
    /// Answerability state.
    pub state: UserQuestionState,
}

/// One timed call and the answer batch that settled it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledUserQuestion {
    /// The settled call.
    pub call_id: ToolCallId,
    /// The recorded batch, one entry per question; empty when a late reply carried none.
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// Both halves of one Session's timed `ask_user_question` state exposed on the wire.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestionProjectionView {
    /// Calls that can still take an answer, in ask order.
    pub active: Vec<PendingUserQuestion>,
    /// Calls an answer settled, in settlement order.
    pub settled: Vec<SettledUserQuestion>,
}

/// Result of a timed foreground wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimedUserQuestionResult {
    /// The user answered inside the foreground window.
    Answer(AskUserQuestionAnswer),
    /// The foreground window closed; the question remains answerable as a continued call.
    Pending {
        /// Foreground tool call identity.
        call_id: ToolCallId,
    },
}

impl Serialize for TimedUserQuestionResult {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Answer(answer) => answer.serialize(serializer),
            Self::Pending { call_id } => {
                let mut object = Map::new();
                object.insert("pending".to_owned(), Value::Bool(true));
                object.insert(
                    "callId".to_owned(),
                    serde_json::to_value(call_id).map_err(serde::ser::Error::custom)?,
                );
                object.serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for TimedUserQuestionResult {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("pending").and_then(Value::as_bool) == Some(true) {
            let call_id = value
                .get("callId")
                .and_then(Value::as_str)
                .ok_or_else(|| serde::de::Error::custom("pending result requires callId"))?;
            return Ok(Self::Pending {
                call_id: ToolCallId::from(call_id),
            });
        }
        serde_json::from_value(value)
            .map(Self::Answer)
            .map_err(serde::de::Error::custom)
    }
}

/// Foreground-wait descriptor forwarded to answerer UIs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AskUserQuestionWait {
    /// Tool call the Client card is keyed by.
    pub call_id: ToolCallId,
    /// True for a foreground wait that requires a Client claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed: Option<bool>,
}

/// Lossless producer source shape. User-question replies are a producer extension of the
/// merge-extensible TypeScript `MessageSourceMap`; unknown future fields remain intact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageSource {
    /// Producer kind discriminator.
    pub kind: String,
    /// All kind-specific fields, losslessly preserved.
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl MessageSource {
    /// Source recorded for a late reply to a continued user question.
    pub fn user_question_reply(call_id: &ToolCallId) -> Self {
        let mut fields = Map::new();
        fields.insert(
            "callId".to_owned(),
            serde_json::to_value(call_id).unwrap_or(Value::Null),
        );
        fields.insert("outcome".to_owned(), Value::String("answered".to_owned()));
        Self {
            kind: "user-question-reply".to_owned(),
            fields,
        }
    }

    /// Whether this is the user-question reply source for `call_id`.
    pub fn is_user_question_reply(&self, call_id: &ToolCallId) -> bool {
        self.kind == "user-question-reply"
            && self.fields.get("callId").and_then(Value::as_str) == Some(call_id.as_str())
    }

    /// Reply call id, when this is a user-question reply source.
    pub fn user_question_call_id(&self) -> Option<ToolCallId> {
        if self.kind != "user-question-reply" {
            return None;
        }
        self.fields
            .get("callId")
            .and_then(Value::as_str)
            .map(ToolCallId::from)
    }
}

/// Exact content block subset produced by this package. Unknown blocks are preserved as values.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentBlock {
    /// Model-visible text.
    Text {
        /// Exact text.
        text: String,
    },
    /// Any other content block, retained losslessly.
    Other(Value),
}

impl ContentBlock {
    /// Text when this block is a text block.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            Self::Other(_) => None,
        }
    }
}

impl Serialize for ContentBlock {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text { text } => {
                let mut object = Map::new();
                object.insert("type".to_owned(), Value::String("text".to_owned()));
                object.insert("text".to_owned(), Value::String(text.clone()));
                object.serialize(serializer)
            }
            Self::Other(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("type").and_then(Value::as_str) == Some("text") {
            let text = value
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| serde::de::Error::custom("text content requires text"))?;
            return Ok(Self::Text {
                text: text.to_owned(),
            });
        }
        Ok(Self::Other(value))
    }
}

/// User-role message persisted and steered through the agent inbox.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserMessage {
    /// Stable identity preserved across every representation boundary.
    pub id: MessageId,
    /// Fixed role tag.
    pub role: String,
    /// Exact model-facing blocks.
    pub content: Vec<ContentBlock>,
    /// Producer source fields.
    pub source: MessageSource,
}

/// Create one identified user message. The UUID format matches the TypeScript `randomUUID` identity shape.
pub fn create_user_message(source: MessageSource, content: Vec<ContentBlock>) -> UserMessage {
    UserMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".to_owned(),
        content,
        source,
    }
}
