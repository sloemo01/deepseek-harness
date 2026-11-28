//! Fetch-once cache of Host-served records keyed by their authenticated URL,
//! ported from `client/host-read-store.ts`.
//!
//! The oracle publishes through the client snapshot-store engine with an
//! abort-controller generation per connection. The native port in the sibling
//! unit replaces `fetch` with the narrow [`HostTransport`] seam and the abort
//! pair with a monotonic generation: one read per URL while a state stands,
//! cleared on connection replacement, cancelled on disposal, and each store
//! decides what a response means through its decode match. That port is
//! behaviorally exact for every consumer in this scope, so this module
//! re-exports it as the unit boundary instead of forking a competing copy.

pub use crate::units::u167a::host::{HostResponse, HostTransport, ReadStore, TransportError};
