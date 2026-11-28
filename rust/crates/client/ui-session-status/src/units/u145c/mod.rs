//! Migration unit `u145c` for `packages/client/ui-session-status`.
//!
//! This unit owns the host-authoritative reading records, the ordered follow
//! stream, the browser-side projection of those records, and the unified
//! per-session status table.  The split mirrors the TypeScript package while
//! using GPUI/Rust ownership rules: no DOM, React, or hidden process-global
//! mutable state.  Remote transport and the session catalog are narrow traits
//! so the native adapter can connect them without depending on another
//! migration lane's unfinished internals.

pub mod controller;
pub mod feed;
pub mod model;
pub mod observable;
pub mod service;
pub mod status;
pub mod types;

pub use feed::SessionReadFollower;
pub use model::{SessionReadModel, SessionReadSnapshot};
pub use observable::{Observable, SnapshotStore, notify_listeners};
pub use service::{SessionStatusError, SessionStatusService};
pub use status::{SessionStatus, SessionStatusRow, SessionStatusSnapshot, UiSessionStatus};
pub use types::{
    SessionId, SessionReadAction, SessionReadFrame, SessionReadRecord, SessionReadState,
};

pub use controller::CoreSessionStatusConnector;

#[cfg(test)]
mod tests;
