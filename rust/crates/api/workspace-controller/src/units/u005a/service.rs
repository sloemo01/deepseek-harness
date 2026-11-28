//! Host-side workspace service facades, access-filtered feed projection, and
//! directory picker/default-directory algorithms.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::types::*;

/// Access decision for one workspace/session resource pair.
pub trait WorkspaceAccess: Send + Sync {
    fn allows_workspace(&self, workspace_id: &str) -> bool;
    fn allows_session(&self, session_id: &str) -> bool;
}

pub struct AllowAllWorkspaceAccess;
impl WorkspaceAccess for AllowAllWorkspaceAccess {
    fn allows_workspace(&self, _: &str) -> bool {
        true
    }
    fn allows_session(&self, _: &str) -> bool {
        true
    }
}

/// Workspace-store facade owned by the workspace entity package.
pub trait WorkspaceStoreFacade: Send + Sync {
    fn baseline(&self) -> WorkspaceBaseline;
    fn create(&self, path: &str) -> Result<WorkspaceCreateValue, String>;
    fn initialize_default(&self, path: &str) -> Result<Option<WorkspaceValue>, String>;
    fn rename(&self, workspace_id: &str, title: &str) -> Result<WorkspaceValue, String>;
    fn delete(&self, workspace_id: &str) -> Result<WorkspaceDeleteValue, String>;
    fn insert_before(
        &self,
        workspace_id: &str,
        before_workspace_id: Option<&str>,
    ) -> Result<WorkspaceOrderValue, String>;
    fn insert_session_before(
        &self,
        workspace_id: &str,
        session_id: &str,
        before_session_id: Option<&str>,
    ) -> Result<WorkspaceValue, String>;
    fn archive_session(
        &self,
        session_id: &str,
        stop_activity: Option<bool>,
    ) -> Result<WorkspaceArchiveValue, String>;
    fn unarchive_session(&self, session_id: &str) -> Result<WorkspaceArchiveValue, String>;
    fn pin_session(&self, session_id: &str) -> Result<WorkspacePinValue, String>;
    fn unpin_session(&self, session_id: &str) -> Result<WorkspacePinValue, String>;
}

/// Filter one complete baseline for a principal. Invisible workspaces vanish;
/// invisible sessions vanish inside visible workspaces. When every visible
/// workspace disappears, the caller emits `replace` rather than incremental
/// removal so hidden removals cannot be inferred.
pub fn filter_baseline(
    baseline: &WorkspaceBaseline,
    access: &dyn WorkspaceAccess,
) -> WorkspaceBaseline {
    WorkspaceBaseline {
        items: baseline
            .items
            .iter()
            .filter(|workspace| access.allows_workspace(&workspace.workspace_id))
            .map(|workspace| {
                let mut workspace = workspace.clone();
                workspace
                    .session_ids
                    .retain(|session| access.allows_session(session));
                workspace
            })
            .collect(),
        archived_session_ids: baseline
            .archived_session_ids
            .iter()
            .filter(|id| access.allows_session(id))
            .cloned()
            .collect(),
        pinned_session_ids: baseline
            .pinned_session_ids
            .iter()
            .filter(|id| access.allows_session(id))
            .cloned()
            .collect(),
    }
}

/// Project one workspace upsert through access. Invisibility is a removal.
pub fn filter_workspace_upsert(
    workspace: &WorkspaceView,
    access: &dyn WorkspaceAccess,
) -> WorkspaceFollowFrame {
    if !access.allows_workspace(&workspace.workspace_id) {
        return WorkspaceFollowFrame::Remove {
            workspace_id: workspace.workspace_id.clone(),
        };
    }
    let mut filtered = workspace.clone();
    filtered
        .session_ids
        .retain(|session| access.allows_session(session));
    WorkspaceFollowFrame::Upsert {
        workspace: Box::new(filtered),
    }
}

/// Filter an order frame to visible workspaces while preserving relative order.
pub fn filter_workspace_order(
    ids: &[WorkspaceId],
    access: &dyn WorkspaceAccess,
) -> Vec<WorkspaceId> {
    ids.iter()
        .filter(|id| access.allows_workspace(id))
        .cloned()
        .collect()
}

/// Default workspace candidates in explicit precedence order. `home` wins
/// only when it exists and is a directory; otherwise the process cwd is the
/// final fallback even when it cannot be stat'ed.
pub async fn default_workspace_directory(home: &str, cwd: &str) -> String {
    if tokio::fs::metadata(home)
        .await
        .is_ok_and(|meta| meta.is_dir())
    {
        home.into()
    } else {
        cwd.into()
    }
}

fn hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

fn breadcrumbs(path: &Path, home: &str) -> Vec<DirectoryEntry> {
    let mut rows = Vec::new();
    let mut cursor = Some(path);
    while let Some(current) = cursor {
        let raw = current.to_string_lossy().into_owned();
        let name = if raw == home {
            "~".into()
        } else {
            current
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.clone())
        };
        rows.push(DirectoryEntry {
            name,
            path: raw,
            hidden: false,
        });
        cursor = current.parent();
    }
    rows.reverse();
    rows
}

/// List one directory level for the in-page picker: directories only, stable
/// case-insensitive name order, hidden entries included but marked, and any
/// entries above the cap dropped with `truncated`.
pub async fn list_directory_picker(
    path: &Path,
    home: &str,
    max_entries: usize,
) -> Result<DirectoryListing, String> {
    let mut read = tokio::fs::read_dir(path)
        .await
        .map_err(|error| format!("cannot list directory {}: {error}", path.display()))?;
    let mut entries = Vec::new();
    let mut truncated = false;
    while let Some(entry) = read.next_entry().await.map_err(|error| error.to_string())? {
        let file_type = entry.file_type().await.map_err(|error| error.to_string())?;
        if !file_type.is_dir() {
            continue;
        }
        if entries.len() == max_entries {
            truncated = true;
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        entries.push(DirectoryEntry {
            hidden: hidden_name(&name),
            name,
            path: entry.path().to_string_lossy().into_owned(),
        });
    }
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(DirectoryListing {
        path: path.to_string_lossy().into_owned(),
        home: home.into(),
        crumbs: breadcrumbs(path, home),
        entries,
        truncated,
    })
}

/// Normalize one picker selection. `~` expands only as a complete first path
/// component; later tilde text stays literal.
pub fn normalize_picker_path(input: &str, home: &str, cwd: &Path) -> PathBuf {
    let expanded = if input == "~" {
        home.to_string()
    } else if let Some(rest) = input.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        input.into()
    };
    let path = PathBuf::from(expanded);
    if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    }
}

/// Session activity admission: any live activity blocks archival unless the
/// caller explicitly asked to stop it.
pub fn archive_admission(
    activities: &[SessionActivity],
    stop_activity: Option<bool>,
) -> Result<(), String> {
    if stop_activity == Some(true) || activities.is_empty() {
        return Ok(());
    }
    let mut kinds = HashSet::new();
    for activity in activities {
        kinds.insert(activity.kind.clone());
    }
    Err(format!(
        "session has active work: {}",
        kinds.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn access_filters_nested_sessions() {
        let baseline = WorkspaceBaseline {
            items: vec![WorkspaceView {
                workspace_id: "w".into(),
                path: "/x".into(),
                title: "x".into(),
                session_ids: vec!["a".into(), "b".into()],
                created_at: "1".into(),
                updated_at: "2".into(),
            }],
            archived_session_ids: vec!["a".into(), "b".into()],
            pinned_session_ids: vec!["b".into()],
        };
        struct A;
        impl WorkspaceAccess for A {
            fn allows_workspace(&self, _: &str) -> bool {
                true
            }
            fn allows_session(&self, id: &str) -> bool {
                id == "a"
            }
        }
        let filtered = filter_baseline(&baseline, &A);
        assert_eq!(filtered.items[0].session_ids, vec!["a"]);
        assert_eq!(filtered.archived_session_ids, vec!["a"]);
        assert!(filtered.pinned_session_ids.is_empty());
    }
}
