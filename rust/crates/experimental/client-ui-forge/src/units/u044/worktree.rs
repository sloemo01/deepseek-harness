//! Forge worktree projection state machine and native creation helpers.

use std::path::{Component, Path};

use super::types::{
    ForgeSessionWorktree, ForgeWorktreeRequest, ForgeWorktreeState, WorktreeRecord,
};

pub const WORKTREE_RECORD: &str = "plugin:client-ui-forge/worktree";
pub const CREATED_RECORD: &str = "plugin:worktree/created";
pub const STATE_VERSION: u32 = 8;

/// Whether `path` is `root` or lies below it, using path components rather than textual prefixes.
pub fn within(root: &str, path: &str) -> bool {
    let root = Path::new(root);
    let path = Path::new(path);
    path == root || path.strip_prefix(root).is_ok()
}

fn normalize_components(path: &Path) -> Vec<std::ffi::OsString> {
    path.components()
        .filter_map(|part| match part {
            Component::Normal(x) => Some(x.to_os_string()),
            Component::RootDir | Component::Prefix(_) => None,
            _ => None,
        })
        .collect()
}

/// Containment that also handles `..` in non-canonical input, matching Node `path.relative` semantics for absolute paths.
pub fn within_normalized(root: &str, path: &str) -> bool {
    if within(root, path) {
        return true;
    }
    let root = normalize_components(Path::new(root));
    let path = normalize_components(Path::new(path));
    path.len() >= root.len() && path.iter().zip(&root).all(|(a, b)| a == b)
}

/// Session-projection events relevant to the worktree unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeEvent {
    TurnStart,
    StepStart,
    WorkspaceRootChange {
        cwd: String,
    },
    CreatedByService {
        path: String,
        branch: String,
        base_commit: String,
        repository_root: String,
    },
    Record(WorktreeRecord),
    Other,
}

pub fn initial_worktree_state(cwd: Option<String>) -> ForgeWorktreeState {
    ForgeWorktreeState {
        request: None,
        created: None,
        locked: false,
        stepped: false,
        restoring: false,
        cwd,
    }
}

/// Apply one Session event to the projection exactly at its ownership boundaries.
pub fn apply_worktree_event(
    mut state: ForgeWorktreeState,
    event: WorktreeEvent,
) -> ForgeWorktreeState {
    match event {
        WorktreeEvent::TurnStart => {
            if !state.locked {
                state.locked = true
            }
        }
        WorktreeEvent::StepStart => {
            if !state.stepped {
                state.stepped = true
            }
        }
        WorktreeEvent::WorkspaceRootChange { cwd } => {
            if state.cwd.as_deref() != Some(cwd.as_str()) {
                state.cwd = Some(cwd)
            }
        }
        WorktreeEvent::CreatedByService {
            path,
            branch,
            base_commit,
            repository_root,
        } => {
            if state.created.is_none() && !state.stepped && state.request.is_some() {
                let from = state.request.as_ref().and_then(|r| r.from.clone());
                state.created = Some(ForgeSessionWorktree {
                    path,
                    branch,
                    from,
                    base_commit,
                    repository_root,
                });
            }
        }
        WorktreeEvent::Record(record) => {
            let settled = state.created.is_some();
            match record {
                WorktreeRecord::Request { from, name } => {
                    if !state.locked && !settled {
                        state.request = Some(ForgeWorktreeRequest { from, name })
                    }
                }
                WorktreeRecord::Cancel => {
                    if !state.locked && !settled && state.request.is_some() {
                        state.request = None
                    }
                }
                WorktreeRecord::Created { worktree } => {
                    if !settled && !state.stepped && state.request.is_some() {
                        state.created = Some(worktree)
                    }
                }
                WorktreeRecord::Restoring => {
                    if settled && !state.restoring {
                        state.restoring = true
                    }
                }
                WorktreeRecord::Restored => {
                    if state.restoring {
                        state.restoring = false
                    }
                }
            }
        }
        WorktreeEvent::Other => {}
    }
    state
}

/// Wire view of the projection: the created worktree only while cwd is inside it.
pub fn worktree_wire_view(state: &ForgeWorktreeState) -> Option<&ForgeSessionWorktree> {
    let created = state.created.as_ref()?;
    let cwd = state.cwd.as_deref()?;
    within_normalized(&created.path, cwd).then_some(created)
}

/// Failure of one creation attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreationFailure {
    pub branch: Option<String>,
    pub from: Option<String>,
    pub fetch: bool,
    pub phase: String,
    pub message: String,
    pub exists: bool,
}

pub fn message_of(error: &(dyn std::error::Error + 'static)) -> String {
    error.to_string()
}

/// Generated branch identity: configured prefix plus Session id and random decimal digits.
pub fn generated_worktree_name(prefix: &str, session_id: &str, random_digits: u32) -> String {
    let safe_session: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{prefix}{safe_session}-{random_digits:05}")
}

/// JSON projection-state schema facade retained for persistence migrations.
pub fn serialize_state(state: &ForgeWorktreeState) -> serde_json::Result<String> {
    serde_json::to_string(state)
}
pub fn deserialize_state(json: &str) -> serde_json::Result<ForgeWorktreeState> {
    serde_json::from_str(json)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_locks_and_views_inside() {
        let mut s = initial_worktree_state(Some("/repo".into()));
        s = apply_worktree_event(
            s,
            WorktreeEvent::Record(WorktreeRecord::Request {
                from: None,
                name: None,
            }),
        );
        s = apply_worktree_event(
            s,
            WorktreeEvent::Record(WorktreeRecord::Created {
                worktree: ForgeSessionWorktree {
                    path: "/repo/wt".into(),
                    branch: "b".into(),
                    from: None,
                    base_commit: "x".into(),
                    repository_root: "/repo".into(),
                },
            }),
        );
        assert!(worktree_wire_view(&s).is_none());
        s = apply_worktree_event(
            s,
            WorktreeEvent::WorkspaceRootChange {
                cwd: "/repo/wt/sub".into(),
            },
        );
        assert!(worktree_wire_view(&s).is_some());
    }
}

use crate::units::u044::types::{
    ForgeWorktreeCreation, ForgeWorktreeFailure, ForgeWorktreeRestoration, ForgeWorktreeWaiting,
    SessionId,
};
use std::collections::HashMap;

/// Live, failed, restoring, and waiting worktree work keyed by Session id.
#[derive(Default)]
pub struct WorktreeCreationsState {
    live: HashMap<SessionId, ForgeWorktreeCreation>,
    restorations: HashMap<SessionId, ForgeWorktreeRestoration>,
    failures: HashMap<SessionId, ForgeWorktreeFailure>,
    waiting: HashMap<SessionId, ForgeWorktreeWaiting>,
}

impl WorktreeCreationsState {
    pub fn creation_of(&self, session: &str) -> Option<&ForgeWorktreeCreation> {
        self.live.get(session)
    }
    pub fn restoration_of(&self, session: &str) -> Option<&ForgeWorktreeRestoration> {
        self.restorations.get(session)
    }
    pub fn failure_of(&self, session: &str) -> Option<&ForgeWorktreeFailure> {
        self.failures.get(session)
    }
    pub fn waiting_of(&self, session: &str) -> Option<ForgeWorktreeWaiting> {
        self.waiting.get(session).copied()
    }
    pub fn set_creation(&mut self, session: &str, creation: ForgeWorktreeCreation) {
        self.live.insert(session.to_string(), creation);
    }
    pub fn clear_creation(&mut self, session: &str) {
        self.live.remove(session);
    }
    pub fn set_restoration(&mut self, session: &str, restoration: ForgeWorktreeRestoration) {
        self.restorations.insert(session.to_string(), restoration);
    }
    pub fn clear_restoration(&mut self, session: &str) {
        self.restorations.remove(session);
    }
    pub fn set_failure(&mut self, session: &str, failure: ForgeWorktreeFailure) {
        self.failures.insert(session.to_string(), failure);
    }
    /// A changed or withdrawn request makes the prior failure inapplicable.
    pub fn forget_failure(&mut self, session: &str) {
        self.failures.remove(session);
    }
    pub fn set_waiting(&mut self, session: &str, waiting: ForgeWorktreeWaiting) {
        self.waiting.insert(session.to_string(), waiting);
    }
    pub fn clear_waiting(&mut self, session: &str) {
        self.waiting.remove(session);
    }
}

/// Convert an arbitrary creation error into the panel failure shape; already-existing worktrees preserve retry semantics.
pub fn failure_of(
    message: &str,
    branch: Option<String>,
    from: Option<String>,
    fetch: bool,
    phase: super::types::WorktreeCreationPhase,
    exists: bool,
) -> ForgeWorktreeFailure {
    ForgeWorktreeFailure {
        branch,
        from,
        fetch,
        phase,
        message: message.to_string(),
        exists,
    }
}
