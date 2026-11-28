//! Migration unit `u058d`: the LiveShare host's durable fork registry, Relay authority reads,
//! tunnel worker process supervision, and the share-viewer remote access policy.
//!
//! Oracle files:
//! - `packages/experimental/liveshare/src/host/fork-registry.ts` → [`fork_registry`]
//! - `packages/experimental/liveshare/src/host/relay-authority.ts` → [`relay_authority`]
//! - `packages/experimental/liveshare/src/host/tunnel-worker.ts` → [`tunnel_worker`]
//! - `packages/experimental/liveshare/src/host/viewer-access-policy.ts` → [`viewer_access_policy`]
//!
//! Record, share-state, and wire types are shared with `u049d` and the protocol crate so durable
//! documents and wire frames stay byte-compatible across units; this unit owns the oracle's exact
//! batching, withdrawal, fencing, supervision, and policy semantics.

pub mod fork_registry;
pub mod relay_authority;
pub mod tunnel_worker;
pub mod viewer_access_policy;

pub use fork_registry::*;
pub use relay_authority::*;
pub use tunnel_worker::*;
pub use viewer_access_policy::*;
