//! Shared task boards owned by subagent tree roots.
//!
//! Rust port of `packages/team/agent-team/src` — the Service Definition and
//! domain implementation of the Agent Teams seam. The service surface mirrors
//! `TeamService`: mode selection, task creation, reads, and compare-and-set
//! mutation, all backed by the exact live Lead Session log through the
//! [`TeamJournalBackend`] facade.

pub mod board;
pub mod domain;
pub mod projection;
pub mod types;

pub use board::{TeamAgent, TeamJournal, TeamJournalBackend, TeamSubagents, TeamTaskBoard};
pub use domain::{
    TeamError, TeamTaskGraphError, TeamTaskGraphViolation, assert_task_graph_candidate,
    project_task_view, required_text, task_ready, write_scope,
};
pub use projection::{
    TeamEvent, TeamProjectionState, TeamState, TeamTaskEventData, empty_team_state,
    team_projection_apply, team_projection_view, validate_task_snapshot,
};
pub use types::*;

use std::sync::Arc;

pub const DEFAULT_MAX_TASKS: usize = 256;

/// Agent Teams service backed by the exact live Lead Session log.
///
/// The cordis-facing wiring (projection registration, `agent/created`
/// default-enablement, Remote exposure) belongs to the integration layer;
/// this type owns the domain operations with their exact validation and
/// error codes.
pub struct TeamService {
    board: Arc<TeamTaskBoard>,
    subagents: Arc<dyn TeamSubagents>,
    journal: Arc<TeamJournal>,
    default_enabled: bool,
}

impl TeamService {
    pub fn new(
        journal: Arc<TeamJournal>,
        subagents: Arc<dyn TeamSubagents>,
        max_tasks: usize,
        default_enabled: bool,
    ) -> Result<Self, TeamError> {
        if max_tasks < 1 {
            return Err(TeamError::new(
                "maxTasks must be a positive safe integer",
                "TEAM_INVALID_CONFIG",
            ));
        }
        Ok(Self {
            board: Arc::new(TeamTaskBoard::new(
                journal.clone(),
                subagents.clone(),
                max_tasks,
            )),
            subagents,
            journal,
            default_enabled,
        })
    }

    pub fn default_enabled(&self) -> bool {
        self.default_enabled
    }

    /// Read the Team selection shared by the caller's subagent tree.
    pub fn is_enabled(&self, caller: &Arc<dyn TeamAgent>) -> Result<bool, TeamError> {
        let root = self.subagents.root_of(caller.as_ref());
        let state = self.journal.state(root.as_ref());
        match state {
            Ok(state) => Ok(state.enabled == Some(true)),
            Err(error) => Err(error),
        }
    }

    /// Create one unowned pending task in the Team Lead log.
    pub async fn create_task(
        &self,
        caller: &Arc<dyn TeamAgent>,
        request: &CreateTeamTaskRequest,
    ) -> Result<TeamTaskView, TeamError> {
        let root = self.subagents.root_of(caller.as_ref());
        self.board.create(caller, &root, request).await
    }

    /// Return one task, including a deleted tombstone.
    pub fn get_task(
        &self,
        caller: &Arc<dyn TeamAgent>,
        id: &str,
    ) -> Result<TeamTaskView, TeamError> {
        let root = self.subagents.root_of(caller.as_ref());
        self.board.get(root.as_ref(), id)
    }

    /// List current non-deleted tasks in numeric creation order.
    pub fn list_tasks(&self, caller: &Arc<dyn TeamAgent>) -> Result<Vec<TeamTaskView>, TeamError> {
        let root = self.subagents.root_of(caller.as_ref());
        self.board.list(root.as_ref())
    }

    /// Compare-and-set one authorized task transition.
    pub async fn update_task(
        &self,
        caller: &Arc<dyn TeamAgent>,
        request: &UpdateTeamTaskRequest,
    ) -> Result<TeamTaskView, TeamError> {
        let root = self.subagents.root_of(caller.as_ref());
        self.board.update(caller, &root, request).await
    }
}
