//! Pure types of the goal domain plus the durable payload vocabulary.
//!
//! Rust port of `packages/goal/goal/src/types.ts` and the runtime constants
//! of `runtime.ts`. Persistence field names stay in the TypeScript
//! camelCase wire form.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Version of the goal change embedded in durable `goal/change` events.
pub const GOAL_CHANGE_VERSION: u64 = 1;

/// Identifies one goal across its durable revisions.
pub type GoalId = String;

/// Brand a string as a goal id.
pub fn goal_id(id: &str) -> GoalId {
    id.to_string()
}

/// Compare-and-set identity for one exact goal revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalRef {
    /// Stable goal identity.
    pub id: GoalId,
    /// Positive revision; every durable mutation increments it.
    pub revision: u64,
}

/// Input whose omitted round cap is resolved by the service configuration.
#[derive(Debug, Clone)]
pub struct CreateGoalRequest {
    pub objective: String,
    pub max_goal_rounds: Option<u64>,
}

/// Wire-safe acknowledgement of one created goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateGoalResult {
    pub r#ref: GoalRef,
}

/// Fields changed by an edit; at least one must be present.
#[derive(Debug, Clone, Default)]
pub struct EditGoalRequest {
    pub objective: Option<String>,
    pub max_goal_rounds: Option<u64>,
}

/// Durable continuation phase. Activation is process-local and separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalPhase {
    Active,
    Paused,
    Blocked,
    Complete,
}

impl GoalPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
            Self::Complete => "complete",
        }
    }
}

/// Machine-routable and human-readable explanation for a blocked goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalBlockReason {
    /// Stable lower-kebab-case classification chosen by the blocking policy.
    pub code: String,
    /// Non-empty explanation shown to humans and models.
    pub message: String,
}

/// Full durable state written by every non-clear goal mutation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalSnapshot {
    pub id: GoalId,
    pub revision: u64,
    /// Human-requested completion objective.
    pub objective: String,
    /// Durable lifecycle phase.
    pub phase: GoalPhase,
    /// Present exactly while `phase` is `blocked`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<GoalBlockReason>,
    /// Total admitted goal-round cap.
    #[serde(rename = "maxGoalRounds")]
    pub max_goal_rounds: u64,
}

impl GoalSnapshot {
    pub fn goal_ref(&self) -> GoalRef {
        GoalRef {
            id: self.id.clone(),
            revision: self.revision,
        }
    }
}

/// Whether this live process may automatically continue an active goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalActivation {
    Armed,
    Disarmed,
}

impl GoalActivation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Armed => "armed",
            Self::Disarmed => "disarmed",
        }
    }
}

/// Current goal projection, including values derived from the session log.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalView {
    pub snapshot: GoalSnapshot,
    /// Highest admitted round number for this goal.
    pub rounds_started: u64,
    /// Epoch milliseconds of the create mutation.
    pub created_at: f64,
    /// Epoch milliseconds of the latest mutation.
    pub updated_at: f64,
    /// Process-local continuation eligibility; never persisted.
    pub activation: GoalActivation,
}

/// The `goal` projection value: the current durable goal with replay
/// counters.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalProjection {
    pub goal: GoalSnapshot,
    pub rounds_started: u64,
    pub created_at: f64,
    pub updated_at: f64,
}

/// Strict checkpoint state used to derive the current goal client value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GoalProjectionState {
    /// Latest valid current goal, or null before creation and after clear.
    pub current: Option<GoalProjection>,
    /// Goal identities already created in this Session, retained to reject
    /// reuse.
    pub seen_goal_ids: Vec<GoalId>,
    /// First strict replay failure, or null while the durable stream is
    /// valid.
    pub failure: Option<String>,
}

/// Goal state-changing verbs recorded in the durable source change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalOperation {
    Create,
    Edit,
    Pause,
    Resume,
    Complete,
    Block,
    Clear,
}

impl GoalOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Edit => "edit",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Complete => "complete",
            Self::Block => "block",
            Self::Clear => "clear",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "create" => Self::Create,
            "edit" => Self::Edit,
            "pause" => Self::Pause,
            "resume" => Self::Resume,
            "complete" => Self::Complete,
            "block" => Self::Block,
            "clear" => Self::Clear,
            _ => return None,
        })
    }
}

/// Full-snapshot goal mutation committed by a durable `goal/change` event.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalSnapshotChangeMeta {
    pub operation: GoalOperation,
    pub goal: GoalSnapshot,
    pub rounds_started: u64,
    pub created_at: f64,
    pub updated_at: f64,
}

/// Tombstone retained when the current goal is cleared.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalClearChangeMeta {
    pub cleared: GoalRef,
    pub cleared_at: f64,
}

/// Durable change union carried by the goal domain's own session event.
#[derive(Debug, Clone, PartialEq)]
pub enum GoalChangeMeta {
    Snapshot(GoalSnapshotChangeMeta),
    Clear(GoalClearChangeMeta),
}

impl GoalChangeMeta {
    pub fn operation(&self) -> GoalOperation {
        match self {
            Self::Snapshot(change) => change.operation,
            Self::Clear(_) => GoalOperation::Clear,
        }
    }
}

/// Message attribution for admitted continuation rounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalMessageSource {
    pub goal_id: GoalId,
    pub revision: u64,
    /// Positive admitted continuation round.
    pub round: u64,
}

/// Pure replay fold of durable goal facts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoldedGoal {
    /// Current goal, absent after a clear or before the first create.
    pub goal: Option<GoalSnapshot>,
    /// Highest admitted round for the current goal.
    pub rounds_started: u64,
    /// Current goal creation time, absent without a current goal.
    pub created_at: Option<f64>,
    /// Current goal mutation time, absent without a current goal.
    pub updated_at: Option<f64>,
    /// Latest mutation ref, including a clear tombstone.
    pub last_ref: Option<GoalRef>,
}

/// Live notification after one durable goal mutation commits.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalChanged {
    pub operation: GoalOperation,
    pub r#ref: GoalRef,
    /// Absent for a clear tombstone.
    pub goal: Option<GoalView>,
}

/// Stable error codes for rejected goal reads and mutations.
pub type GoalErrorCode = &'static str;

/// Error returned by the goal domain boundary.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct GoalError {
    pub message: String,
    pub code: GoalErrorCode,
}

impl GoalError {
    pub fn new(message: impl Into<String>, code: GoalErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}
