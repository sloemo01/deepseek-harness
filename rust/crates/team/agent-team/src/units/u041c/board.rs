//! Shared Team task DAG commands, journal serialization, and the service
//! surface.
//!
//! Rust port of `task-board.ts`, `journal.ts`, and `index.ts` from
//! `packages/team/agent-team/src`.
//!
//! Cross-lane facades (documented, narrow):
//! - [`TeamAgent`]: the exact live agent (identity, session id) the domain
//!   authorizes against.
//! - [`TeamJournal`]: the Lead-log transaction owner: reading authoritative
//!   Team state, serializing mutations, and appending durable task revisions
//!   with flush confirmation.
//! - [`TeamSubagents`]: the `ctx.subagents` surface reduced to root
//!   resolution, self naming, and continuable-descendant listing.

use super::domain::TeamTaskGraphViolation;
use super::domain::{
    TeamError, assert_task_graph_candidate, project_task_view, required_text, task_ready,
    write_scope,
};
use super::projection::TeamState;
use super::types::{
    CreateTeamTaskRequest, SessionId, TeamTaskAction, TeamTaskId, TeamTaskSnapshot, TeamTaskStatus,
    TeamTaskView, UpdateTeamTaskRequest, team_task_id,
};
use dsh_prelude::async_trait;
use dsh_prelude::tokio::sync::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

fn graph_error_code(violation: TeamTaskGraphViolation) -> &'static str {
    match violation {
        TeamTaskGraphViolation::Missing => "TEAM_TASK_NOT_FOUND",
        TeamTaskGraphViolation::Duplicate => "TEAM_INVALID_ARGUMENT",
        TeamTaskGraphViolation::Cycle => "TEAM_TASK_DEPENDENCY_CYCLE",
    }
}

/// Narrow cross-lane facade for a live agent.
pub trait TeamAgent: Send + Sync {
    /// Agent identity, equal to its Session id for root agents.
    fn id(&self) -> SessionId;
}

/// Narrow cross-lane facade for the subagent discovery surface.
#[async_trait]
pub trait TeamSubagents: Send + Sync {
    /// Live subagent tree root of one exact live agent.
    fn root_of(&self, caller: &dyn TeamAgent) -> Arc<dyn TeamAgent>;
    /// Durable agent path of the exact agent; equals its id when unnamed.
    fn self_name(&self, agent: &dyn TeamAgent) -> String;
    /// Continuable descendants of one root: (id, path) pairs.
    async fn continuable_descendants(
        &self,
        root_id: &str,
    ) -> Result<Vec<(SessionId, Option<String>)>, TeamError>;
}

/// Narrow cross-lane facade for the Lead-log journal: transaction order,
/// authoritative reads, and committed event publication.
#[async_trait]
pub trait TeamJournalBackend: Send + Sync {
    /// Read authoritative Team state for one exact live Lead.
    fn state(&self, root: &dyn TeamAgent) -> Result<TeamState, TeamError>;
    /// Append and flush one task revision.
    ///
    /// Fails with `TEAM_TASK_PERSISTENCE_UNCONFIRMED` after append when flush
    /// fails or has no listener; read the task before retrying.
    async fn append_and_flush(
        &self,
        root: &dyn TeamAgent,
        task: &TeamTaskSnapshot,
    ) -> Result<(), TeamError>;
}

/// Serialized Team transactions over the exact live Lead Session log.
pub struct TeamJournal {
    backend: Arc<dyn TeamJournalBackend>,
    tails: Mutex<HashMap<SessionId, Arc<Mutex<()>>>>,
}

impl TeamJournal {
    pub fn new(backend: Arc<dyn TeamJournalBackend>) -> Self {
        Self {
            backend,
            tails: Mutex::new(HashMap::new()),
        }
    }

    /// Read authoritative Team state for one exact live Lead.
    pub fn state(&self, root: &dyn TeamAgent) -> Result<TeamState, TeamError> {
        self.backend.state(root)
    }

    /// Serialize one Lead's asynchronous mutation operation. Operations on
    /// one root run in arrival order; independent roots proceed concurrently.
    pub async fn transact<T, F, Fut>(&self, root_id: &str, operation: F) -> Result<T, TeamError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, TeamError>>,
    {
        let lock = {
            let mut tails = self.tails.lock().await;
            tails
                .entry(root_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        let result = operation().await;
        {
            let mut tails = self.tails.lock().await;
            if tails
                .get(root_id)
                .is_some_and(|entry| Arc::ptr_eq(entry, &lock))
            {
                tails.remove(root_id);
            }
        }
        result
    }

    /// Append and flush one task revision.
    pub async fn append_and_flush(
        &self,
        root: &dyn TeamAgent,
        task: &TeamTaskSnapshot,
    ) -> Result<(), TeamError> {
        self.backend.append_and_flush(root, task).await
    }
}

/// Owns Team task limits, authorization, transitions, and derived views.
pub struct TeamTaskBoard {
    journal: Arc<TeamJournal>,
    subagents: Arc<dyn TeamSubagents>,
    max_tasks: usize,
}

impl TeamTaskBoard {
    pub fn new(
        journal: Arc<TeamJournal>,
        subagents: Arc<dyn TeamSubagents>,
        max_tasks: usize,
    ) -> Self {
        Self {
            journal,
            subagents,
            max_tasks,
        }
    }

    fn state(&self, root: &dyn TeamAgent) -> Result<TeamState, TeamError> {
        let state = self.journal.state(root)?;
        if state.enabled != Some(true) {
            return Err(TeamError::new(
                "enable Agent Teams for this Session before using the task board",
                "TEAM_DISABLED",
            ));
        }
        Ok(state)
    }

    /// Create one unowned pending task in the Team Lead log.
    pub async fn create(
        &self,
        caller: &Arc<dyn TeamAgent>,
        root: &Arc<dyn TeamAgent>,
        request: &CreateTeamTaskRequest,
    ) -> Result<TeamTaskView, TeamError> {
        let root_id = root.id();
        self.journal
            .transact(&root_id, || async {
                let state = self.state(root.as_ref())?;
                let active = state
                    .tasks
                    .iter()
                    .filter(|task| task.status != TeamTaskStatus::Deleted)
                    .count();
                if active >= self.max_tasks {
                    return Err(TeamError::new(
                        format!("Team task limit {} reached", self.max_tasks),
                        "TEAM_TASK_LIMIT",
                    ));
                }
                let id = team_task_id(&format!("task-{}", state.next_task_number));
                if state.tasks.iter().any(|task| task.id == id) {
                    return Err(TeamError::new(
                        "Team task id space exhausted",
                        "TEAM_TASK_LIMIT",
                    ));
                }
                let task = TeamTaskSnapshot {
                    id,
                    revision: 1,
                    subject: required_text(&request.subject, "subject", 200)?,
                    description: required_text(&request.description, "description", 16_384)?,
                    status: TeamTaskStatus::Pending,
                    owner_id: None,
                    owner_name: None,
                    blocked_by: self.dependencies(&request.blocked_by, &state, None)?,
                    write_scopes: self.write_scopes(&request.write_scopes)?,
                };
                self.assert_task_graph(&state, &task)?;
                // The transaction queue may outlive its caller.
                self.subagents.root_of(caller.as_ref());
                self.journal.append_and_flush(root.as_ref(), &task).await?;
                Ok(project_task_view(&state, &task))
            })
            .await
    }

    /// Return one task, including a deleted tombstone.
    pub fn get(&self, root: &dyn TeamAgent, id: &str) -> Result<TeamTaskView, TeamError> {
        let state = self.state(root)?;
        let task = state
            .tasks
            .iter()
            .find(|candidate| &candidate.id == id)
            .ok_or_else(|| {
                TeamError::new(
                    format!("team task \"{id}\" not found"),
                    "TEAM_TASK_NOT_FOUND",
                )
            })?;
        Ok(project_task_view(&state, task))
    }

    /// List current non-deleted tasks in numeric creation order.
    pub fn list(&self, root: &dyn TeamAgent) -> Result<Vec<TeamTaskView>, TeamError> {
        let state = self.state(root)?;
        Ok(state
            .tasks
            .iter()
            .filter(|task| task.status != TeamTaskStatus::Deleted)
            .map(|task| project_task_view(&state, task))
            .collect())
    }

    /// Compare-and-set one authorized task transition.
    pub async fn update(
        &self,
        caller: &Arc<dyn TeamAgent>,
        root: &Arc<dyn TeamAgent>,
        request: &UpdateTeamTaskRequest,
    ) -> Result<TeamTaskView, TeamError> {
        let root_id = root.id();
        let caller_id = caller.id();
        self.journal
            .transact(&root_id, || async {
                let state = self.state(root.as_ref())?;
                let current = state
                    .tasks
                    .iter()
                    .find(|task| task.id == request.task_id)
                    .cloned()
                    .ok_or_else(|| {
                        TeamError::new(
                            format!("team task \"{}\" not found", request.task_id),
                            "TEAM_TASK_NOT_FOUND",
                        )
                    })?;
                if current.revision != request.expected_revision {
                    return Err(TeamError::new(
                        format!(
                            "stale team task \"{}\" revision {}; current revision is {}",
                            current.id, request.expected_revision, current.revision
                        ),
                        "TEAM_TASK_STALE_REVISION",
                    ));
                }
                if current.status == TeamTaskStatus::Deleted {
                    return Err(TeamError::new(
                        format!("team task \"{}\" is deleted", current.id),
                        "TEAM_TASK_DELETED",
                    ));
                }
                let lead = caller_id == root_id;
                let owner = current.owner_id.as_ref() == Some(&caller_id);
                let authorize_owner = |action: &dyn std::fmt::Display| -> Result<(), TeamError> {
                    let _ = action;
                    if !lead && !owner {
                        return Err(TeamError::new(
                            "task mutation requires its owner or Team Lead",
                            "TEAM_TASK_UNAUTHORIZED",
                        ));
                    }
                    Ok(())
                };
                let action = request.action.ok_or_else(|| {
                    TeamError::new("unsupported task action undefined", "TEAM_INVALID_ARGUMENT")
                })?;
                let next: TeamTaskSnapshot = match action {
                    TeamTaskAction::Claim => {
                        if current.owner_id.is_some() {
                            return Err(TeamError::new(
                                format!("team task \"{}\" is already owned", current.id),
                                "TEAM_TASK_BLOCKED",
                            ));
                        }
                        if current.status != TeamTaskStatus::Pending {
                            return Err(TeamError::new(
                                format!(
                                    "team task \"{}\" is {}; claim requires pending",
                                    current.id,
                                    current.status.as_str()
                                ),
                                "TEAM_TASK_BLOCKED",
                            ));
                        }
                        if !task_ready(&state, &current) {
                            return Err(TeamError::new(
                                format!(
                                    "team task \"{}\" has unfinished dependencies; complete them before claiming",
                                    current.id
                                ),
                                "TEAM_TASK_BLOCKED",
                            ));
                        }
                        let name = self.subagents.self_name(caller.as_ref());
                        TeamTaskSnapshot {
                            status: TeamTaskStatus::InProgress,
                            owner_id: Some(caller_id.clone()),
                            owner_name: if name == caller_id { None } else { Some(name) },
                            ..without_owner(&current)
                        }
                    }
                    TeamTaskAction::Release => {
                        authorize_owner(&"release")?;
                        if current.status != TeamTaskStatus::InProgress {
                            return Err(TeamError::new(
                                "only an in-progress task can be released",
                                "TEAM_TASK_INVALID_TRANSITION",
                            ));
                        }
                        without_owner(&TeamTaskSnapshot {
                            status: TeamTaskStatus::Pending,
                            ..current.clone()
                        })
                    }
                    TeamTaskAction::Edit => {
                        authorize_owner(&"edit")?;
                        if request.subject.is_none()
                            && request.description.is_none()
                            && request.write_scopes.is_none()
                        {
                            return Err(TeamError::new(
                                "task edit requires subject, description, or write_scopes",
                                "TEAM_INVALID_ARGUMENT",
                            ));
                        }
                        let mut next = current.clone();
                        if let Some(subject) = &request.subject {
                            next.subject = required_text(subject, "subject", 200)?;
                        }
                        if let Some(description) = &request.description {
                            next.description = required_text(description, "description", 16_384)?;
                        }
                        if let Some(scopes) = &request.write_scopes {
                            next.write_scopes = self.write_scopes(scopes)?;
                        }
                        next
                    }
                    TeamTaskAction::SetDependencies => {
                        authorize_owner(&"set_dependencies")?;
                        let Some(blocked_by) = &request.blocked_by else {
                            return Err(TeamError::new(
                                "set_dependencies requires blocked_by",
                                "TEAM_INVALID_ARGUMENT",
                            ));
                        };
                        TeamTaskSnapshot {
                            blocked_by: self.dependencies(blocked_by, &state, Some(&current.id))?,
                            ..current.clone()
                        }
                    }
                    TeamTaskAction::Complete => {
                        authorize_owner(&"complete")?;
                        if current.status != TeamTaskStatus::InProgress {
                            return Err(TeamError::new(
                                "only an in-progress task can complete",
                                "TEAM_TASK_INVALID_TRANSITION",
                            ));
                        }
                        TeamTaskSnapshot {
                            status: TeamTaskStatus::Completed,
                            ..current.clone()
                        }
                    }
                    TeamTaskAction::Reopen => {
                        authorize_owner(&"reopen")?;
                        if current.status != TeamTaskStatus::Completed {
                            return Err(TeamError::new(
                                "only a completed task can reopen",
                                "TEAM_TASK_INVALID_TRANSITION",
                            ));
                        }
                        without_owner(&TeamTaskSnapshot {
                            status: TeamTaskStatus::Pending,
                            ..current.clone()
                        })
                    }
                    TeamTaskAction::Reassign => {
                        if !lead {
                            return Err(TeamError::new(
                                "only the Team Lead can reassign tasks",
                                "TEAM_LEAD_REQUIRED",
                            ));
                        }
                        if !matches!(
                            current.status,
                            TeamTaskStatus::Pending | TeamTaskStatus::InProgress
                        ) {
                            return Err(TeamError::new(
                                "only a pending or in-progress task can be reassigned",
                                "TEAM_TASK_INVALID_TRANSITION",
                            ));
                        }
                        let Some(target) = &request.owner else {
                            // Omitting the owner unassigns back to pending.
                            let mut next = without_owner(&current);
                            next.status = TeamTaskStatus::Pending;
                            return self
                                .commit(root.as_ref(), &state, next, &current)
                                .await;
                        };
                        if !task_ready(&state, &current) {
                            return Err(TeamError::new(
                                format!("team task \"{}\" is blocked", current.id),
                                "TEAM_TASK_BLOCKED",
                            ));
                        }
                        let (owner_id, owner_name) = self
                            .resolve_assignee(root.as_ref(), target)
                            .await?;
                        TeamTaskSnapshot {
                            status: TeamTaskStatus::InProgress,
                            owner_id: Some(owner_id),
                            owner_name,
                            ..without_owner(&current)
                        }
                    }
                    TeamTaskAction::Delete => {
                        authorize_owner(&"delete")?;
                        let dependent = state.tasks.iter().find(|task| {
                            task.status != TeamTaskStatus::Deleted
                                && task.id != current.id
                                && task.blocked_by.contains(&current.id)
                        });
                        if let Some(dependent) = dependent {
                            return Err(TeamError::new(
                                format!(
                                    "team task \"{}\" still blocks \"{}\"",
                                    current.id, dependent.id
                                ),
                                "TEAM_TASK_HAS_DEPENDENTS",
                            ));
                        }
                        TeamTaskSnapshot {
                            status: TeamTaskStatus::Deleted,
                            ..current.clone()
                        }
                    }
                };
                self.commit(root.as_ref(), &state, next, &current).await
            })
            .await
    }

    /// Revision-bump, validate, append, and view one transition.
    async fn commit(
        &self,
        root: &dyn TeamAgent,
        state: &TeamState,
        next: TeamTaskSnapshot,
        current: &TeamTaskSnapshot,
    ) -> Result<TeamTaskView, TeamError> {
        let task = TeamTaskSnapshot {
            revision: current.revision + 1,
            ..next
        };
        self.assert_task_graph(state, &task)?;
        // Queueing and assignee discovery may outlive the caller.
        self.journal.append_and_flush(root, &task).await?;
        Ok(project_task_view(state, &task))
    }

    /// Resolve a task owner through the same durable tree used by Agent
    /// discovery.
    async fn resolve_assignee(
        &self,
        root: &dyn TeamAgent,
        target: &str,
    ) -> Result<(SessionId, Option<String>), TeamError> {
        if target == root.id() {
            return Ok((target.to_string(), Some(self.subagents.self_name(root))));
        }
        let descendants = self.subagents.continuable_descendants(&root.id()).await?;
        if let Some((id, path)) = descendants.into_iter().find(|(id, _)| id == target) {
            return Ok((id, path));
        }
        Err(TeamError::new(
            format!("agent \"{target}\" is not a continuable descendant of this task board's root"),
            "TEAM_MEMBER_NOT_FOUND",
        ))
    }

    /// Validate and de-duplicate dependency ids against the current task
    /// graph.
    fn dependencies(
        &self,
        values: &[TeamTaskId],
        state: &TeamState,
        self_id: Option<&str>,
    ) -> Result<Vec<TeamTaskId>, TeamError> {
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        for id in values {
            if Some(id.as_str()) == self_id {
                return Err(TeamError::new(
                    "a team task cannot block itself",
                    "TEAM_TASK_DEPENDENCY_CYCLE",
                ));
            }
            if seen.contains(id) {
                return Err(TeamError::new(
                    format!("duplicate blocker \"{id}\""),
                    "TEAM_INVALID_ARGUMENT",
                ));
            }
            let task = state.tasks.iter().find(|candidate| &candidate.id == id);
            if task.is_none_or(|task| task.status == TeamTaskStatus::Deleted) {
                return Err(TeamError::new(
                    format!("blocker task \"{id}\" not found"),
                    "TEAM_TASK_NOT_FOUND",
                ));
            }
            seen.insert(id.clone());
            result.push(id.clone());
        }
        Ok(result)
    }

    /// Normalize and de-duplicate task write scopes.
    fn write_scopes(&self, values: &[String]) -> Result<Vec<String>, TeamError> {
        let mut result = Vec::new();
        for value in values {
            let scope = write_scope(value)?;
            if !result.contains(&scope) {
                result.push(scope);
            }
        }
        Ok(result)
    }

    /// Map shared task-graph validation onto stable command error codes.
    fn assert_task_graph(
        &self,
        state: &TeamState,
        candidate: &TeamTaskSnapshot,
    ) -> Result<(), TeamError> {
        match assert_task_graph_candidate(&state.tasks, candidate) {
            Ok(()) => Ok(()),
            Err(error) => Err(TeamError {
                code: graph_error_code(error.violation),
                message: error.message,
            }),
        }
    }
}

/// Remove both optional owner fields, mirroring `withoutOwner`.
fn without_owner(task: &TeamTaskSnapshot) -> TeamTaskSnapshot {
    TeamTaskSnapshot {
        owner_id: None,
        owner_name: None,
        ..task.clone()
    }
}
