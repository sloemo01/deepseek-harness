//! Workspace entity registry (`ctx.workspaceRegistry`): durable workspace
//! records, stable registry order, and header-validated session membership
//! over the domain data form.
//!
//! Rust port of `packages/workspace/workspace/src/{index,entity,paths,spec}.ts`.
//!
//! Cross-lane facades: [`WorkspaceTable`] narrows the storage domain table;
//! the host wires live-session and session-persistence header indexes into
//! [`WorkspaceEntityHost`].

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Cordis service identity.
pub const NAME: &str = "workspaceRegistry";

/// Domain spec constants.
pub const DOMAIN_NAME: &str = "workspace";
pub const DOMAIN_VERSION: u64 = 2;
pub const WORKSPACES_TABLE: &str = "workspaces";

/// Durable shape of one workspace record. `path` is the realpath canon
/// stamped at create; `session_ids` is the ordered ownership account (array
/// order is display order); timestamps are ISO-8601 strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub path: String,
    pub title: String,
    pub session_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Recoverable two-write mutation marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase")]
pub enum WorkspacePendingMutation {
    Create { workspace_id: String },
    Delete { workspace_id: String },
}

/// Durable registry state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDomainState {
    pub initialized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_workspace_id: Option<String>,
    pub workspace_ids: Vec<String>,
    #[serde(default)]
    pub archived_session_ids: Vec<String>,
    #[serde(default)]
    pub pinned_session_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_mutation: Option<WorkspacePendingMutation>,
}

impl Default for WorkspaceDomainState {
    fn default() -> Self {
        Self {
            initialized: false,
            default_workspace_id: None,
            workspace_ids: Vec::new(),
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
            pending_mutation: None,
        }
    }
}

/// A session-move request violated membership accounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMoveInvalidError(pub String);

impl std::fmt::Display for WorkspaceMoveInvalidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An archive or pin request named a session neither live nor persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceUnknownSessionError(pub String);

/// Check whether a path names one fixed host location without process cwd
/// or current-drive resolution. Posix and Windows separators both handled.
pub fn fully_qualified_workspace_path(path: &str, windows: bool) -> bool {
    if !windows {
        return path.starts_with('/');
    }
    // Windows: requires drive-letter or UNC absolute, never bare-root.
    let bytes = path.as_bytes();
    let drive_absolute = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let unc = path.starts_with("\\\\");
    drive_absolute || unc
}

/// Derive a non-empty default title from a canonical workspace path: the
/// final segment when present, otherwise the complete root spelling.
pub fn default_workspace_title(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if base.is_empty() {
        trimmed.to_string()
    } else {
        base.to_string()
    }
}

/// Canonicalize a fully qualified directory path: relative paths reject
/// before resolution can fall to the host cwd.
pub fn canonicalize_workspace_path(path: &str) -> Result<String, String> {
    let windows = cfg!(windows);
    if !fully_qualified_workspace_path(path, windows) {
        return Err(format!("Workspace path is not fully qualified: '{path}'"));
    }
    std::fs::canonicalize(path)
        .map(|resolved| resolved.display().to_string())
        .map_err(|error| format!("Workspace path '{path}' does not resolve: {error}"))
}

/// Attach validation: the session's stored header cwd must exist, be a
/// directory, and resolve to the workspace's canonical path.
pub fn validate_attach_cwd(
    session_id: &str,
    header_cwd: Option<&str>,
    workspace_path: &str,
) -> Result<String, String> {
    let Some(header_cwd) = header_cwd else {
        return Err(format!(
            "cannot attach session '{session_id}' to workspace '{workspace_path}': its stored header carries no cwd to validate against"
        ));
    };
    let cwd = std::fs::canonicalize(header_cwd)
        .map(|resolved| resolved.display().to_string())
        .map_err(|_| {
            format!(
                "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd '{header_cwd}' does not resolve, so it cannot be validated"
            )
        })?;
    if !Path::new(&cwd).is_dir() {
        return Err(format!(
            "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd '{header_cwd}' is not a directory"
        ));
    }
    if cwd != workspace_path {
        return Err(format!(
            "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd resolves to '{cwd}'"
        ));
    }
    Ok(cwd)
}

/// Insert a session at the head of the account, idempotently.
pub fn account_attach(record: &WorkspaceRecord, session_id: &str) -> WorkspaceRecord {
    if record.session_ids.iter().any(|id| id == session_id) {
        record.clone()
    } else {
        let mut session_ids = vec![session_id.to_string()];
        session_ids.extend(record.session_ids.iter().cloned());
        WorkspaceRecord {
            session_ids,
            ..record.clone()
        }
    }
}

/// Move a session before an anchor (or to the end), idempotently.
pub fn account_move(
    record: &WorkspaceRecord,
    session_id: &str,
    before_session_id: Option<&str>,
) -> Result<WorkspaceRecord, WorkspaceMoveInvalidError> {
    if !record.session_ids.iter().any(|id| id == session_id) {
        return Err(WorkspaceMoveInvalidError(format!(
            "cannot move session '{session_id}' in workspace '{}': the session is not accounted",
            record.path
        )));
    }
    if let Some(anchor) = before_session_id {
        if !record.session_ids.iter().any(|id| id == anchor) {
            return Err(WorkspaceMoveInvalidError(format!(
                "cannot move session '{session_id}' before '{anchor}' in workspace '{}': the anchor session is not accounted",
                record.path
            )));
        }
    }
    if before_session_id == Some(session_id) {
        return Ok(record.clone());
    }
    let without: Vec<String> = record
        .session_ids
        .iter()
        .filter(|id| id.as_str() != session_id)
        .cloned()
        .collect();
    let at = match before_session_id {
        None => without.len(),
        Some(anchor) => without
            .iter()
            .position(|id| id == anchor)
            .expect("validated"),
    };
    let mut session_ids = without[..at].to_vec();
    session_ids.push(session_id.to_string());
    session_ids.extend(without[at..].iter().cloned());
    if session_ids == record.session_ids {
        return Ok(record.clone());
    }
    Ok(WorkspaceRecord {
        session_ids,
        ..record.clone()
    })
}

/// Detach a session from the account, idempotently.
pub fn account_detach(record: &WorkspaceRecord, session_id: &str) -> WorkspaceRecord {
    if !record.session_ids.iter().any(|id| id == session_id) {
        return record.clone();
    }
    WorkspaceRecord {
        session_ids: record
            .session_ids
            .iter()
            .filter(|id| id.as_str() != session_id)
            .cloned()
            .collect(),
        ..record.clone()
    }
}

/// Archive or pin accounting over the registry-global sets: pinning and
/// archival are mutually exclusive, so archiving drops the session's pin.
pub fn account_archive(state: &mut WorkspaceDomainState, session_id: &str) {
    state.pinned_session_ids.retain(|id| id != session_id);
    if !state.archived_session_ids.iter().any(|id| id == session_id) {
        state.archived_session_ids.push(session_id.to_string());
    }
}

/// Unarchive restores the session's visibility; its slot in `session_ids`
/// never moved.
pub fn account_unarchive(state: &mut WorkspaceDomainState, session_id: &str) {
    state.archived_session_ids.retain(|id| id != session_id);
}

/// Pin one session; most recently pinned first. Pinned sessions cannot be
/// archived.
pub fn account_pin(state: &mut WorkspaceDomainState, session_id: &str) {
    state.pinned_session_ids.retain(|id| id != session_id);
    state.pinned_session_ids.insert(0, session_id.to_string());
}

/// Workspace status: any stat failure means the directory is not usable;
/// the record itself never mutates.
pub fn workspace_status(path: &str) -> &'static str {
    if Path::new(path).is_dir() {
        "ok"
    } else {
        "missing-dir"
    }
}

/// Narrow table facade for the owning record.
pub trait WorkspaceTable: Send + Sync {
    fn update(
        &self,
        id: &str,
        mutate: &dyn Fn(&WorkspaceRecord) -> Option<WorkspaceRecord>,
    ) -> Result<WorkspaceRecord, String>;
}

/// The host the entity reads live state through.
pub trait WorkspaceEntityHost: Send + Sync {
    /// Whether one account candidate's header cwd still matches the
    /// workspace path (invalid-account pruning).
    fn candidate_matches(&self, session_id: &str, workspace_path: &str) -> bool;
}

/// Prune the visible account: candidates whose cwd no longer matches are
/// hidden (and pruned durably on the next mutation).
pub fn visible_session_ids<H: WorkspaceEntityHost + ?Sized>(
    host: &H,
    record: &WorkspaceRecord,
) -> Vec<String> {
    record
        .session_ids
        .iter()
        .filter(|id| host.candidate_matches(id, &record.path))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ids: &[&str]) -> WorkspaceRecord {
        WorkspaceRecord {
            path: "/work".to_string(),
            title: "work".to_string(),
            session_ids: ids.iter().map(|id| id.to_string()).collect(),
            created_at: "2026-01-01T00:00:00.000Z".to_string(),
            updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        }
    }

    #[test]
    fn path_predicates() {
        assert!(fully_qualified_workspace_path("/work", false));
        assert!(!fully_qualified_workspace_path("work", false));
        assert!(fully_qualified_workspace_path("C:\\work", true));
        assert!(!fully_qualified_workspace_path("\\work", true));
        assert_eq!(default_workspace_title("/work/project"), "project");
    }

    #[test]
    fn account_operations() {
        let base = record(&["a", "b"]);
        let attached = account_attach(&base, "c");
        assert_eq!(attached.session_ids, vec!["c", "a", "b"]);
        // Idempotent.
        assert_eq!(account_attach(&attached, "c"), attached);
        let moved = account_move(&attached, "c", Some("b")).expect("move");
        assert_eq!(moved.session_ids, vec!["a", "c", "b"]);
        let end = account_move(&attached, "c", None).expect("move");
        assert_eq!(end.session_ids, vec!["a", "b", "c"]);
        assert!(account_move(&attached, "zz", None).is_err());
        assert!(account_move(&attached, "a", Some("zz")).is_err());
        let detached = account_detach(&attached, "c");
        assert_eq!(detached.session_ids, vec!["a", "b"]);
    }

    #[test]
    fn archive_drops_pin() {
        let mut state = WorkspaceDomainState::default();
        account_pin(&mut state, "s1");
        account_pin(&mut state, "s2");
        assert_eq!(state.pinned_session_ids, vec!["s2", "s1"]);
        account_archive(&mut state, "s2");
        assert_eq!(state.pinned_session_ids, vec!["s1"]);
        assert_eq!(state.archived_session_ids, vec!["s2"]);
        account_unarchive(&mut state, "s2");
        assert!(state.archived_session_ids.is_empty());
    }
}
