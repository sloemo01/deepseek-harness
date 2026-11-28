//! Native Rust implementation of `packages/client/ui-workspace` unit `u165c`:
//! `client/rows/WorkspaceBrowser.tsx` — the workspace/session browsing region
//! filling the sidebar shell's `sidebar.workspaces` hole.
//!
//! The unit is split into platform-neutral behavior and the GPUI surface:
//!
//! - [`watermark`]: per-group session-row watermark accounting (base/auto-max
//!   bounds, monotonic raises, overflow-button paging, motion key).
//! - [`search`]: wire-contract query sanitizing (UTF-16 code-unit cap with
//!   surrogate-pair safety) and the Host content-search state machine.
//! - [`drag`]: session/workspace drag state and the pure drop-resolution logic.
//! - [`ordering`]: ordering pipelines, workspace-tree nesting, reveal/expansion
//!   derivation, and the blank-pinning preservation effects.
//! - [`menu`]: the grouping/ordering/archived-filter view-options menu model.
//! - [`browser_state`]: query/expansion/reveal interaction state machine.
//! - [`view`]: the GPUI region (wide + rail chrome, tree/flat/search bodies,
//!   drag markers, skeleton rows, empty states).
//!
//! Integration notes: the workspace picker flow (`WorkspacePickFlow`) and the
//! workspace dialogs (`WorkspaceDialogs`) are composed by the integrator —
//! `u163a`'s picker covers the pick flow and `u163b` owns the dialogs. Row
//! hover actions and the session context menu are slot entries owned by other
//! units (`u163c`); this unit renders the rows themselves and emits plain
//! intents.

pub mod browser_state;
pub mod drag;
pub mod menu;
pub mod ordering;
pub mod search;
pub mod view;
pub mod watermark;

pub use browser_state::{BrowserChrome, ChromeEffects};
pub use drag::{
    DragOver, DragState, DropHalf, WorkspaceDragOver, WorkspaceDragState, WorkspaceDropResolution,
    normalize_half, resolve_workspace_drop, session_drag_order, workspace_group_half,
};
pub use menu::{
    ViewMenuPick, ViewMenuRow, archived_filter_menu_id, group_by_menu_id, interpret_menu_selection,
    order_by_menu_id, view_menu_rows,
};
pub use search::{
    RemoteSearchEffect, RemoteSearchState, RemoteSearchStatus, normalized_query,
    sanitize_search_query,
};
pub use view::{BrowserSnapshot, WorkspaceBrowser, WorkspaceBrowserEvent};
pub use watermark::{
    EXPAND_SLIDE_MS, SEARCH_DEBOUNCE_MS, SEARCH_QUERY_MAX_CODE_UNITS, SESSION_WATERMARK_AUTO_MAX,
    SESSION_WATERMARK_BASE, WatermarkLedger, WatermarkedRows, raise_watermarks, required_watermark,
    watermark_rows,
};
