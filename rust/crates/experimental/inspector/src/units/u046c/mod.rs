//! Migration unit `u046c`.
//!
//! Worker inspection repositories and the Host Runtime realm backend:
//!
//! - `worker/inspection/cordis-store.ts` and `worker/inspection/query-router.ts` are
//!   implemented in `u046b::cordis_store` / `u046b::query_router` — the worker store
//!   lane landed them together with the hub they consume. They are re-exported here
//!   so this unit's contract surface is complete; there is one owner of the logic.
//! - [`runtime`]: Host Runtime backend (`worker/realms/host/runtime.ts`) over the
//!   narrow native-inspector session facade.

pub mod runtime;

pub use runtime::*;

pub use crate::units::u046b::cordis_store::{
    CORDIS_TREE_TOPIC, CordisInspectionTreeRouted, CordisTreeObjectRoute,
    CordisTreeSourceSnapshotRouted, CordisTreeStore, CordisTreeStoreEvent, CordisTreeStoreOptions,
};
pub use crate::units::u046b::query_router::{
    CordisRuntimeTreeReader, InspectorQueryPeer, InspectorQueryPeerTransport, InspectorQueryRouter,
};
