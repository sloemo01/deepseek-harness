//! Rust migration crate for `packages/client/connection`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod http_rpc;
pub mod units;

pub use http_rpc::{HttpUnaryRpc, UnaryRpcError};
