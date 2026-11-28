//! Workspace domain (`version: 2`): workspace entities, realpath normalization,
//! session membership, mutually exclusive pin/archive states preserving `session_ids`
//! slot order, and `pending_mutation` crash-recovery state.
//!
//! Ported from `packages/workspace/workspace/src/{service,store,types,index}.ts`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};

pub const WORKSPACE_DOMAIN_NAME: &str = "workspace";
pub const WORKSPACE_DOMAIN_VERSION: u32 = 2;

/// Workspace entity record stored in table `workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub session_ids: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Crash-recovery marker for in-flight workspace create/delete mutations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PendingWorkspaceMutation {
    pub operation: PendingMutationOp,
    pub workspace_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum PendingMutationOp {
    Create,
    Delete,
}

/// Global singleton state for the `workspace` storage domain.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceGlobalState {
    pub initialized: bool,
    pub default_workspace_id: Option<String>,
    #[serde(default)]
    pub workspace_ids: Vec<String>,
    #[serde(default)]
    pub archived_session_ids: Vec<String>,
    #[serde(default)]
    pub pinned_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_mutation: Option<PendingWorkspaceMutation>,
}

/// Errors from workspace operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceError {
    NotFound(String),
    DuplicatePath(String),
    InvalidTitle,
}

impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "workspace `{id}` not found"),
            Self::DuplicatePath(p) => write!(f, "workspace already exists for path `{p}`"),
            Self::InvalidTitle => write!(f, "workspace title must be nonempty"),
        }
    }
}

impl std::error::Error for WorkspaceError {}

/// Canonicalize a workspace path via realpath when it exists on disk, or clean lexical fallback.
pub fn normalize_workspace_path(path: impl AsRef<Path>) -> String {
    let p = path.as_ref();
    let resolved: PathBuf = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    resolved.to_string_lossy().into_owned()
}

struct WorkspaceInner {
    global: WorkspaceGlobalState,
    records: HashMap<String, WorkspaceRecord>,
}

/// Thread-safe workspace service managing workspace entities and session pin/archive states.
#[derive(Clone)]
pub struct WorkspaceService {
    inner: Arc<RwLock<WorkspaceInner>>,
}

impl Default for WorkspaceService {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(WorkspaceInner {
                global: WorkspaceGlobalState::default(),
                records: HashMap::new(),
            })),
        }
    }

    pub fn create_workspace(
        &self,
        id: impl Into<String>,
        path: impl AsRef<Path>,
        title: impl Into<String>,
        now_ms: i64,
    ) -> Result<WorkspaceRecord, WorkspaceError> {
        let title = title.into();
        if title.trim().is_empty() {
            return Err(WorkspaceError::InvalidTitle);
        }
        let norm = normalize_workspace_path(path);
        let id = id.into();
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        if guard.records.values().any(|w| w.path == norm) {
            return Err(WorkspaceError::DuplicatePath(norm));
        }
        let rec = WorkspaceRecord {
            id: id.clone(),
            path: norm,
            title,
            session_ids: Vec::new(),
            created_at: now_ms,
            updated_at: now_ms,
        };
        guard.records.insert(id.clone(), rec.clone());
        guard.global.workspace_ids.push(id.clone());
        if guard.global.default_workspace_id.is_none() {
            guard.global.default_workspace_id = Some(id);
        }
        guard.global.initialized = true;
        Ok(rec)
    }

    pub fn add_session(
        &self,
        workspace_id: &str,
        session_id: impl Into<String>,
        now_ms: i64,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        let rec = guard
            .records
            .get_mut(workspace_id)
            .ok_or_else(|| WorkspaceError::NotFound(workspace_id.into()))?;
        if !rec.session_ids.contains(&session_id) {
            rec.session_ids.push(session_id);
            rec.updated_at = now_ms;
        }
        Ok(())
    }

    /// Archive a session: removes it from `pinned_session_ids` (mutually exclusive) while
    /// preserving its slot in `workspace.session_ids`.
    pub fn archive_session(&self, session_id: &str) {
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        guard.global.pinned_session_ids.retain(|s| s != session_id);
        if !guard
            .global
            .archived_session_ids
            .iter()
            .any(|s| s == session_id)
        {
            guard
                .global
                .archived_session_ids
                .push(session_id.to_owned());
        }
    }

    pub fn unarchive_session(&self, session_id: &str) {
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        guard
            .global
            .archived_session_ids
            .retain(|s| s != session_id);
    }

    /// Pin a session: removes it from `archived_session_ids` (mutually exclusive) while
    /// preserving its slot in `workspace.session_ids`.
    pub fn pin_session(&self, session_id: &str) {
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        guard
            .global
            .archived_session_ids
            .retain(|s| s != session_id);
        if !guard
            .global
            .pinned_session_ids
            .iter()
            .any(|s| s == session_id)
        {
            guard.global.pinned_session_ids.push(session_id.to_owned());
        }
    }

    pub fn unpin_session(&self, session_id: &str) {
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        guard.global.pinned_session_ids.retain(|s| s != session_id);
    }

    /// Recover any interrupted create/delete mutation recorded in `global.pending_mutation`.
    pub fn recover_pending_mutation(&self) {
        let mut guard = self.inner.write().expect("workspace lock poisoned");
        let Some(pending) = guard.global.pending_mutation.take() else {
            return;
        };
        match pending.operation {
            PendingMutationOp::Create => {
                if !guard.records.contains_key(&pending.workspace_id) {
                    guard
                        .global
                        .workspace_ids
                        .retain(|id| id != &pending.workspace_id);
                }
            }
            PendingMutationOp::Delete => {
                guard.records.remove(&pending.workspace_id);
                guard
                    .global
                    .workspace_ids
                    .retain(|id| id != &pending.workspace_id);
                if guard.global.default_workspace_id.as_deref() == Some(&pending.workspace_id) {
                    guard.global.default_workspace_id = guard.global.workspace_ids.first().cloned();
                }
            }
        }
    }

    pub fn get(&self, workspace_id: &str) -> Option<WorkspaceRecord> {
        self.inner
            .read()
            .expect("workspace lock poisoned")
            .records
            .get(workspace_id)
            .cloned()
    }

    pub fn global_state(&self) -> WorkspaceGlobalState {
        self.inner
            .read()
            .expect("workspace lock poisoned")
            .global
            .clone()
    }

    pub fn archived_set(&self) -> HashSet<String> {
        self.inner
            .read()
            .expect("workspace lock poisoned")
            .global
            .archived_session_ids
            .iter()
            .cloned()
            .collect()
    }

    pub fn pinned_set(&self) -> HashSet<String> {
        self.inner
            .read()
            .expect("workspace lock poisoned")
            .global
            .pinned_session_ids
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_and_pin_are_mutually_exclusive_and_preserve_session_order() {
        let svc = WorkspaceService::new();
        svc.create_workspace("w1", "/tmp/ws-alpha", "Alpha", 100)
            .unwrap();
        svc.add_session("w1", "s1", 101).unwrap();
        svc.add_session("w1", "s2", 102).unwrap();

        svc.pin_session("s1");
        assert!(svc.pinned_set().contains("s1"));
        svc.archive_session("s1");
        assert!(!svc.pinned_set().contains("s1"));
        assert!(svc.archived_set().contains("s1"));
        assert_eq!(svc.get("w1").unwrap().session_ids, vec!["s1", "s2"]);
    }
}
