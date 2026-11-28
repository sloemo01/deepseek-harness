//! Public browser-entry projection of `client/index.ts`.
//!
//! The Rust rewrite has no Cordis browser React mount to execute. This module exposes the exact
//! composition inventory the native shell registers; behavior lives in the sibling modules and the
//! composite GPUI facade re-exported by `u067b::native_views`.

pub use crate::units::u044::types::{
    ForgeExtensionState, ForgeLensFile, ForgeLensFrame, ForgeLensId, ForgeLensKeep,
    ForgeLensRequest, ForgeLineRange, ForgeRegisteredLens,
};
pub use crate::units::u067b::action_toast::ActionToastPresentation;
pub use crate::units::u067b::attention::attention_needed;
pub use crate::units::u067b::changes_address::{ChangesParams, ChangesSource, ChangesTarget};
pub use crate::units::u067b::file_tree_pane::FileTreePosition;
pub use crate::units::u067b::lens_filter::LensChoice;
pub use crate::units::u067b::worktree_name::WorktreeRequestResult;
pub use crate::units::u067c::slots::{
    ForgeChangeRequestCardActionsProps, ForgeChangesFileMenuProps, ForgeChangesToolbarProps,
    ForgeCommentActionsProps, ForgeLineAnnotationProps,
};

/// Services required before the Remote contribution mounts, exactly as `mount.ts` declares.
pub const INJECT: &[&str] = &[
    "remote",
    "slots",
    "locale",
    "sidebarRightTabs",
    "sidebarRight",
    "sessions",
    "configForms",
    "remoteAccess",
    "workspaces",
    "uiWorkspace",
];

/// The worktree row of the Forge bundle, whose Plugins page carries the archive cleanup switch.
pub const WORKTREE_ROW_KEY: &str = "@deepseek-ai/dsh-experimental-forge-bundle#worktree";

/// Loader entry id the worktree service's settings namespace follows.
pub const WORKTREE_NS: &str = "worktree";

/// Registration names mounted by the TypeScript `apply`. Ordering is the order the shell installs
/// user-visible surfaces; withdrawal runs in reverse.
pub const CLIENT_MOUNT_SEQUENCE: &[&str] = &[
    "conversation.session.panel.section",
    "conversation.session.panel.section.actions",
    "conversation.session.panel.environment.row",
    "conversation.session.panel.indicator",
    "sidebar.right.pane.tab",
    "sidebar.right.pane.tab.title",
    "conversation.hero.options",
    "conversation.input.dock",
    "shell.overlay",
    "sidebar.session.row.trailing",
    "sidebar.session.row.hover",
    "main",
    "forge.review.conversation",
    "sidebar.panellist",
    "sidebar.panellist.trailing",
    "plugins.row.config",
];

/// Whether the client entry has behavior to mount. Kept as a function so integration does not
/// mistake the descriptor for an already-installed registration.
pub fn apply_requires_mount() -> bool {
    true
}
