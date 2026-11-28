//! Migration unit `u005a` for `packages/api/workspace-controller`.
//!
//! Implements the Workspace wire vocabulary and the client-side projection
//! model, including mutation echo ordering, stream/unary race resolution,
//! removal resurrection protection, and archive/pin supersession. Host command
//! and feed facades are implemented in `service`/`feed`.

pub mod model;
pub mod service;
pub mod types;

pub use model::{
    CancellationToken, ClientWorkspaceModel, WorkspaceFollowSink, WorkspaceListPhase,
    WorkspaceLoadState, WorkspaceRemote, WorkspaceSnapshot, insert_id_before,
};
pub use service::*;
pub use tokio_util::sync::CancellationToken;
pub use types::*;
