//! Team errors, input normalization, dependency-graph validation, and pure
//! task-view derivation.
//!
//! Rust port of `error.ts`, `validation.ts`, `task-graph.ts`, and
//! `task-view.ts` from `packages/team/agent-team/src`.

use super::projection::TeamState;
use super::types::{TeamTaskSnapshot, TeamTaskView};

/// Stable failure raised by the Team domain; `code` is the HarnessError wire
/// code string.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct TeamError {
    pub message: String,
    pub code: &'static str,
}

impl TeamError {
    pub fn new(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

/// Normalize one required human-authored string: trimmed, non-empty, and
/// within the character cap.
pub fn required_text(value: &str, field: &str, max_length: usize) -> Result<String, TeamError> {
    let text = value.trim();
    if text.is_empty() {
        return Err(TeamError::new(
            format!("{field} must be non-empty"),
            "TEAM_INVALID_ARGUMENT",
        ));
    }
    if text.chars().count() > max_length {
        return Err(TeamError::new(
            format!("{field} exceeds {max_length} characters"),
            "TEAM_INVALID_ARGUMENT",
        ));
    }
    Ok(text.to_string())
}

/// Normalize one workspace-relative path prefix without treating it as a
/// lock.
pub fn write_scope(value: &str) -> Result<String, TeamError> {
    let slashed = value.replace('\\', "/");
    let without_dot = slashed.strip_prefix("./").unwrap_or(&slashed).to_string();
    let mut normalized = without_dot;
    while normalized.ends_with('/') {
        normalized.pop();
    }
    let segments: Vec<&str> = normalized.split('/').collect();
    let has_drive_letter = normalized.len() >= 2
        && normalized.as_bytes()[1] == b':'
        && normalized.as_bytes()[0].is_ascii_alphabetic();
    if normalized.is_empty()
        || normalized.starts_with('/')
        || has_drive_letter
        || segments
            .iter()
            .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        return Err(TeamError::new(
            format!(
                "invalid workspace-relative write scope {}",
                dsh_prelude::serde_json::to_string(&value).expect("serialization is total")
            ),
            "TEAM_INVALID_WRITE_SCOPE",
        ));
    }
    Ok(normalized)
}

/// Task dependency relation rejected by the shared graph validator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamTaskGraphViolation {
    Missing,
    Duplicate,
    Cycle,
}

/// Package-private task dependency failure retained for command error
/// mapping.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct TeamTaskGraphError {
    pub message: String,
    pub violation: TeamTaskGraphViolation,
}

/// Validate the complete active task graph after replacing one candidate
/// snapshot. Fails when an active dependency is missing, duplicated,
/// self-referential, or cyclic.
pub fn assert_task_graph_candidate(
    current: &[TeamTaskSnapshot],
    candidate: &TeamTaskSnapshot,
) -> Result<(), TeamTaskGraphError> {
    let mut tasks: std::collections::HashMap<&str, &TeamTaskSnapshot> = current
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    tasks.insert(candidate.id.as_str(), candidate);

    for task in tasks.values() {
        if task.status == super::types::TeamTaskStatus::Deleted {
            continue;
        }
        let mut seen = std::collections::HashSet::new();
        for blocker_id in &task.blocked_by {
            if blocker_id == &task.id {
                return Err(TeamTaskGraphError {
                    message: format!("team task \"{}\" cannot block itself", task.id),
                    violation: TeamTaskGraphViolation::Cycle,
                });
            }
            if seen.contains(blocker_id) {
                return Err(TeamTaskGraphError {
                    message: format!("team task \"{}\" repeats blocker \"{blocker_id}\"", task.id),
                    violation: TeamTaskGraphViolation::Duplicate,
                });
            }
            let blocker = tasks.get(blocker_id.as_str());
            if blocker.is_none_or(|blocker| blocker.status == super::types::TeamTaskStatus::Deleted)
            {
                return Err(TeamTaskGraphError {
                    message: format!(
                        "blocker task \"{blocker_id}\" for \"{}\" is missing or deleted",
                        task.id
                    ),
                    violation: TeamTaskGraphViolation::Missing,
                });
            }
            seen.insert(blocker_id.clone());
        }
    }

    // Recursive depth-first cycle scan mirroring the TypeScript walk.
    let mut visiting: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    fn visit(
        id: &str,
        tasks: &std::collections::HashMap<&str, &TeamTaskSnapshot>,
        visiting: &mut std::collections::HashSet<String>,
        visited: &mut std::collections::HashSet<String>,
    ) -> Result<(), TeamTaskGraphError> {
        if visiting.contains(id) {
            return Err(TeamTaskGraphError {
                message: format!("task dependency cycle includes \"{id}\""),
                violation: TeamTaskGraphViolation::Cycle,
            });
        }
        if visited.contains(id) {
            return Ok(());
        }
        let Some(task) = tasks.get(id) else {
            return Ok(());
        };
        if task.status == super::types::TeamTaskStatus::Deleted {
            return Ok(());
        }
        visiting.insert(id.to_string());
        for blocker_id in &task.blocked_by {
            visit(blocker_id, tasks, visiting, visited)?;
        }
        visiting.remove(id);
        visited.insert(id.to_string());
        Ok(())
    }
    let ids: Vec<String> = tasks.keys().map(|key| (*key).to_string()).collect();
    for id in &ids {
        visit(id, &tasks, &mut visiting, &mut visited)?;
    }
    Ok(())
}

/// Whether two normalized file or directory prefixes overlap on path
/// components.
fn scopes_overlap(left: &str, right: &str) -> bool {
    left == right
        || left.starts_with(&format!("{right}/"))
        || right.starts_with(&format!("{left}/"))
}

/// Whether every current blocker of one task completed.
pub fn task_ready(state: &TeamState, task: &TeamTaskSnapshot) -> bool {
    task.blocked_by.iter().all(|id| {
        state
            .tasks
            .iter()
            .find(|candidate| &candidate.id == id)
            .is_some_and(|candidate| candidate.status == super::types::TeamTaskStatus::Completed)
    })
}

/// Derive one task view with saved owner identity, readiness, and advisory
/// write overlaps. Only pending and in-progress tasks warn about other
/// in-progress tasks.
pub fn project_task_view(state: &TeamState, task: &TeamTaskSnapshot) -> TeamTaskView {
    let mut warnings = Vec::new();
    if matches!(
        task.status,
        super::types::TeamTaskStatus::Pending | super::types::TeamTaskStatus::InProgress
    ) {
        for other in &state.tasks {
            if other.id == task.id || other.status != super::types::TeamTaskStatus::InProgress {
                continue;
            }
            if task.write_scopes.iter().any(|left| {
                other
                    .write_scopes
                    .iter()
                    .any(|right| scopes_overlap(left, right))
            }) {
                warnings.push(format!("write scopes overlap with {}", other.id));
            }
        }
    }
    TeamTaskView {
        id: task.id.clone(),
        revision: task.revision,
        subject: task.subject.clone(),
        description: task.description.clone(),
        status: task.status,
        blocked_by: task.blocked_by.clone(),
        write_scopes: task.write_scopes.clone(),
        owner_id: task.owner_id.clone(),
        owner_name: task.owner_name.clone(),
        ready: task.status == super::types::TeamTaskStatus::Pending && task_ready(state, task),
        write_scope_warnings: warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u041c::types::TeamTaskStatus;

    #[test]
    fn required_text_bounds() {
        assert_eq!(required_text("  hi  ", "subject", 200).expect("ok"), "hi");
        assert!(required_text("   ", "subject", 200).is_err());
        assert!(required_text("abcdef", "subject", 3).is_err());
    }

    #[test]
    fn write_scope_normalization() {
        assert_eq!(write_scope("src/main.rs").expect("ok"), "src/main.rs");
        assert_eq!(write_scope(".\\src\\x\\").expect("ok"), "src/x");
        assert!(write_scope("/abs").is_err());
        assert!(write_scope("a/../b").is_err());
        assert!(write_scope("C:/x").is_err());
        assert!(write_scope("a//b").is_err());
    }

    fn task(id: &str, blocked_by: &[&str], status: TeamTaskStatus) -> TeamTaskSnapshot {
        TeamTaskSnapshot {
            id: id.to_string(),
            revision: 1,
            subject: id.to_string(),
            description: "d".to_string(),
            status,
            owner_id: None,
            owner_name: None,
            blocked_by: blocked_by.iter().map(|s| s.to_string()).collect(),
            write_scopes: Vec::new(),
        }
    }

    #[test]
    fn graph_validation() {
        let a = task("task-1", &[], TeamTaskStatus::Pending);
        let b = task("task-2", &["task-1"], TeamTaskStatus::Pending);
        assert!(assert_task_graph_candidate(&[a.clone()], &b).is_ok());
        let self_block = task("task-3", &["task-3"], TeamTaskStatus::Pending);
        assert!(assert_task_graph_candidate(&[], &self_block).is_err());
        let missing = task("task-4", &["task-99"], TeamTaskStatus::Pending);
        let err = assert_task_graph_candidate(&[], &missing).expect_err("missing");
        assert_eq!(err.violation, TeamTaskGraphViolation::Missing);
        // Cycle: task-1 blocked by task-2 while task-2 blocked by task-1.
        let mut c1 = task("task-1", &["task-2"], TeamTaskStatus::Pending);
        c1.revision = 2;
        let c2 = task("task-2", &["task-1"], TeamTaskStatus::Pending);
        let err = assert_task_graph_candidate(&[c2], &c1).expect_err("cycle");
        assert_eq!(err.violation, TeamTaskGraphViolation::Cycle);
    }
}
