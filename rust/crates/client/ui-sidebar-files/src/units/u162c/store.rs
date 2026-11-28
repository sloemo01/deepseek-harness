//! Pane-local file-tree state and pure path/location helpers.
//!
//! Direct port of `packages/client/ui-sidebar-files/src/client/store.ts` to the
//! Rust snapshot-store engine. Mutation method names mirror the TypeScript
//! action names because render adapters and tests exercise the same write set.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore, shallow_equal};
use dsh_util_workspace_path::units::u076c::{
    FileAddress, is_absolute_workspace_path, parse_file_address,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type PaneId = String;
pub type SessionId = String;
pub type TabId = String;

/// The navigator's width before a pane has a preference, in CSS pixels.
pub const DEFAULT_NAVIGATOR_WIDTH: f64 = 260.0;
/// The narrowest navigator, when the row has room for it.
pub const NAVIGATOR_MINIMUM: f64 = 180.0;
/// What a navigator floating over the row leaves of it uncovered.
pub const ROW_REMAINDER: f64 = 120.0;
/// The row width from which a preview's navigator takes its width from the body.
pub const PUSH_FROM: f64 = 560.0;
/// The body width a navigator that takes its width from the body leaves.
pub const PREVIEW_MINIMUM: f64 = 320.0;
/// The navigator card's left plus right margin in the push layout.
pub const PUSH_MARGINS: f64 = 16.0;

/// Resize bounds and drawn width produced by [`navigator_geometry`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavigatorGeometry {
    pub minimum: f64,
    pub maximum: f64,
    pub width: f64,
}

/// Fit the navigator to the row it shares with the preview.
pub fn navigator_geometry(available: Option<f64>, width: f64) -> NavigatorGeometry {
    let Some(available) = available else {
        let drawn = NAVIGATOR_MINIMUM.max(width);
        return NavigatorGeometry {
            minimum: NAVIGATOR_MINIMUM,
            maximum: drawn,
            width: drawn,
        };
    };
    let maximum = (available
        - if available >= PUSH_FROM {
            PUSH_MARGINS + PREVIEW_MINIMUM
        } else {
            ROW_REMAINDER
        })
    .max(0.0);
    let minimum = NAVIGATOR_MINIMUM.min(maximum);
    NavigatorGeometry {
        minimum,
        maximum,
        width: width.clamp(minimum, maximum),
    }
}

/// What a workspace child resolves to in a directory listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceEntryType {
    File,
    Directory,
    Other,
}

/// One direct child of a listed workspace directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDirectoryEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: WorkspaceEntryType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// One directory's contents, as one expanded level of the tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirLevel {
    pub entries: Vec<WorkspaceDirectoryEntry>,
    pub truncated: bool,
}

/// Structured Remote failure shape carried across the Host wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Value,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }
}

/// Result shape returned by generated Remote methods.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteResult<T> {
    Ok(T),
    Err(RemoteFailure),
}

impl<T> RemoteResult<T> {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

fn false_value(value: &bool) -> bool {
    !*value
}

/// What one directory level is doing right now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LevelState {
    Loading,
    Ready {
        level: DirLevel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failure: Option<RemoteFailure>,
        #[serde(default, skip_serializing_if = "false_value")]
        refreshing: bool,
    },
    Failed {
        failure: RemoteFailure,
    },
}

impl LevelState {
    pub fn ready(level: DirLevel) -> Self {
        Self::Ready {
            level,
            failure: None,
            refreshing: false,
        }
    }

    pub fn as_ready(&self) -> Option<(&DirLevel, Option<&RemoteFailure>, bool)> {
        match self {
            Self::Ready {
                level,
                failure,
                refreshing,
            } => Some((level, failure.as_ref(), *refreshing)),
            _ => None,
        }
    }
}

/// One pane's tree: its root, the levels it has asked for, and what is open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilesTreeState {
    #[serde(rename = "autoRefresh")]
    pub auto_refresh: bool,
    pub root: String,
    pub levels: BTreeMap<String, LevelState>,
    pub expanded: Vec<String>,
}

/// One settled search, as the pane draws it instead of the tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FilesSearchResult {
    Found {
        query: String,
        tree: Box<FilesTreeState>,
        count: usize,
        truncated: bool,
        incomplete: bool,
        #[serde(rename = "hiddenLeftOut")]
        hidden_left_out: bool,
        excluded: bool,
        ignored: bool,
    },
    Failed {
        query: String,
        failure: RemoteFailure,
    },
}

impl FilesSearchResult {
    pub fn query(&self) -> &str {
        match self {
            Self::Found { query, .. } | Self::Failed { query, .. } => query,
        }
    }
}

/// One pane's search while its query is not blank.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilesSearchState {
    pub pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<FilesSearchResult>,
}

/// One pane's navigator: visibility, width, tree, query and search.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilesPaneState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    pub width: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<FilesTreeState>,
    pub query: String,
    #[serde(rename = "searchBarOpen")]
    pub search_bar_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<FilesSearchState>,
}

impl Default for FilesPaneState {
    fn default() -> Self {
        Self {
            open: None,
            width: DEFAULT_NAVIGATOR_WIDTH,
            tree: None,
            query: String::new(),
            search_bar_open: false,
            search: None,
        }
    }
}

/// Every pane's navigator, keyed by pane id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FilesState {
    #[serde(rename = "byPane")]
    pub by_pane: BTreeMap<PaneId, FilesPaneState>,
}

/// The absolute path of one child entry. Joined with `/` whatever the parent's separators.
pub fn child_path(parent: &str, name: &str) -> String {
    format!("{}/{}", parent.trim_end_matches(['/', '\\']), name)
}

/// One listed ancestor of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeFileAncestor {
    pub parent: String,
    pub path: String,
}

/// Where a file sits in the listed tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeFileLocation {
    pub ancestors: Vec<TreeFileAncestor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub pending: bool,
}

/// Whether a root is a Windows drive or UNC path, in either separator spelling.
pub fn windows_root(root: &str) -> bool {
    let path = root.replace('\\', "/");
    (path.len() >= 3
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
        && path.as_bytes()[2] == b'/')
        || path.starts_with("//")
}

/// Walk the listed levels to a workspace-relative file, keeping the listing's
/// spelling of each name; a Windows root also matches names regardless of case.
pub fn locate_file(tree: &FilesTreeState, relative_path: &str) -> TreeFileLocation {
    let caseless = windows_root(&tree.root);
    let parts: Vec<&str> = relative_path.split('/').collect();
    let mut ancestors = Vec::new();
    let mut parent = tree.root.clone();
    for (index, part) in parts.iter().enumerate() {
        let Some(level) = tree.levels.get(&parent) else {
            return TreeFileLocation {
                ancestors,
                current: None,
                pending: true,
            };
        };
        let LevelState::Ready {
            level, refreshing, ..
        } = level
        else {
            return TreeFileLocation {
                ancestors,
                current: None,
                pending: matches!(level, LevelState::Loading),
            };
        };
        let wanted = if index + 1 == parts.len() {
            WorkspaceEntryType::File
        } else {
            WorkspaceEntryType::Directory
        };
        let candidates: Vec<&WorkspaceDirectoryEntry> = level
            .entries
            .iter()
            .filter(|entry| entry.kind == wanted)
            .collect();
        let entry = candidates
            .iter()
            .copied()
            .find(|candidate| candidate.name == *part)
            .or_else(|| {
                caseless
                    .then(|| {
                        candidates
                            .iter()
                            .copied()
                            .find(|candidate| candidate.name.to_lowercase() == part.to_lowercase())
                    })
                    .flatten()
            });
        let Some(entry) = entry else {
            return TreeFileLocation {
                ancestors,
                current: None,
                pending: *refreshing,
            };
        };
        let path = child_path(&parent, &entry.name);
        if wanted == WorkspaceEntryType::Directory {
            ancestors.push(TreeFileAncestor {
                parent: parent.clone(),
                path: path.clone(),
            });
        }
        parent = path;
    }
    TreeFileLocation {
        ancestors,
        current: Some(parent),
        pending: false,
    }
}

/// An absolute `/`-separated path relative to a tree's root.
pub fn under_root(path: &str, root: &str) -> Option<String> {
    let prefix = format!("{}/", root.replace('\\', "/").trim_end_matches('/'));
    let Some(head) = path.get(..prefix.len().min(path.len())) else {
        return None;
    };
    let caseless = windows_root(&prefix);
    let matches = if caseless {
        head.to_lowercase() == prefix.to_lowercase()
    } else {
        head == prefix
    };
    (matches && path.len() >= prefix.len()).then(|| path[prefix.len()..].to_owned())
}

/// The workspace-relative path of the file a tab shows, when it is a file of
/// this Session under the tree's root. Dot segments are not resolved.
pub fn relative_file_of(address: &str, session_id: &str, root: &str) -> Option<String> {
    let file = parse_file_address(address)?;
    let FileAddress::Session {
        session_id: file_session,
        path,
    } = file
    else {
        return None;
    };
    if file_session != session_id {
        return None;
    }
    let path = path.replace('\\', "/");
    let normalized = if is_absolute_workspace_path(&path) {
        under_root(&path, root)?
    } else {
        path
    };
    if normalized.is_empty() || is_absolute_workspace_path(&normalized) {
        return None;
    }
    if normalized
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(normalized)
}

fn pane_mut<'a>(state: &'a mut FilesState, pane_id: &str) -> &'a mut FilesPaneState {
    state
        .by_pane
        .entry(pane_id.to_owned())
        .or_insert_with(FilesPaneState::default)
}

fn tree_mut<'a>(state: &'a mut FilesState, pane_id: &str) -> &'a mut FilesTreeState {
    let Some(pane) = state.by_pane.get_mut(pane_id) else {
        panic!("ui-sidebar-files: no tree for pane \"{pane_id}\"");
    };
    pane.tree
        .as_mut()
        .unwrap_or_else(|| panic!("ui-sidebar-files: no tree for pane \"{pane_id}\""))
}

/// Live per-Session files store. Snapshots are immutable values; every public
/// method is one write in the exact action vocabulary of the TypeScript store.
#[derive(Clone)]
pub struct FilesStore {
    inner: Arc<SnapshotStore<FilesState>>,
}

impl FilesStore {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(SnapshotStore::new(
                FilesState::default(),
                FlushMode::Sync,
                None,
            )),
        }
    }

    pub fn snapshot(&self) -> FilesState {
        self.inner.get_snapshot()
    }

    pub fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        self.inner.subscribe(listener)
    }

    pub fn raw_store(&self) -> Arc<SnapshotStore<FilesState>> {
        Arc::clone(&self.inner)
    }

    fn update(&self, write: impl FnOnce(&mut FilesState)) {
        self.inner.update(write)
    }

    pub fn auto_refresh(&self, pane_id: &str, enabled: bool) {
        self.update(|state| tree_mut(state, pane_id).auto_refresh = enabled)
    }

    pub fn start(&self, pane_id: &str, root: &str) {
        self.update(|state| {
            pane_mut(state, pane_id).tree = Some(FilesTreeState {
                auto_refresh: true,
                root: root.to_owned(),
                levels: BTreeMap::new(),
                expanded: vec![root.to_owned()],
            });
        })
    }

    pub fn loading(&self, pane_id: &str, path: &str) {
        self.update(|state| {
            let tree = tree_mut(state, pane_id);
            match tree.levels.get(path).cloned() {
                Some(LevelState::Ready {
                    level,
                    failure,
                    refreshing: false,
                }) => {
                    tree.levels.insert(
                        path.to_owned(),
                        LevelState::Ready {
                            level,
                            failure,
                            refreshing: true,
                        },
                    );
                }
                Some(LevelState::Ready { .. }) => {}
                _ => {
                    tree.levels.insert(path.to_owned(), LevelState::Loading);
                }
            }
        })
    }

    pub fn loaded(&self, pane_id: &str, path: &str, level: DirLevel) {
        self.update(|state| {
            let tree = tree_mut(state, pane_id);
            if let Some(LevelState::Ready {
                level: previous, ..
            }) = tree.levels.get(path).cloned()
            {
                let directories: std::collections::BTreeSet<&str> = level
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == WorkspaceEntryType::Directory)
                    .map(|entry| entry.name.as_str())
                    .collect();
                for entry in previous.entries {
                    if entry.kind != WorkspaceEntryType::Directory
                        || directories.contains(entry.name.as_str())
                    {
                        continue;
                    }
                    let removed = child_path(path, &entry.name);
                    tree.expanded.retain(|value| {
                        value != &removed && !value.starts_with(&format!("{removed}/"))
                    });
                    let removed_prefix = format!("{removed}/");
                    tree.levels
                        .retain(|key, _| key != &removed && !key.starts_with(&removed_prefix));
                }
            }
            tree.levels
                .insert(path.to_owned(), LevelState::ready(level));
        })
    }

    pub fn failed(&self, pane_id: &str, path: &str, failure: RemoteFailure) {
        self.update(|state| {
            let tree = tree_mut(state, pane_id);
            let next = match tree.levels.get(path).cloned() {
                Some(LevelState::Ready { level, .. }) => LevelState::Ready {
                    level,
                    failure: Some(failure.clone()),
                    refreshing: false,
                },
                _ => LevelState::Failed {
                    failure: failure.clone(),
                },
            };
            tree.levels.insert(path.to_owned(), next);
            let below = format!("{}/", path.trim_end_matches(['/', '\\']));
            let keys: Vec<String> = tree
                .levels
                .iter()
                .filter_map(|(key, kept)| match kept {
                    LevelState::Ready {
                        refreshing: true, ..
                    } if key.starts_with(&below) => Some(key.clone()),
                    _ => None,
                })
                .collect();
            for key in keys {
                if let Some(LevelState::Ready {
                    level,
                    failure: kept_failure,
                    ..
                }) = tree.levels.get(&key).cloned()
                {
                    tree.levels.insert(
                        key,
                        LevelState::Ready {
                            level,
                            failure: kept_failure,
                            refreshing: false,
                        },
                    );
                }
            }
        })
    }

    pub fn toggled(&self, pane_id: &str, path: &str) {
        self.update(|state| {
            let tree = tree_mut(state, pane_id);
            if let Some(index) = tree.expanded.iter().position(|value| value == path) {
                tree.expanded.remove(index);
            } else {
                tree.expanded.push(path.to_owned());
            }
        })
    }

    pub fn shown(&self, pane_id: &str, open: bool) {
        self.update(|state| pane_mut(state, pane_id).open = Some(open))
    }

    pub fn search_bar_shown(&self, pane_id: &str, open: bool) {
        self.update(|state| pane_mut(state, pane_id).search_bar_open = open)
    }

    pub fn resized(&self, pane_id: &str, width: f64) {
        self.update(|state| pane_mut(state, pane_id).width = width)
    }

    pub fn forget(&self, pane_id: &str) {
        self.update(|state| {
            state.by_pane.remove(pane_id);
        })
    }

    pub fn queried(&self, pane_id: &str, query: &str) {
        self.update(|state| {
            let pane = pane_mut(state, pane_id);
            pane.query = query.to_owned();
            if query.trim().is_empty() {
                pane.search = None;
            }
        })
    }

    pub fn searching(&self, pane_id: &str) {
        self.update(|state| {
            let Some(pane) = state.by_pane.get_mut(pane_id) else {
                return;
            };
            if pane.query.trim().is_empty() {
                return;
            }
            let result = pane
                .search
                .as_ref()
                .and_then(|search| match &search.result {
                    Some(FilesSearchResult::Failed { .. }) | None => None,
                    found => found.clone(),
                });
            pane.search = Some(FilesSearchState {
                pending: true,
                result,
            });
        })
    }

    pub fn searched(&self, pane_id: &str, result: FilesSearchResult) {
        self.update(|state| {
            let Some(pane) = state.by_pane.get_mut(pane_id) else {
                return;
            };
            if !pane.query.trim().is_empty() {
                pane.search = Some(FilesSearchState {
                    pending: false,
                    result: Some(result),
                });
            }
        })
    }

    pub fn search_toggled(&self, pane_id: &str, path: &str) {
        self.update(|state| {
            let Some(search) = state
                .by_pane
                .get_mut(pane_id)
                .and_then(|pane| pane.search.as_mut())
            else {
                return;
            };
            let Some(FilesSearchResult::Found { tree, .. }) = search.result.as_mut() else {
                return;
            };
            if let Some(index) = tree.expanded.iter().position(|value| value == path) {
                tree.expanded.remove(index);
            } else {
                tree.expanded.push(path.to_owned());
            }
        })
    }
}

impl Default for FilesStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Factory mirror of `createFilesStore`: each `create` mints an independent live store.
#[derive(Clone, Copy, Debug, Default)]
pub struct FilesStoreFactory;

impl FilesStoreFactory {
    pub fn create(&self, _scope_key: Option<&str>) -> FilesStore {
        FilesStore::new()
    }
}

pub fn create_files_store() -> FilesStoreFactory {
    FilesStoreFactory
}

/// Re-export the client-store shallow equality helper for adapters that mirror
/// zustand selector behavior.
pub fn files_shallow_equal(a: &Value, b: &Value) -> bool {
    shallow_equal(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ROOT: &str = "/work/app";
    const PANE: &str = "pane-1";

    fn level() -> DirLevel {
        DirLevel {
            entries: vec![
                WorkspaceDirectoryEntry {
                    name: "src".into(),
                    kind: WorkspaceEntryType::Directory,
                    size: None,
                },
                WorkspaceDirectoryEntry {
                    name: "README.md".into(),
                    kind: WorkspaceEntryType::File,
                    size: Some(12),
                },
            ],
            truncated: false,
        }
    }

    #[test]
    fn geometry_matches_oracle() {
        assert_eq!(
            navigator_geometry(None, 80.0),
            NavigatorGeometry {
                minimum: 180.0,
                maximum: 180.0,
                width: 180.0
            }
        );
        assert_eq!(
            navigator_geometry(Some(1000.0), 900.0),
            NavigatorGeometry {
                minimum: 180.0,
                maximum: 664.0,
                width: 664.0
            }
        );
        assert_eq!(
            navigator_geometry(Some(300.0), 260.0),
            NavigatorGeometry {
                minimum: 180.0,
                maximum: 180.0,
                width: 180.0
            }
        );
    }

    #[test]
    fn child_paths_and_windows_roots_match_oracle() {
        assert_eq!(child_path("/work/app/", "src"), "/work/app/src");
        assert_eq!(child_path("/", "etc"), "/etc");
        assert_eq!(child_path("C:\\work\\", "src"), "C:\\work/src");
        assert!(windows_root("C:/"));
        assert!(windows_root("\\\\server\\share"));
        assert!(!windows_root("/posix"));
    }

    #[test]
    fn store_lifecycle_and_refresh_failure_match_oracle() {
        let store = FilesStore::new();
        store.start(PANE, ROOT);
        store.loading(PANE, ROOT);
        assert!(matches!(
            store.snapshot().by_pane[PANE].tree.as_ref().unwrap().levels[ROOT],
            LevelState::Loading
        ));
        store.loaded(PANE, ROOT, level());
        store.loading(PANE, ROOT);
        let failure = RemoteFailure::new("workspace-file/not-found", "gone", json!({"path": ROOT}));
        store.failed(PANE, ROOT, failure.clone());
        assert_eq!(
            store.snapshot().by_pane[PANE].tree.as_ref().unwrap().levels[ROOT],
            LevelState::Ready {
                level: level(),
                failure: Some(failure),
                refreshing: false,
            }
        );
    }

    #[test]
    fn removed_directory_prunes_descendants_and_expansion() {
        let store = FilesStore::new();
        let child = format!("{ROOT}/src");
        let grandchild = format!("{child}/nested");
        store.start(PANE, ROOT);
        store.loaded(
            PANE,
            ROOT,
            DirLevel {
                entries: vec![WorkspaceDirectoryEntry {
                    name: "src".into(),
                    kind: WorkspaceEntryType::Directory,
                    size: None,
                }],
                truncated: false,
            },
        );
        store.toggled(PANE, &child);
        store.toggled(PANE, &grandchild);
        store.loaded(PANE, &child, level());
        store.loaded(PANE, &grandchild, level());
        store.loaded(PANE, ROOT, DirLevel::default());
        let tree = store.snapshot().by_pane[PANE].tree.clone().unwrap();
        assert_eq!(tree.expanded, vec![ROOT]);
        assert_eq!(tree.levels.keys().cloned().collect::<Vec<_>>(), vec![ROOT]);
    }

    #[test]
    fn search_actions_ignore_blank_queries_and_keep_found_result_pending() {
        let store = FilesStore::new();
        store.searching(PANE);
        assert!(store.snapshot().by_pane.is_empty());
        store.queried(PANE, "a");
        store.searching(PANE);
        assert_eq!(
            store.snapshot().by_pane[PANE].search,
            Some(FilesSearchState {
                pending: true,
                result: None
            })
        );
        let result = FilesSearchResult::Found {
            query: "a".into(),
            tree: Box::new(FilesTreeState {
                auto_refresh: false,
                root: ROOT.into(),
                levels: BTreeMap::new(),
                expanded: vec![ROOT.into()],
            }),
            count: 0,
            truncated: false,
            incomplete: false,
            hidden_left_out: true,
            excluded: true,
            ignored: true,
        };
        store.searched(PANE, result.clone());
        store.queried(PANE, "ab");
        store.searching(PANE);
        assert_eq!(
            store.snapshot().by_pane[PANE].search,
            Some(FilesSearchState {
                pending: true,
                result: Some(result)
            })
        );
        store.queried(PANE, "");
        assert_eq!(store.snapshot().by_pane[PANE].search, None);
    }
}
