//! Wire-safe approval vocabulary and exact Session audit payload shapes.
//!
//! Rust migration of `packages/interaction/user-approval/src/types.ts`. The
//! string spellings serialized here are part of the durable Session format and
//! must not be renamed independently of the TypeScript implementation.

use std::collections::BTreeMap;
use std::fmt;

use dsh_core::ids::ToolCallId;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::uuid::Uuid;

/// Pairs one `approval/asked` audit event with its `approval/decided`.
///
/// The brand carries no runtime validation in TypeScript: every string can be
/// branded, while service-issued identifiers are fresh UUIDs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ApprovalRequestId(String);

impl ApprovalRequestId {
    /// Issue the service-owned fresh identifier for one request.
    pub fn new() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    /// Brand an existing raw string, mirroring `ApprovalRequestId(id)` in the
    /// TypeScript oracle.
    pub fn from_raw(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ApprovalRequestId {
    fn default() -> Self {
        Self::new()
    }
}

impl From<String> for ApprovalRequestId {
    fn from(value: String) -> Self {
        Self::from_raw(value)
    }
}

impl From<&str> for ApprovalRequestId {
    fn from(value: &str) -> Self {
        Self::from_raw(value)
    }
}

impl fmt::Display for ApprovalRequestId {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

/// Brand a string as an approval request identifier, mirroring the exported
/// `ApprovalRequestId(id)` function in the TypeScript oracle.
pub fn approval_request_id(id: impl Into<String>) -> ApprovalRequestId {
    ApprovalRequestId::from_raw(id)
}

/// Closed approval outcomes: a one-shot grant, explicit rejection, withdrawn
/// request, or unavailable answerer. Callers fail closed on `unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalOutcome {
    AllowedOnce,
    Rejected,
    Cancelled,
    Unavailable,
}

impl ApprovalOutcome {
    pub const ALL: [Self; 4] = [
        Self::AllowedOnce,
        Self::Rejected,
        Self::Cancelled,
        Self::Unavailable,
    ];

    /// The exact durable/wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowedOnce => "allowed-once",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == value)
    }
}

impl fmt::Display for ApprovalOutcome {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.as_str())
    }
}

/// A session's approval policy — what happens to an ask before any interactive
/// answerer sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalPolicy {
    /// Delegate to composed answerers; with none the chain fails closed.
    Ask,
    /// Never prompt anyone: every ask resolves `rejected` deterministically.
    Never,
}

impl ApprovalPolicy {
    pub const ALL: [Self; 2] = [Self::Ask, Self::Never];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Never => "never",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|policy| policy.as_str() == value)
    }

    /// The model-facing policy noun phrase used in live switch notices.
    pub fn notice_name(self) -> &'static str {
        match self {
            Self::Ask => "ask the user for approval",
            Self::Never => "never ask the user for approval",
        }
    }
}

impl fmt::Display for ApprovalPolicy {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.as_str())
    }
}

/// Every approval policy, for option advertisement and untrusted-string validation.
pub const APPROVAL_POLICIES: [ApprovalPolicy; 2] = ApprovalPolicy::ALL;

/// Model-facing statement for the deterministic `never` policy.
pub const NEVER_SENTENCE: &str = "Approval prompts are disabled in this session: actions that require approval are rejected automatically — do not request sandbox escalation (do not set `sandbox_permissions`).";

/// Model-facing statement for an interactive policy that may still fail closed.
pub const ASK_SENTENCE: &str = "Approval prompts are enabled in this session: operations that require approval may ask through the configured answerers; without an available answerer, the request fails closed.";

/// Payload of the log-only `approval/asked` audit event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalAskedPayload {
    pub id: ApprovalRequestId,
    pub tool_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<ToolCallId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Payload of the log-only `approval/decided` audit event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecidedPayload {
    pub id: ApprovalRequestId,
    pub outcome: ApprovalOutcome,
}

/// Payload of the durable `approval/policy` override event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalPolicyPayload {
    pub policy: ApprovalPolicy,
    /// Marks an override seeded into a child at delegation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ApprovalPolicySource>,
}

/// The only source marker defined by the Session event contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalPolicySource {
    Delegation,
}

/// Localized presentation-only reason. It is never persisted in approval audit
/// events; `en` is required and additional locale strings travel flat, as in
/// the TypeScript index-signature shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayReason {
    pub en: String,
    #[serde(flatten)]
    pub localized: BTreeMap<String, String>,
}

impl DisplayReason {
    pub fn english(text: impl Into<String>) -> Self {
        Self {
            en: text.into(),
            localized: BTreeMap::new(),
        }
    }
}

/// Content block in the exact model-message shape produced by
/// `createUserMessage` for a policy switch notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ApprovalContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
}

/// The declaration-merged `user-approval` message source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum UserApprovalMessageSource {
    #[serde(rename = "user-approval")]
    UserApproval,
}

/// User-role message injected into the issuing agent after a live policy
/// switch. This is a narrow local representation of the llm unit's message
/// type; it preserves the exact externally visible role/content/source/id
/// shape until that cross-lane type exposes declaration-merged sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserApprovalMessage {
    id: String,
    role: ApprovalMessageRole,
    content: Vec<ApprovalContentBlock>,
    source: UserApprovalMessageSource,
}

impl UserApprovalMessage {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn role(&self) -> ApprovalMessageRole {
        self.role
    }

    pub fn content(&self) -> &[ApprovalContentBlock] {
        &self.content
    }

    pub fn source(&self) -> UserApprovalMessageSource {
        self.source
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalMessageRole {
    #[serde(rename = "user")]
    User,
}

/// Create the fresh-id user message equivalent for one policy switch notice.
/// Private fields and slice/accessor reads mirror the oracle's deep-frozen
/// message without relying on interior mutability.
pub fn create_policy_switch_message(text: impl Into<String>) -> UserApprovalMessage {
    UserApprovalMessage {
        id: Uuid::new_v4().to_string(),
        role: ApprovalMessageRole::User,
        content: vec![ApprovalContentBlock::Text { text: text.into() }],
        source: UserApprovalMessageSource::UserApproval,
    }
}

/// Compose the exact live policy-switch notice injected as a user message.
pub fn policy_switch_notice(previous: ApprovalPolicy, next: ApprovalPolicy) -> String {
    format!(
        "The user changed the approval policy from \"{}\" to \"{}\".",
        previous.notice_name(),
        next.notice_name()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{json, to_value};

    #[test]
    fn audit_payloads_use_exact_session_spellings_and_omit_absent_fields() {
        let asked = ApprovalAskedPayload {
            id: ApprovalRequestId::from_raw("approval-1"),
            tool_name: "echo".to_owned(),
            call_id: None,
            reason: None,
        };
        assert_eq!(
            to_value(&asked).unwrap(),
            json!({"id":"approval-1","toolName":"echo"})
        );

        let decided = ApprovalDecidedPayload {
            id: asked.id,
            outcome: ApprovalOutcome::AllowedOnce,
        };
        assert_eq!(
            to_value(decided).unwrap(),
            json!({"id":"approval-1","outcome":"allowed-once"})
        );
    }

    #[test]
    fn policy_notice_message_matches_the_oracle_shape() {
        let text = policy_switch_notice(ApprovalPolicy::Ask, ApprovalPolicy::Never);
        assert_eq!(
            text,
            "The user changed the approval policy from \"ask the user for approval\" to \"never ask the user for approval\"."
        );
        let message = create_policy_switch_message(text.clone());
        let wire = to_value(&message).unwrap();
        assert_eq!(wire["role"], json!("user"));
        assert_eq!(wire["source"], json!({"kind":"user-approval"}));
        assert_eq!(wire["content"], json!([{"type":"text","text":text}]));
        assert!(wire["id"].as_str().is_some_and(|id| !id.is_empty()));
    }
}
