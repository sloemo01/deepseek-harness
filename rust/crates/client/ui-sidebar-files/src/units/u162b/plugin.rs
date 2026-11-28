//! Browser-plugin mounting contract from `client/index.ts`.
//!
//! Cordis, slot, and shortcut registries are owned by other migration lanes. This
//! module implements the files plugin's exact registration metadata, per-tab face
//! placement semantics, and workspace-command routing decision behind narrow facades.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::face::{FilesFace, ReleaseGuard};
use super::locales::SIDEBAR_FILES_NS;
use crate::units::u162c::store::{PaneId, SessionId, TabId};

pub const FILES_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-files";
pub const FILES_KIND: &str = "files";
pub const WORKSPACE_FILES_COMMAND: &str = "workspace.files";

/// Required browser services in source order.
pub const INJECT: [&str; 6] = [
    "slots",
    "locale",
    "sidebarRightTabs",
    "sidebarRight",
    "remote",
    "remote.workspaceFiles",
];

pub mod slots {
    pub const FILE_ACTIONS: &str = "sidebar.right.tab.files.actions";
    pub const TREE_FACTORY: &str = "sidebar.files.tree";
    pub const NAVIGATOR_FACTORY: &str = "sidebar.files.navigator";
    pub const NAVIGATOR_TOGGLE_FACTORY: &str = "sidebar.files.navigator.toggle";
    pub const TAB_BODY: &str = "sidebar.right.pane.tab";
    pub const TAB_TITLE: &str = "sidebar.right.pane.tab.title";
    pub const TREE_ACCESSORY: &str = "accessory";
}

/// One platform-default shortcut binding (`code` plus modifiers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub code: &'static str,
    pub modifiers: &'static [&'static str],
}

/// Exact `workspace.files` shortcut registration facts.
pub fn workspace_files_shortcut_defaults() -> [(&'static str, ShortcutBinding); 5] {
    [
        (
            "desktop:macos",
            ShortcutBinding {
                code: "KeyP",
                modifiers: &["primary"],
            },
        ),
        (
            "desktop:windows",
            ShortcutBinding {
                code: "KeyP",
                modifiers: &["primary"],
            },
        ),
        (
            "desktop:linux",
            ShortcutBinding {
                code: "KeyP",
                modifiers: &["primary"],
            },
        ),
        (
            "web:macos",
            ShortcutBinding {
                code: "KeyP",
                modifiers: &["primary", "alt"],
            },
        ),
        (
            "web:windows",
            ShortcutBinding {
                code: "KeyP",
                modifiers: &["primary", "alt"],
            },
        ),
    ]
}

pub const WORKSPACE_FILES_ALIASES: [&str; 2] = ["workspace files", "files"];
pub const WORKSPACE_FILES_REGIONS: [&str; 3] = ["page", "editable", "terminal"];

/// Target facts supplied by the right-sidebar command target resolver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesCommandTarget {
    pub session_id: SessionId,
    pub pane_id: PaneId,
    pub tab_id: Option<TabId>,
    pub host: FilesCommandHost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesCommandHost {
    Dock,
    Page,
    Other,
}

/// What the resolved workspace-files command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesCommandResolution {
    BlockedNoSession,
    FocusPlacedNavigator {
        session_id: SessionId,
        pane_id: PaneId,
        tab_id: TabId,
        expand_sidebar: bool,
    },
    OpenFilesPage(FilesCommandTarget),
}

/// Per-session, per-tab counted face placements. Multiple drawings may place
/// the same face; only the last release removes it, and a newer face replaces the old target.
pub struct FilesPlacementBook {
    beside: Mutex<HashMap<SessionId, HashMap<TabId, PlacedFace>>>,
}

struct PlacedFace {
    face: Arc<FilesFace>,
    placed: usize,
}

impl Default for FilesPlacementBook {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesPlacementBook {
    pub fn new() -> Self {
        Self {
            beside: Mutex::new(HashMap::new()),
        }
    }

    /// Place `face` beside one tab. The returned guard is counted independently.
    pub fn place(
        self: &Arc<Self>,
        session_id: &str,
        tab_id: &str,
        face: Arc<FilesFace>,
    ) -> ReleaseGuard {
        {
            let mut beside = self.beside.lock().expect("files placements poisoned");
            let tabs = beside.entry(session_id.to_owned()).or_default();
            let same_face = tabs
                .get(tab_id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.face, &face));
            if !same_face {
                tabs.insert(tab_id.to_owned(), PlacedFace { face, placed: 0 });
            }
            tabs.get_mut(tab_id).expect("placement inserted").placed += 1;
        }
        let book = Arc::clone(self);
        let session = session_id.to_owned();
        let tab = tab_id.to_owned();
        ReleaseGuard::new(move || {
            let mut beside = book.beside.lock().expect("files placements poisoned");
            let Some(tabs) = beside.get_mut(&session) else {
                return;
            };
            let remove = if let Some(entry) = tabs.get_mut(&tab) {
                entry.placed = entry.placed.saturating_sub(1);
                entry.placed == 0
            } else {
                false
            };
            if remove {
                tabs.remove(&tab);
            }
            if tabs.is_empty() {
                beside.remove(&session);
            }
        })
    }

    pub fn placed(&self, session_id: &str, tab_id: &str) -> Option<Arc<FilesFace>> {
        self.beside
            .lock()
            .expect("files placements poisoned")
            .get(session_id)
            .and_then(|tabs| tabs.get(tab_id))
            .map(|entry| Arc::clone(&entry.face))
    }

    pub fn is_empty(&self) -> bool {
        self.beside
            .lock()
            .expect("files placements poisoned")
            .is_empty()
    }
}

/// Route the `workspace.files` command exactly as `index.ts` does. A docked tab
/// with a mounted navigator keeps it and focuses its search field; elsewhere the
/// files page opens or is revealed.
pub fn resolve_workspace_files_command(
    target: Option<FilesCommandTarget>,
    placements: &FilesPlacementBook,
    sidebar_expanded: bool,
) -> FilesCommandResolution {
    let Some(target) = target else {
        return FilesCommandResolution::BlockedNoSession;
    };
    if target.host == FilesCommandHost::Dock {
        if let Some(tab_id) = target.tab_id.clone() {
            if placements.placed(&target.session_id, &tab_id).is_some() {
                return FilesCommandResolution::FocusPlacedNavigator {
                    session_id: target.session_id,
                    pane_id: target.pane_id,
                    tab_id,
                    expand_sidebar: !sidebar_expanded,
                };
            }
        }
    }
    FilesCommandResolution::OpenFilesPage(target)
}

/// Static registration plan consumed by the native shell integration. Ordering
/// matches the TypeScript `apply` body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesRegistration {
    Shortcut,
    SidebarTabType,
    LocaleDictionaries,
    TreeFactory,
    NavigatorFactory,
    NavigatorToggleFactory,
    FilesTabBody,
    FilesTabTitle,
}

pub fn registration_plan() -> [FilesRegistration; 8] {
    [
        FilesRegistration::Shortcut,
        FilesRegistration::SidebarTabType,
        FilesRegistration::LocaleDictionaries,
        FilesRegistration::TreeFactory,
        FilesRegistration::NavigatorFactory,
        FilesRegistration::NavigatorToggleFactory,
        FilesRegistration::FilesTabBody,
        FilesRegistration::FilesTabTitle,
    ]
}

pub fn locale_namespace() -> &'static str {
    SIDEBAR_FILES_NS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_without_session_is_blocked() {
        assert_eq!(
            resolve_workspace_files_command(None, &FilesPlacementBook::new(), true),
            FilesCommandResolution::BlockedNoSession
        );
    }

    #[test]
    fn shortcut_metadata_is_exact() {
        let defaults = workspace_files_shortcut_defaults();
        assert_eq!(defaults.len(), 5);
        assert_eq!(defaults[0].1.code, "KeyP");
        assert_eq!(defaults[3].1.modifiers, ["primary", "alt"]);
        assert_eq!(WORKSPACE_FILES_REGIONS, ["page", "editable", "terminal"]);
    }

    #[test]
    fn registration_order_matches_apply() {
        let plan = registration_plan();
        assert_eq!(plan[0], FilesRegistration::Shortcut);
        assert_eq!(plan[7], FilesRegistration::FilesTabTitle);
    }
}
