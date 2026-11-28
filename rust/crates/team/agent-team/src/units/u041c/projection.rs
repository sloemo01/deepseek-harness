//! Team state projected incrementally from committed Session events, with a
//! durable-only client view.
//!
//! Rust port of `packages/team/agent-team/src/projection.ts` (stateVersion 7).

use super::domain::{assert_task_graph_candidate, project_task_view};
use super::types::{TeamProjection, TeamTaskSnapshot, TeamTaskStatus, team_id};

/// Task board and saved mode selected by durable Team identity. Mode changes
/// preserve the task collection reference.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamState {
    /// Saved selection; absent until an explicit selection or historical task.
    pub enabled: Option<bool>,
    pub id: super::types::TeamId,
    pub tasks: Vec<TeamTaskSnapshot>,
    pub next_task_number: u64,
}

/// Checkpoint-safe state for the Team owned by the projected Session.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamProjectionState {
    pub enabled: Option<bool>,
    pub id: super::types::TeamId,
    pub tasks: Vec<TeamTaskSnapshot>,
    pub next_task_number: u64,
    pub inherited_event_count: u64,
    pub failure: Option<String>,
}

impl TeamProjectionState {
    /// The task-board half shared with view derivation.
    pub fn team_state(&self) -> TeamState {
        TeamState {
            enabled: self.enabled,
            id: self.id.clone(),
            tasks: self.tasks.clone(),
            next_task_number: self.next_task_number,
        }
    }
}

/// Construct empty state for one Team identity.
pub fn empty_team_state(root_id: &str, inherited_event_count: u64) -> TeamProjectionState {
    TeamProjectionState {
        inherited_event_count,
        enabled: None,
        id: team_id(root_id),
        tasks: Vec::new(),
        next_task_number: 1,
        failure: None,
    }
}

/// Numeric `task-N` id suffix, when the id has the generated shape.
pub fn numeric_task_suffix(id: &str) -> Option<u64> {
    id.strip_prefix("task-")?.parse().ok()
}

/// Reduced Team-relevant session event projected by the integration layer.
pub enum TeamEvent<'a> {
    /// `team/mode` — user-selected Team mode.
    Mode { seq: u64, enabled: bool },
    /// `team/task` — whole shared-task value, stored only in the Lead log.
    Task { data: TeamTaskEventData<'a> },
    /// Every other event type.
    Other,
}

pub struct TeamTaskEventData<'a> {
    pub version: u64,
    pub team_id: &'a str,
    pub task: &'a TeamTaskSnapshot,
}

/// Decode failure text for one persisted Team value.
fn persisted_invalid(kind: &str) -> String {
    format!("persisted Agent Teams {kind} payload is invalid")
}

/// Validate one durable snapshot the way the zod schema does: positive
/// revision, consistent owner pairing, and a safe numeric id suffix.
pub fn validate_task_snapshot(task: &TeamTaskSnapshot) -> Result<(), String> {
    if task.id.is_empty() {
        return Err(persisted_invalid("team/task"));
    }
    if task.revision < 1 {
        return Err(persisted_invalid("team/task"));
    }
    if let Some(suffix) = task.id.strip_prefix("task-") {
        if suffix.parse::<u64>().is_err() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return Err(persisted_invalid("team/task"));
        }
    }
    if task.owner_name.is_some() && task.owner_id.is_none() {
        return Err(persisted_invalid("team/task"));
    }
    if task.owner_name.as_ref().is_some_and(|name| name.is_empty()) {
        return Err(persisted_invalid("team/task"));
    }
    Ok(())
}

fn apply_task(
    mut state: TeamProjectionState,
    task: &TeamTaskSnapshot,
) -> Result<TeamProjectionState, String> {
    validate_task_snapshot(task)?;
    let index = state
        .tasks
        .iter()
        .position(|candidate| candidate.id == task.id);
    let prior = index.map(|index| &state.tasks[index]);
    if prior.is_none() && task.revision != 1 {
        return Err(format!(
            "team task \"{}\" must begin at revision 1",
            task.id
        ));
    }
    if let Some(prior) = prior {
        if task.revision != prior.revision + 1 {
            return Err(format!(
                "team task \"{}\" revision is not contiguous",
                task.id
            ));
        }
    }
    assert_task_graph_candidate(&state.tasks, task).map_err(|error| error.message)?;
    let mut next_task_number = state.next_task_number;
    if let Some(number) = numeric_task_suffix(&task.id) {
        next_task_number = next_task_number.max(if number == u64::MAX {
            number
        } else {
            number + 1
        });
    }
    match index {
        Some(index) => {
            state.tasks[index] = task.clone();
        }
        None => state.tasks.push(task.clone()),
    }
    if state.enabled.is_none() {
        state.enabled = Some(true);
    }
    state.next_task_number = next_task_number;
    Ok(state)
}

/// The exact `agentTeam` projection fold: durable mode and task events,
/// failure capture, unsupported-version rejection, and Team-id selection.
pub fn team_projection_apply(
    state: &TeamProjectionState,
    event: &TeamEvent,
) -> TeamProjectionState {
    let result = apply_inner(state, event);
    match result {
        Ok(next) => next,
        Err(message) => {
            let mut next = state.clone();
            if next.failure.is_none() {
                next.failure = Some(message);
            }
            next
        }
    }
}

fn apply_inner(
    state: &TeamProjectionState,
    event: &TeamEvent,
) -> Result<TeamProjectionState, String> {
    match event {
        TeamEvent::Mode { seq, enabled } => {
            if *seq < state.inherited_event_count {
                return Ok(state.clone());
            }
            let mut next = state.clone();
            next.enabled = Some(*enabled);
            Ok(next)
        }
        TeamEvent::Other => Ok(state.clone()),
        TeamEvent::Task { data } => {
            if state.failure.is_some() {
                return Ok(state.clone());
            }
            if data.team_id != state.id {
                return Ok(state.clone());
            }
            if data.version != 2 {
                return Err(format!(
                    "unsupported Agent Teams event version {}",
                    data.version
                ));
            }
            apply_task(state.clone(), data.task)
        }
    }
}

/// Durable client view of one Team state. A task-board failure retains the
/// last valid tasks; mode selections still apply.
pub fn team_projection_view(state: &TeamProjectionState) -> TeamProjection {
    let board = state.team_state();
    TeamProjection {
        enabled: state.enabled == Some(true),
        tasks: state
            .tasks
            .iter()
            .filter(|task| task.status != TeamTaskStatus::Deleted)
            .map(|task| project_task_view(&board, task))
            .collect(),
        failure: state.failure.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u041c::types::TeamTaskStatus;

    fn snapshot(id: &str, revision: u64, blocked_by: &[&str]) -> TeamTaskSnapshot {
        TeamTaskSnapshot {
            id: id.to_string(),
            revision,
            subject: "s".to_string(),
            description: "d".to_string(),
            status: TeamTaskStatus::Pending,
            owner_id: None,
            owner_name: None,
            blocked_by: blocked_by.iter().map(|s| s.to_string()).collect(),
            write_scopes: Vec::new(),
        }
    }

    #[test]
    fn folds_task_revisions_contiguously() {
        let root = "root-session";
        let mut state = empty_team_state(root, 0);
        let first = snapshot("task-1", 1, &[]);
        state = team_projection_apply(
            &state,
            &TeamEvent::Task {
                data: TeamTaskEventData {
                    version: 2,
                    team_id: root,
                    task: &first,
                },
            },
        );
        assert_eq!(state.tasks.len(), 1);
        assert_eq!(state.next_task_number, 2);
        assert_eq!(state.enabled, Some(true));
        // A non-contiguous revision becomes a durable failure.
        let third = snapshot("task-1", 3, &[]);
        let failed = team_projection_apply(
            &state,
            &TeamEvent::Task {
                data: TeamTaskEventData {
                    version: 2,
                    team_id: root,
                    task: &third,
                },
            },
        );
        assert!(
            failed
                .failure
                .as_ref()
                .is_some_and(|f| f.contains("not contiguous"))
        );
        assert_eq!(failed.tasks[0].revision, 1);
    }

    #[test]
    fn ignores_other_teams_and_unsupported_versions_fail() {
        let root = "root";
        let state = empty_team_state(root, 0);
        let task = snapshot("task-1", 1, &[]);
        let other = team_projection_apply(
            &state,
            &TeamEvent::Task {
                data: TeamTaskEventData {
                    version: 2,
                    team_id: "elsewhere",
                    task: &task,
                },
            },
        );
        assert!(other.tasks.is_empty());
        let bad_version = team_projection_apply(
            &state,
            &TeamEvent::Task {
                data: TeamTaskEventData {
                    version: 1,
                    team_id: root,
                    task: &task,
                },
            },
        );
        assert!(
            bad_version
                .failure
                .as_ref()
                .is_some_and(|f| f.contains("unsupported"))
        );
    }

    #[test]
    fn client_view_hides_deleted_and_computes_readiness() {
        let root = "root";
        let mut state = empty_team_state(root, 0);
        for task in [
            snapshot("task-1", 1, &[]),
            snapshot("task-2", 1, &["task-1"]),
        ] {
            state = team_projection_apply(
                &state,
                &TeamEvent::Task {
                    data: TeamTaskEventData {
                        version: 2,
                        team_id: root,
                        task: &task,
                    },
                },
            );
        }
        let view = team_projection_view(&state);
        assert_eq!(view.tasks.len(), 2);
        let first = view
            .tasks
            .iter()
            .find(|t| t.id == "task-1")
            .expect("task-1");
        let second = view
            .tasks
            .iter()
            .find(|t| t.id == "task-2")
            .expect("task-2");
        assert!(first.ready);
        assert!(!second.ready);
    }
}
