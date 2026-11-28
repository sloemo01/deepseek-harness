//! Rust migration crate for `packages/api/remotes`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod cordis_host_events;
pub mod units;

pub use cordis_host_events::CordisHostEventRegistry;
