//! Pure plan-domain types, ported from `packages/plan/plan-mode/src/types.ts`
//! plus the small message/answer shapes this unit consumes at its facades.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Opaque command instance identifier. The canonical brand is owned by the
/// commands crate; this narrow local brand keeps plan state strongly typed
/// until that cross-lane API exists.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandId(String);

impl CommandId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque message identifier. The canonical brand belongs to the llm/session
/// lane; locally it is a UUIDv4 string exactly as `createUserMessage` emits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(String);

impl MessageId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn fresh() -> Self {
        Self(dsh_prelude::uuid::Uuid::new_v4().to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Opaque session key used only as the owner of pending in-memory selections.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlanSessionKey(String);

impl PlanSessionKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The plan projection's wire value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanProjection {
    /// Logged state in force (the last `plan/mode`, inactive before the first).
    pub active: bool,
    /// Whether a logged `/plan` selection targets another state and remains outstanding.
    pub pending: bool,
}

/// The latest plan command awaiting its paired settlement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunningPlanCommand {
    pub command_id: CommandId,
    pub wanted: bool,
}

/// Host state used to derive [`PlanProjection`]. This is state version 5 of
/// the TypeScript projection definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanUnitState {
    /// Logged plan mode.
    pub active: bool,
    /// The selection's target mode; `None` when no selection is outstanding.
    pub wanted: Option<bool>,
    /// The latest plan command awaiting its paired settlement.
    pub running: Option<RunningPlanCommand>,
    /// Whether a logged `plan/mode` has ever activated plan mode in this Session.
    pub entered: bool,
}

impl Default for PlanUnitState {
    fn default() -> Self {
        plan_unit_initial_state()
    }
}

/// The projection's exact initial fold value.
pub fn plan_unit_initial_state() -> PlanUnitState {
    PlanUnitState {
        active: false,
        wanted: None,
        running: None,
        entered: false,
    }
}

/// One user-visible text/content block. Attachments remain raw JSON because
/// their owning attachment lane has not landed; order and bytes are preserved.
///
/// Text blocks use the Session wire shape `{ "type": "text", "text": "..." }`.
#[derive(Debug, Clone, PartialEq)]
pub enum PlanContentBlock {
    Text { text: String },
    Raw(Value),
}

impl PlanContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            Self::Raw(_) => None,
        }
    }
}

impl Serialize for PlanContentBlock {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text { text } => {
                serde_json::json!({ "type": "text", "text": text }).serialize(serializer)
            }
            Self::Raw(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for PlanContentBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("type").and_then(Value::as_str) == Some("text")
            && let Some(text) = value.get("text").and_then(Value::as_str)
        {
            return Ok(Self::Text {
                text: text.to_owned(),
            });
        }
        Ok(Self::Raw(value))
    }
}

/// Source metadata of the notices this unit injects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PlanMessageSource {
    /// A real user-authored or user-command-carried message.
    User,
    /// A plan-mode transition notice; `form` is `notice` and `summary` repeats
    /// the one-sentence text, matching the TypeScript `plan-mode` source.
    #[serde(rename = "plan-mode")]
    PlanMode { form: String, summary: String },
}

/// Identified user-role message shape exchanged with the session/agent
/// facades. This is the same durable wire shape produced by the oracle's
/// `createUserMessage`: fresh UUID `id`, role `user`, content, and source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanUserMessage {
    pub id: MessageId,
    pub role: String,
    pub content: Vec<PlanContentBlock>,
    pub source: PlanMessageSource,
}

impl PlanUserMessage {
    /// Create one identified immutable-equivalent user message. Rust callers
    /// treat the value as immutable after construction; the facade boundary is
    /// the publication point corresponding to the oracle's deep freeze.
    pub fn new(content: Vec<PlanContentBlock>, source: PlanMessageSource) -> Self {
        Self {
            id: MessageId::fresh(),
            role: "user".to_owned(),
            content,
            source,
        }
    }
}

/// One selected answer entry for the plan-review question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanReviewAnswerEntry {
    pub id: String,
    #[serde(default)]
    pub selected: Vec<String>,
    #[serde(default)]
    pub custom: Option<String>,
}

/// Answer payload returned by the user-questions facade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanReviewAnswers {
    #[serde(default)]
    pub answers: Vec<PlanReviewAnswerEntry>,
}
