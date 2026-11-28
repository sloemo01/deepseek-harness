//! Migration unit `u123a` for `packages/client/ui-session`.
//!
//! Native object-layer adapter for session-scoped UI state. It implements the
//! externally visible semantics of the browser adapter: stable scope bindings,
//! declaration-checked standard-source contributions, main-view retention
//! projection, idempotent pending-interaction publication, deterministic
//! cross-domain precedence, duplicate-key failure, and release-time delegation.
//! Concrete session-controller and Cordis types remain behind narrow Rust
//! facades because those are owned by other migration lanes.

pub mod binding;
pub mod controller;
pub mod observable;
pub mod pending;
pub mod service;

pub use controller::{
    ControllerUiSession, current_ui_session_list_rows, ui_session_binding, ui_session_list_rows,
};
pub use binding::{
    KeyedStandardSource, SessionBinding, SessionSourceContribution, SessionSourceDescriptor,
    StandardSourceBinding, render_session_area,
};
pub use observable::{Listeners, Observable, SnapshotStore};
pub use pending::{
    PendingInteraction, PendingInteractionDelegate, PendingInteractionDomain,
    PendingInteractionPublisher, PendingInteractionSnapshot,
};
pub use service::{SessionListRow, UiSession, UiSessionError};
