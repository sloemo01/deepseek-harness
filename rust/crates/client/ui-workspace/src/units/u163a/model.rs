//! Client-side Workspace and Session projections consumed by workspace navigation.
//!
//! These types mirror the JSON-compatible controller snapshots exactly at the
//! fields workspace navigation reads. Controller crates own the transport and
//! persistence authorities; this module deliberately stays presentation-side.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

pub type SessionId = String;
pub type WorkspaceId = String;
pub type TabId = String;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub enum SnapshotPhase {
    #[default]
    Connecting,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: SessionId,
    pub title: Option<String>,
    #[serde(default)]
    pub blank: bool,
    /// `subagent` rows are represented in their parent's catalog rather than
    /// in the top-level navigation list.
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub cwd: Option<String>,
    /// Retention counts by source. `mainView` is the selection authority used
    /// by the browser tree.
    #[serde(default)]
    pub retained_by: HashMap<String, u32>,
    /// Cached projection values. Only string values are presentation-relevant
    /// here, notably `agentPreset`.
    #[serde(default)]
    pub projection_values: HashMap<String, String>,
}

impl SessionSummary {
    pub fn main_view_retained(&self) -> bool {
        self.retained_by.get("mainView").copied().unwrap_or(0) > 0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentCatalogEntry {
    pub id: SessionId,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionProjectionValues {
    pub subagent_catalog: Vec<SubagentCatalogEntry>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionListState {
    pub ids: Vec<SessionId>,
    pub by_id: HashMap<SessionId, SessionSummary>,
    pub projections_by_session: HashMap<SessionId, SessionProjectionValues>,
    pub phase: SnapshotPhase,
}

impl SessionListState {
    pub fn main_session_id(&self) -> Option<&SessionId> {
        self.by_id
            .values()
            .find(|s| s.main_view_retained())
            .map(|s| &s.id)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct WorkspaceView {
    pub workspace_id: WorkspaceId,
    pub path: String,
    pub title: String,
    /// ISO-8601 creation timestamp. The TypeScript projection parses it with
    /// `Date.parse`; parsing is deliberately deferred to behavior that needs it.
    pub created_at: String,
    pub session_ids: Vec<SessionId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceSnapshot {
    pub items: Vec<WorkspaceView>,
    pub pinned_session_ids: Vec<SessionId>,
    pub archived_session_ids: Vec<SessionId>,
    pub phase: SnapshotPhase,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum PendingInteractionKind {
    Approval,
    PlanReview,
    Question,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    pub running: bool,
    pub pending_interaction: Option<PendingInteractionKind>,
    pub completion_unread: bool,
    pub completion_failed: bool,
}

pub type SessionStatuses = HashMap<SessionId, SessionStatus>;

#[derive(Clone, Debug, PartialEq)]
pub struct SessionSearchResultItem {
    pub session_id: SessionId,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContentSearchPage {
    pub items: Vec<SessionSearchResultItem>,
    pub has_more: bool,
}
