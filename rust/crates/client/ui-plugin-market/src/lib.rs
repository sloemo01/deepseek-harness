//! Rust migration crate for `packages/client/ui-plugin-market`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod host_remote;
pub mod units;

pub use host_remote::HostPluginMarketRemote;
