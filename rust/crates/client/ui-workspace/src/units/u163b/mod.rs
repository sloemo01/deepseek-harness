//! Native Rust implementation of `packages/client/ui-workspace` unit `u163b`:
//! the contract types (`contract/slots.ts`, `contract/toast.ts`), the exact
//! row/browser stylesheet semantics (`Rows.module.css`,
//! `WorkspaceBrowser.module.css`), and the Workspace rename/delete dialogs
//! (`rows/WorkspaceDialogs.tsx`).

pub mod contract;
pub mod dialogs;
pub mod styles;

pub use contract::*;
pub use dialogs::{
    WorkspaceDeleteDialog, WorkspaceDialogEvent, WorkspaceDialogsEntity, WorkspaceDialogsView,
    WorkspaceRenameDialog,
};
