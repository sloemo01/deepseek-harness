//! Owner props of the forge panel's extension slots.

use std::future::Future;
use std::pin::Pin;

use crate::units::u044::types::{ChangeRequestRef, ChangeRequestState, ForgeLensFile, SessionId};
use crate::units::u067b::annotations::ForgeLineAnnotation;
use crate::units::u067b::changes_address::ChangesTarget;

pub type SlotClose = Box<dyn FnMut() + Send>;

pub struct ForgeChangesToolbarProps {
    pub target: ChangesTarget,
    pub form: ForgeChangesToolbarForm,
    pub close: SlotClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeChangesToolbarForm {
    Bar,
    Menu,
}

pub struct ForgeChangesFileMenuProps {
    pub target: ChangesTarget,
    pub file: ForgeLensFile,
    pub dismiss: SlotClose,
}

pub struct ForgeLineAnnotationProps {
    pub target: ChangesTarget,
    pub path: String,
    pub annotation: ForgeLineAnnotation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeCommentSelection {
    pub path: String,
    pub side: crate::units::u044::types::DiffSide,
    pub start_line: u32,
    pub end_line: u32,
}

/// Delivers one comment body; resolution is the failure message that keeps the draft, or none to close.
pub type CommentDeliver =
    Box<dyn FnMut(String) -> Pin<Box<dyn Future<Output = Option<String>> + Send>> + Send>;

/// Hands the comment text to `deliver`; the form owns busy/close semantics.
pub type CommentSend = Box<dyn FnMut(CommentDeliver) + Send>;

pub struct ForgeCommentActionsProps {
    pub target: ChangesTarget,
    pub selection: ForgeCommentSelection,
    pub empty: bool,
    pub busy: bool,
    pub send: CommentSend,
}

pub struct ForgeChangeRequestCardActionsProps {
    pub url: String,
    pub reference: Option<ChangeRequestRef>,
    pub head_sha: Option<String>,
    pub state: Option<ChangeRequestState>,
}

/// Moves the draft of the Session a Hero shows to its replacement. Narrow local facade for the
/// conversation slot contract until that lane publishes its Rust type.
pub type WorkspaceSessionAdopter = Box<dyn FnMut(SessionId) + Send>;

/// Resolves a picked Workspace's blank Session, shows it, and adopts the draft in the same step.
pub type WorkspaceSelectedHandler = Box<
    dyn FnMut(String, WorkspaceSessionAdopter) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send,
>;

pub struct ForgeReviewConversationProps {
    pub headline: String,
    pub on_workspace_selected: WorkspaceSelectedHandler,
}

/// Canonical slot names and cardinality/scope metadata, kept as native constants because Rust has
/// no declaration-merging analogue.
pub const FORGE_REVIEW_CONVERSATION_SLOT: &str = "forge.review.conversation";
pub const FORGE_CHANGES_TOOLBAR_SLOT: &str = "forge.changes.toolbar";
pub const FORGE_CHANGES_FILE_MENU_SLOT: &str = "forge.changes.file.menu";
pub const FORGE_DIFF_LINE_ANNOTATION_SLOT: &str = "forge.diff.line.annotation";
pub const FORGE_DIFF_COMMENT_ACTIONS_SLOT: &str = "forge.diff.comment.actions";
pub const FORGE_CHANGE_REQUEST_CARD_ACTIONS_SLOT: &str = "forge.change-request.card.actions";

/// Static slot declaration metadata corresponding to the TypeScript declaration merging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotDeclaration {
    pub name: &'static str,
    pub kind: &'static str,
    pub scope: &'static str,
}

pub const SLOT_DECLARATIONS: &[SlotDeclaration] = &[
    SlotDeclaration {
        name: FORGE_REVIEW_CONVERSATION_SLOT,
        kind: "single",
        scope: "session",
    },
    SlotDeclaration {
        name: FORGE_CHANGES_TOOLBAR_SLOT,
        kind: "list",
        scope: "session",
    },
    SlotDeclaration {
        name: FORGE_CHANGES_FILE_MENU_SLOT,
        kind: "list",
        scope: "session",
    },
    SlotDeclaration {
        name: FORGE_DIFF_LINE_ANNOTATION_SLOT,
        kind: "keyed",
        scope: "session",
    },
    SlotDeclaration {
        name: FORGE_DIFF_COMMENT_ACTIONS_SLOT,
        kind: "list",
        scope: "session",
    },
    SlotDeclaration {
        name: FORGE_CHANGE_REQUEST_CARD_ACTIONS_SLOT,
        kind: "list",
        scope: "session",
    },
];
