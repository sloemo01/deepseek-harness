//! Migration unit `u001` for `packages/api/gateway`.
//!
//! This unit implements the Gateway wire protocol, resource projection,
//! cancellation primitives, bounded stream queues, reconnect supervision, and
//! dynamic dispatch facades. Integration contracts that belong to Cordis/Typert
//! owners are documented in `README.md`.

pub mod access;
pub mod client_events;
pub mod client_journal;
pub mod client_remote;
pub mod client_stream;
pub mod error;
pub mod gateway;
pub mod host_api;
pub mod host_events;
pub mod protocol;
pub mod remote_stream;
pub mod snapshot_stream;
pub mod stream_server;
pub mod types;
pub mod uplink;
