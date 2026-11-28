//! Workspace command registrations and browser-owned opening requests.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u163a::model::SessionId;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct WorkspaceShortcutState {
    pub search_request: u64,
    pub add_requested: bool,
    pub directory_busy: bool,
    pub rename_target: Option<RenameTarget>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RenameTarget {
    pub session_id: SessionId,
    pub current_title: String,
}

/// Observable-state owner shared by commands and controls. It intentionally
/// carries no workspace data: only transient requests that must survive remounts.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceShortcutControls {
    state: WorkspaceShortcutState,
}

impl WorkspaceShortcutControls {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> &WorkspaceShortcutState {
        &self.state
    }

    pub fn search(&mut self) {
        self.state.search_request += 1;
    }

    pub fn add(&mut self) {
        if !self.state.directory_busy {
            self.state.add_requested = true;
        }
    }

    pub fn close_add(&mut self) {
        self.state.add_requested = false;
    }
    pub fn directory_busy(&mut self, busy: bool) {
        self.state.directory_busy = busy;
    }

    pub fn rename(&mut self, session_id: impl Into<String>, current_title: impl Into<String>) {
        self.state.rename_target = Some(RenameTarget {
            session_id: session_id.into(),
            current_title: current_title.into(),
        });
    }

    pub fn close_rename(&mut self) {
        self.state.rename_target = None;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Modifier {
    Primary,
    Alt,
    Shift,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutPlatformKind {
    DesktopMacos,
    DesktopWindows,
    DesktopLinux,
    WebMacos,
    WebWindows,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyBinding {
    pub code: &'static str,
    pub modifiers: &'static [Modifier],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutStatus {
    Handled,
    Blocked,
    Pass,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShortcutResolution {
    Handled(&'static str),
    Blocked(&'static str),
    Pass,
}

#[derive(Clone, Debug)]
pub struct WorkspaceShortcutSpec {
    pub id: &'static str,
    pub label_key: &'static str,
    pub aliases: &'static [&'static str],
    pub code: &'static str,
    pub desktop_modifiers: &'static [Modifier],
    pub web_modifiers: &'static [Modifier],
    pub regions: &'static [&'static str],
    pub modals: &'static [&'static str],
}

use Modifier::{Alt, Primary, Shift};

/// Exact default bindings and registration scopes from `shortcuts.ts`.
pub const WORKSPACE_SHORTCUTS: &[WorkspaceShortcutSpec] = &[
    WorkspaceShortcutSpec {
        id: "session.new",
        label_key: "session.new",
        aliases: &["new session", "new chat"],
        code: "KeyN",
        desktop_modifiers: &[Primary],
        web_modifiers: &[Primary, Alt],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "session.search",
        label_key: "search.sessions.aria",
        aliases: &["search sessions"],
        code: "KeyK",
        desktop_modifiers: &[Primary],
        web_modifiers: &[Primary, Alt],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "workspace.add",
        label_key: "workspace.add",
        aliases: &["add workspace", "open folder"],
        code: "KeyO",
        desktop_modifiers: &[Primary],
        web_modifiers: &[Primary, Alt],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "session.rename",
        label_key: "rename.session.title",
        aliases: &["rename session"],
        code: "KeyG",
        desktop_modifiers: &[Primary, Alt],
        web_modifiers: &[Primary, Alt],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "session.fork",
        label_key: "menu.fork",
        aliases: &["fork session"],
        code: "KeyF",
        desktop_modifiers: &[Primary, Alt],
        web_modifiers: &[Primary, Shift],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "session.archive",
        label_key: "menu.archiveSession",
        aliases: &["archive session"],
        code: "KeyA",
        desktop_modifiers: &[Primary, Shift],
        web_modifiers: &[Primary, Alt],
        regions: &["page", "editable"],
        modals: &["sidebar"],
    },
    WorkspaceShortcutSpec {
        id: "session.toggleRead",
        label_key: "shortcut.toggleRead",
        aliases: &["mark as read", "mark as unread", "toggle unread"],
        code: "KeyU",
        desktop_modifiers: &[Primary, Shift],
        web_modifiers: &[Primary, Shift],
        regions: &["page", "editable"],
        modals: &[],
    },
];

/// Blocking context needed by command resolution. These are projections, not
/// service objects: every decision remains testable and explicit.
#[derive(Clone, Debug, Default)]
pub struct ShortcutContext {
    pub current_session: Option<crate::units::u163a::model::SessionSummary>,
    pub modal: Option<String>,
    pub active_panel: Option<String>,
    pub directory_flow_available: bool,
    pub directory_busy: bool,
    pub archived: bool,
    pub may_mark_reading: bool,
    pub reading_ready: bool,
}

fn has_obscuring_modal(context: &ShortcutContext) -> bool {
    context
        .modal
        .as_deref()
        .is_some_and(|modal| modal != "sidebar")
}

pub fn resolve_workspace_add(context: &ShortcutContext) -> ShortcutResolution {
    if !context.directory_flow_available {
        return ShortcutResolution::Blocked("shortcut.noPicker");
    }
    if context.directory_busy {
        return ShortcutResolution::Blocked("shortcut.directoryBusy");
    }
    ShortcutResolution::Handled("workspace.add")
}

pub fn resolve_session_rename(context: &ShortcutContext) -> ShortcutResolution {
    let Some(target) = &context.current_session else {
        return ShortcutResolution::Blocked("shortcut.noSession");
    };
    if target.blank || has_obscuring_modal(context) || context.active_panel.is_some() {
        ShortcutResolution::Blocked("shortcut.noSession")
    } else {
        ShortcutResolution::Handled("session.rename")
    }
}

pub fn resolve_session_fork(context: &ShortcutContext) -> ShortcutResolution {
    let Some(target) = &context.current_session else {
        return ShortcutResolution::Blocked("shortcut.noSession");
    };
    if target.blank {
        return ShortcutResolution::Blocked("shortcut.noCompletedTurn");
    }
    ShortcutResolution::Handled("session.fork")
}

pub fn resolve_session_archive(context: &ShortcutContext) -> ShortcutResolution {
    if context.current_session.is_none() {
        ShortcutResolution::Blocked("shortcut.noSession")
    } else {
        ShortcutResolution::Handled("session.archive")
    }
}

pub fn resolve_toggle_read(context: &ShortcutContext) -> ShortcutResolution {
    let Some(target) = &context.current_session else {
        return ShortcutResolution::Blocked("shortcut.noSession");
    };
    if target.blank {
        return ShortcutResolution::Blocked("shortcut.noSession");
    }
    if !context.may_mark_reading {
        return ShortcutResolution::Pass;
    }
    if context.modal.is_some() {
        return ShortcutResolution::Blocked("shortcut.closeDialog");
    }
    if context.active_panel.is_some() {
        return ShortcutResolution::Blocked("shortcut.closePanel");
    }
    if context.archived {
        return ShortcutResolution::Blocked("shortcut.archivedReading");
    }
    if !context.reading_ready {
        return ShortcutResolution::Blocked("shortcut.readingUnavailable");
    }
    ShortcutResolution::Handled("session.toggleRead")
}
