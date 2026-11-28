//! Controller snapshot types read by `client/tree.ts`.
//!
//! These are presentation-side projections, not transport authorities. The
//! field set is exactly the subset the workspace tree derivation reads,
//! including the projected `workingDirectory` and direct-child subagent
//! catalog.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

pub type SessionId = String;
pub type WorkspaceId = String;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SessionSummaryProjectionValues {
    pub working_directory: Option<String>,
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
    pub origin: Option<String>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub cwd: Option<String>,
    /// Retention counts by source. `mainView` is the selection authority used
    /// by the browser tree.
    #[serde(default)]
    pub retained_by: HashMap<String, u32>,
    #[serde(default)]
    pub projection_values: SessionSummaryProjectionValues,
}

impl SessionSummary {
    pub fn main_view_retained(&self) -> bool {
        self.retained_by.get("mainView").copied().unwrap_or(0) > 0
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SubagentCatalogEntry {
    pub id: SessionId,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SessionProjectionValues {
    pub working_directory: Option<String>,
    #[serde(default)]
    pub subagent_catalog: Vec<SubagentCatalogEntry>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct SessionProjectionSnapshot {
    pub values: SessionProjectionValues,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionListState {
    pub ids: Vec<SessionId>,
    pub by_id: HashMap<SessionId, SessionSummary>,
    pub projections_by_session: HashMap<SessionId, SessionProjectionSnapshot>,
}

impl SessionListState {
    /// Select the row retained by the main view. The controller contract has at
    /// most one such row; scanning values preserves that externally visible fact.
    pub fn main_session_id(&self) -> Option<&SessionId> {
        self.by_id
            .values()
            .find(|session| session.main_view_retained())
            .map(|session| &session.id)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct WorkspaceView {
    pub workspace_id: WorkspaceId,
    pub path: String,
    pub title: String,
    /// ISO-8601 creation timestamp. The TypeScript projection parses it with
    /// `Date.parse` while constructing group nodes.
    pub created_at: String,
    pub session_ids: Vec<SessionId>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionPendingInteractionStatus {
    Approval,
    PlanReview,
    Question,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatusSnapshotEntry {
    pub running: bool,
    pub pending_interaction: Option<SessionPendingInteractionStatus>,
    pub completion_unread: bool,
    pub completion_failed: bool,
}

pub type SessionStatuses = HashMap<SessionId, SessionStatusSnapshotEntry>;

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
