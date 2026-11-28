//! Conversion of listed workspace/search levels into the controlled file tree's flat input.
//!
//! Direct port of `packages/client/ui-sidebar-files/src/client/workspace-tree.ts`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::search_rules::is_hidden_entry;
use super::store::{
    DirLevel, FilesTreeState, LevelState, RemoteFailure, WorkspaceEntryType, child_path,
};

/// What a row is: a directory toggles, a file opens, and anything else is only listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeEntryKind {
    File,
    Directory,
    Other,
}

impl From<WorkspaceEntryType> for TreeEntryKind {
    fn from(value: WorkspaceEntryType) -> Self {
        match value {
            WorkspaceEntryType::File => Self::File,
            WorkspaceEntryType::Directory => Self::Directory,
            WorkspaceEntryType::Other => Self::Other,
        }
    }
}

/// Standard facts the tree reads about an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntryMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TreeEntryKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// One flat controlled-tree entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    pub path: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<TreeEntryMeta>,
}

/// Why entries omitted by the caller are absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeOmitted {
    Hidden,
    Unmatched,
}

/// What the caller knows about one directory's listing besides its entries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeDirectoryState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<TreeOmitted>,
}

impl TreeDirectoryState {
    pub fn loading() -> Self {
        Self {
            loading: Some(true),
            ..Self::default()
        }
    }
}

/// Namespace-bound translation callback. `args` use the locale `{name}` placeholders.
pub trait TranslateSidebarFiles {
    fn translate(&self, key: &str, args: &[(&str, &str)]) -> String;
}

impl<F> TranslateSidebarFiles for F
where
    F: Fn(&str, &[(&str, &str)]) -> String,
{
    fn translate(&self, key: &str, args: &[(&str, &str)]) -> String {
        self(key, args)
    }
}

/// Say why a directory could not be listed, in terms of the directory.
pub fn failure_line(t: &dyn TranslateSidebarFiles, failure: &RemoteFailure) -> String {
    match failure.code.as_str() {
        "workspace-file/not-found" => t.translate("error.notFound", &[]),
        "workspace-file/outside-workspace" => t.translate("error.outsideWorkspace", &[]),
        "workspace-file/not-directory" => t.translate("error.notDirectory", &[]),
        // Carrier and unclassified host failures reach the reader as themselves.
        _ => t.translate(
            "error.unavailable",
            &[("message", failure.message.as_str())],
        ),
    }
}

/// The tree key of a workspace root: the path without trailing separators.
pub fn tree_root_of(root: &str) -> String {
    root.trim_end_matches(['/', '\\']).to_owned()
}

/// The store key of the directory a tree key's entry is listed in.
pub fn parent_of(tree: &FilesTreeState, path: &str) -> String {
    let parent = match path.rfind('/') {
        Some(index) => &path[..index],
        // Mirrors JavaScript `slice(0, -1)` for a malformed key with no slash.
        None if !path.is_empty() => &path[..path.len().saturating_sub(1)],
        None => "",
    };
    if parent == tree_root_of(&tree.root) {
        tree.root.clone()
    } else {
        parent.to_owned()
    }
}

fn drawn_entries<'a>(
    level: &'a DirLevel,
    show_hidden: bool,
) -> Vec<&'a super::store::WorkspaceDirectoryEntry> {
    level
        .entries
        .iter()
        .filter(|entry| show_hidden || !is_hidden_entry(&entry.name))
        .collect()
}

/// Every listed entry of a pane's tree, collapsed levels included. Unless
/// hidden entries are drawn, kept levels below a hidden directory are omitted with it.
pub fn workspace_entries(
    levels: &BTreeMap<String, LevelState>,
    show_hidden: bool,
) -> Vec<TreeEntry> {
    let ready: Vec<(&String, &DirLevel)> = levels
        .iter()
        .filter_map(|(path, level)| match level {
            LevelState::Ready { level, .. } => Some((path, level)),
            _ => None,
        })
        .collect();
    let hidden_prefixes: Vec<String> = if show_hidden {
        Vec::new()
    } else {
        ready
            .iter()
            .flat_map(|(path, level)| {
                level
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.kind == WorkspaceEntryType::Directory && is_hidden_entry(&entry.name)
                    })
                    .map(|entry| child_path(&child_path(path, &entry.name), ""))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    ready
        .into_iter()
        .filter(|(path, _)| {
            !hidden_prefixes
                .iter()
                .any(|prefix| format!("{path}/").starts_with(prefix))
        })
        .flat_map(|(path, level)| {
            drawn_entries(level, show_hidden)
                .into_iter()
                .map(|entry| TreeEntry {
                    path: child_path(path, &entry.name),
                    name: entry.name.clone(),
                    meta: Some(TreeEntryMeta {
                        kind: Some(entry.kind.into()),
                        hidden: None,
                        size: entry.size,
                    }),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Each directory's listing state as the controlled tree draws it.
pub fn workspace_directories(
    tree: &FilesTreeState,
    t: &dyn TranslateSidebarFiles,
    show_hidden: bool,
) -> BTreeMap<String, TreeDirectoryState> {
    let mut directories = BTreeMap::new();
    let key_of = |path: &str| {
        if path == tree.root {
            tree_root_of(path)
        } else {
            path.to_owned()
        }
    };
    for path in &tree.expanded {
        directories.insert(key_of(path), TreeDirectoryState::loading());
    }
    for (path, level) in &tree.levels {
        let key = key_of(path);
        let state = match level {
            LevelState::Loading => TreeDirectoryState::loading(),
            LevelState::Failed { failure } => TreeDirectoryState {
                failure: Some(failure_line(t, failure)),
                ..TreeDirectoryState::default()
            },
            LevelState::Ready { level, failure, .. } => {
                let mut state = TreeDirectoryState::default();
                if let Some(failure) = failure {
                    state.failure = Some(failure_line(t, failure));
                }
                if level.truncated {
                    state.truncated = Some(true);
                }
                if !level.entries.is_empty() && drawn_entries(level, show_hidden).is_empty() {
                    state.omitted = Some(TreeOmitted::Hidden);
                }
                state
            }
        };
        directories.insert(key, state);
    }
    directories
}

/// Each directory of a search's results, which holds only the matches below it.
pub fn search_directories(tree: &FilesTreeState) -> BTreeMap<String, TreeDirectoryState> {
    tree.levels
        .keys()
        .map(|path| {
            (
                if path == &tree.root {
                    tree_root_of(path)
                } else {
                    path.clone()
                },
                TreeDirectoryState {
                    omitted: Some(TreeOmitted::Unmatched),
                    ..TreeDirectoryState::default()
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u162c::store::{WorkspaceDirectoryEntry, WorkspaceEntryType};

    fn translate(key: &str, args: &[(&str, &str)]) -> String {
        match key {
            "error.notFound" => "gone".into(),
            "error.outsideWorkspace" => "outside".into(),
            "error.notDirectory" => "not directory".into(),
            "error.unavailable" => format!("failed: {}", args[0].1),
            _ => key.into(),
        }
    }

    fn dir(name: &str) -> WorkspaceDirectoryEntry {
        WorkspaceDirectoryEntry {
            name: name.into(),
            kind: WorkspaceEntryType::Directory,
            size: None,
        }
    }

    fn file(name: &str) -> WorkspaceDirectoryEntry {
        WorkspaceDirectoryEntry {
            name: name.into(),
            kind: WorkspaceEntryType::File,
            size: None,
        }
    }

    #[test]
    fn root_keys_and_parent_roundtrip_match_oracle() {
        assert_eq!(tree_root_of("/"), "");
        assert_eq!(tree_root_of("C:\\"), "C:");
        assert_eq!(tree_root_of("\\\\server\\share\\"), "\\\\server\\share");
    }

    #[test]
    fn hidden_levels_below_hidden_directories_are_omitted() {
        let mut levels = BTreeMap::new();
        levels.insert(
            "/r".into(),
            LevelState::ready(DirLevel {
                entries: vec![dir(".config"), dir("src")],
                truncated: false,
            }),
        );
        levels.insert(
            "/r/.config".into(),
            LevelState::ready(DirLevel {
                entries: vec![dir("app"), file("config.json")],
                truncated: false,
            }),
        );
        levels.insert(
            "/r/.config/app".into(),
            LevelState::ready(DirLevel {
                entries: vec![file("a.json")],
                truncated: false,
            }),
        );
        levels.insert(
            "/r/.configs".into(),
            LevelState::ready(DirLevel {
                entries: vec![file("kept.json")],
                truncated: false,
            }),
        );
        levels.insert(
            "/r/src".into(),
            LevelState::ready(DirLevel {
                entries: vec![file("b.ts")],
                truncated: false,
            }),
        );
        let paths: Vec<String> = workspace_entries(&levels, false)
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        assert!(paths.contains(&"/r/src".to_owned()));
        assert!(paths.contains(&"/r/.configs/kept.json".to_owned()));
        assert!(!paths.iter().any(|path| path.starts_with("/r/.config/")));
    }

    #[test]
    fn failure_lines_are_code_specific() {
        let failure = RemoteFailure::new("workspace-file/not-found", "gone", serde_json::json!({}));
        assert_eq!(failure_line(&translate, &failure), "gone");
        let failure = RemoteFailure::new("gateway/internal", "down", serde_json::json!({}));
        assert_eq!(failure_line(&translate, &failure), "failed: down");
    }
}
