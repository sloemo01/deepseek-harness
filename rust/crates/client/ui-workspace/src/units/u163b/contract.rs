//! Contract types of `packages/client/ui-workspace/src/client/contract/slots.ts`
//! and `contract/toast.ts`.
//!
//! The TypeScript contract is a slots/injection wiring surface; its durable
//! content is the set of owner shares, keyed notice payloads, and dialog
//! request types. In the native rewrite these become plain data types plus
//! documented callback surfaces. Slot registration itself is integration
//! machinery outside this crate.

use std::collections::HashSet;

use crate::units::u163a::model::{SessionId, WorkspaceId};

/// One request for the existing Workspace rename or delete dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceActionRequest {
    pub action: WorkspaceActionKind,
    pub workspace_id: WorkspaceId,
    pub display_title: String,
    pub stored_title: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceActionKind {
    Rename,
    Delete,
}

impl WorkspaceActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Delete => "delete",
        }
    }
}

/// Drag data type a Session row sets to its Session id.
pub const SESSION_DRAG_TYPE: &str = "application/x-dsh-session";

/// Owner share of one Session row action occurrence: the row the action
/// belongs to. Row display title is the persisted title, or empty when the
/// Session has none.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRowOwnerProps {
    /// Session the row shows.
    pub session_id: SessionId,
    /// Row display title.
    pub display_title: String,
}

/// State of one directory-flow hole conversation (`single` kind slots
/// `sidebar.workspaces.directoryFlow`, `conversation.hero.workspace.directoryFlow`,
/// and the picker factory's hole). The occupant reads `open` to run/render
/// its interaction and reports exactly one outcome per open.
///
/// The outcome itself is integration-owned: picked path adoption
/// (`createWorkspace({ path })`), cancellation, and failure reporting are
/// Host callbacks in the TypeScript owner share; the native shell wires them
/// to the workspace controller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectoryFlowState {
    /// True while a picking interaction is requested; flipping back to false
    /// withdraws the request. An unoccupied hole leaves the surface with no
    /// add affordance at all, and the surface withdraws an open flow whose
    /// occupant unloaded mid-interaction.
    pub open: bool,
    /// True while the owner adopts a picked path (`createWorkspace` in
    /// flight); occupants disable their commit affordances.
    pub busy: bool,
}


/// What the Host reported running when it refused a plain archive, in family
/// order. Mirrors `SessionActivity` of the workspace controller.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionActivity {
    pub kind: String,
    pub items: Vec<SessionActivityItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionActivityItem {
    pub id: String,
    pub label: Option<String>,
}

/// A stop-and-archive confirmation the archive action asked for: the Host
/// refused the plain archive because this work still runs.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionArchiveConfirmRequest {
    /// Session to stop and archive.
    pub session_id: SessionId,
    /// The row's display title, named in the dialog.
    pub display_title: String,
    /// What the Host reported running, in family order.
    pub activity: Vec<SessionActivity>,
}

/// A Session rename the rename action asked for; the dialog entry opens on it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRenameTarget {
    /// Session to rename.
    pub session_id: SessionId,
    /// Title the dialog seeds its draft from.
    pub current_title: String,
}

/// Success/warning tone a carried archive notice overrides the default with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CarriedTone {
    Success,
    Warning,
}

impl CarriedTone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Warning => "warning",
        }
    }
}

/// Reason a shortcut-initiated fork failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutForkFailure {
    /// The current Session has no completed turn to fork at.
    Unavailable,
    /// The fork call itself failed.
    Failed,
}

impl ShortcutForkFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
        }
    }
}

/// One transient Workspace notice rendered by the overlay toast entry.
///
/// Mirror of the `RowToast` discriminated union. `archived` and
/// `stoppedAndArchived` may carry an owner-supplied message/tone that
/// override the localized defaults; `createFailed` carries the untranslated
/// Host refusal (`code: message`) verbatim.
#[derive(Clone, Debug, PartialEq)]
pub enum RowToast {
    Archived {
        session_id: SessionId,
        message: Option<String>,
        tone: Option<CarriedTone>,
    },
    StoppedAndArchived {
        session_id: SessionId,
        message: Option<String>,
        tone: Option<CarriedTone>,
    },
    ReadingFailed,
    SessionIdCopied,
    SessionIdCopyFailed,
    PinFailed,
    UnpinFailed,
    ArchivedNotOpenable,
    DefaultWorkspaceFailed,
    ForkRequiresOpen {
        session_id: SessionId,
    },
    ShortcutForkFailed {
        reason: ShortcutForkFailure,
    },
    CreateFailed {
        message: String,
    },
}

/// Business key of one existing Workspace notice; keyed-slot discriminator.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ToastKind {
    Archived,
    StoppedAndArchived,
    ReadingFailed,
    SessionIdCopied,
    SessionIdCopyFailed,
    PinFailed,
    UnpinFailed,
    ArchivedNotOpenable,
    DefaultWorkspaceFailed,
    ForkRequiresOpen,
    ShortcutForkFailed,
    CreateFailed,
}

impl ToastKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Archived => "archived",
            Self::StoppedAndArchived => "stoppedAndArchived",
            Self::ReadingFailed => "readingFailed",
            Self::SessionIdCopied => "sessionIdCopied",
            Self::SessionIdCopyFailed => "sessionIdCopyFailed",
            Self::PinFailed => "pinFailed",
            Self::UnpinFailed => "unpinFailed",
            Self::ArchivedNotOpenable => "archivedNotOpenable",
            Self::DefaultWorkspaceFailed => "defaultWorkspaceFailed",
            Self::ForkRequiresOpen => "forkRequiresOpen",
            Self::ShortcutForkFailed => "shortcutForkFailed",
            Self::CreateFailed => "createFailed",
        }
    }
}

impl RowToast {
    /// The keyed-slot discriminator selecting this notice's presentation.
    pub fn kind(&self) -> ToastKind {
        match self {
            Self::Archived { .. } => ToastKind::Archived,
            Self::StoppedAndArchived { .. } => ToastKind::StoppedAndArchived,
            Self::ReadingFailed => ToastKind::ReadingFailed,
            Self::SessionIdCopied => ToastKind::SessionIdCopied,
            Self::SessionIdCopyFailed => ToastKind::SessionIdCopyFailed,
            Self::PinFailed => ToastKind::PinFailed,
            Self::UnpinFailed => ToastKind::UnpinFailed,
            Self::ArchivedNotOpenable => ToastKind::ArchivedNotOpenable,
            Self::DefaultWorkspaceFailed => ToastKind::DefaultWorkspaceFailed,
            Self::ForkRequiresOpen { .. } => ToastKind::ForkRequiresOpen,
            Self::ShortcutForkFailed { .. } => ToastKind::ShortcutForkFailed,
            Self::CreateFailed { .. } => ToastKind::CreateFailed,
        }
    }

    /// Attach the display sequence. `seq` keys remounts so a repeated notice
    /// restarts its hold.
    pub fn at_seq(self, seq: u64) -> RowToastState {
        RowToastState { notice: self, seq }
    }
}

/// The notice on display; `seq` keys remounts so a repeated notice restarts
/// its hold.
#[derive(Clone, Debug, PartialEq)]
pub struct RowToastState {
    pub notice: RowToast,
    pub seq: u64,
}

impl RowToastState {
    pub fn kind(&self) -> ToastKind {
        self.notice.kind()
    }
}

/// Display tone of one toast occurrence. `Plain` keeps the icon seat's
/// warning tint when an icon is present and renders no leading glyph
/// otherwise; `Warning` forces the warning glyph; `Success` renders the
/// design's circled green check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToastTone {
    Plain,
    Warning,
    Success,
}

/// One inline action continuing the notice sentence: optional plain-text
/// `prefix` (a connective like 或) followed by the localized `label` as blue
/// clickable text.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastAction {
    pub label: String,
    pub prefix: Option<String>,
    /// Opaque owner action key; the native shell dispatches the press back
    /// to the business callback that produced the display.
    pub action: ToastActionId,
}

/// Identity of the business callback a toast action press invokes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ToastActionId {
    /// Undo an archive from its notice (carries the notice's Session).
    UndoArchive,
    /// Switch the archived filter to "show" so the row is back in view.
    ShowArchived,
    /// Open the fork source without retrying the fork.
    OpenForkSource,
}

/// Plain display fields consumed by the shared Toast presentation.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastDisplay {
    pub text: String,
    pub tone: ToastTone,
    /// Full-opacity hold before the fade starts; the shared presentation
    /// defaults to 3000ms when the mapping names none.
    pub hold_ms: Option<u64>,
    pub actions: Vec<ToastAction>,
}

impl ToastDisplay {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: ToastTone::Plain,
            hold_ms: None,
            actions: Vec::new(),
        }
    }
}

/// Per-display identity and dismissal; neither changes when localized
/// content updates.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastOccurrence {
    pub display: ToastDisplay,
    pub seq: u64,
}

/// Registry-global membership sets the row actions read with one lookup
/// each. Mirrors the injected `pinned` / `archived` observable selections.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionMembership {
    pub pinned: HashSet<SessionId>,
    pub archived: HashSet<SessionId>,
}

impl SessionMembership {
    pub fn is_pinned(&self, session_id: &str) -> bool {
        self.pinned.contains(session_id)
    }

    pub fn is_archived(&self, session_id: &str) -> bool {
        self.archived.contains(session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_kind_discriminators_round_trip() {
        let notice = RowToast::CreateFailed {
            message: "x".to_string(),
        };
        assert_eq!(notice.kind(), ToastKind::CreateFailed);
        assert_eq!(notice.kind().as_str(), "createFailed");
        let state = notice.at_seq(7);
        assert_eq!(state.seq, 7);
        assert_eq!(state.kind(), ToastKind::CreateFailed);
    }

    #[test]
    fn drag_type_is_stable() {
        assert_eq!(SESSION_DRAG_TYPE, "application/x-dsh-session");
    }
}
