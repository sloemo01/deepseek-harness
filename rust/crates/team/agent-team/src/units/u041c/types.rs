//! Public Agent Teams identities, durable records, and service request values.
//!
//! Rust port of `packages/team/agent-team/src/types.ts`. Persistence field
//! names stay in the TypeScript camelCase wire form.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Identifies the implicit team rooted at one top-level Session.
pub type TeamId = String;
/// Stable identifier for one task in a Team.
pub type TeamTaskId = String;
/// Stable identifier for one durable peer message.
pub type TeamMessageId = String;
/// Session identity.
pub type SessionId = String;

/// Brand one root Session identity as its implicit Team identity.
pub fn team_id(id: &str) -> TeamId {
    id.to_string()
}

/// Brand a validated task id.
pub fn team_task_id(id: &str) -> TeamTaskId {
    id.to_string()
}

/// Brand a generated peer-message id.
pub fn team_message_id(id: &str) -> TeamMessageId {
    id.to_string()
}

/// Teammate lifecycle. Continuable children of the Lead are always `active`;
/// `provisioning` and `failed` appear only in historical roster records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TeamMemberPhase {
    Provisioning,
    Active,
    Failed,
}

/// Historical roster value written by earlier Team builds on every teammate
/// lifecycle change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberSnapshot {
    pub id: SessionId,
    pub name: String,
    pub description: String,
    pub provider: String,
    pub context: String,
    pub phase: TeamMemberPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Durable task lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamTaskStatus {
    Pending,
    InProgress,
    Completed,
    Deleted,
}

impl TeamTaskStatus {
    /// Wire string, identical to the TypeScript literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Deleted => "deleted",
        }
    }
}

/// Whole durable task snapshot; every mutation increments `revision`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTaskSnapshot {
    pub id: TeamTaskId,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: TeamTaskStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<SessionId>,
    /// Immutable agent path captured at assignment; absent on unnamed
    /// historical owners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_name: Option<String>,
    #[serde(rename = "blockedBy")]
    pub blocked_by: Vec<TeamTaskId>,
    #[serde(rename = "writeScopes")]
    pub write_scopes: Vec<String>,
}

/// Runtime-enriched task view returned to tools and hosts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTaskView {
    pub id: TeamTaskId,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: TeamTaskStatus,
    #[serde(rename = "blockedBy")]
    pub blocked_by: Vec<TeamTaskId>,
    #[serde(rename = "writeScopes")]
    pub write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<SessionId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_name: Option<String>,
    pub ready: bool,
    #[serde(rename = "writeScopeWarnings")]
    pub write_scope_warnings: Vec<String>,
}

/// Durable Team state published to browser clients through the Lead
/// Session's `agentTeam` projection. `failure` names the first rejected
/// persisted Team record; tasks then stay at the last valid state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamProjection {
    pub enabled: bool,
    pub tasks: Vec<TeamTaskView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// Team-service defaults and deployment limits.
#[derive(Debug, Clone, Copy)]
pub struct TeamServiceConfig {
    /// Enable new roots without a saved selection before their first step;
    /// defaults to false. Resumes retain saved mode.
    pub default_enabled: bool,
    /// Maximum non-deleted tasks retained by one Team.
    pub max_tasks: usize,
}

impl Default for TeamServiceConfig {
    fn default() -> Self {
        Self {
            default_enabled: false,
            max_tasks: 256,
        }
    }
}

/// Input for creating one shared task.
#[derive(Debug, Clone, Default)]
pub struct CreateTeamTaskRequest {
    pub subject: String,
    pub description: String,
    pub blocked_by: Vec<TeamTaskId>,
    pub write_scopes: Vec<String>,
}

/// Supported task mutation actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamTaskAction {
    Claim,
    Release,
    Edit,
    SetDependencies,
    Complete,
    Reopen,
    Reassign,
    Delete,
}

/// Compare-and-set mutation of one shared task.
#[derive(Debug, Clone, Default)]
pub struct UpdateTeamTaskRequest {
    pub task_id: TeamTaskId,
    pub expected_revision: u64,
    pub action: Option<TeamTaskAction>,
    pub subject: Option<String>,
    pub description: Option<String>,
    pub blocked_by: Option<Vec<TeamTaskId>>,
    pub write_scopes: Option<Vec<String>>,
    pub owner: Option<SessionId>,
}
