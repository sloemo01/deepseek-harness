//! Rust migration crate for `packages/subprocess/subprocess-local`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod units;

mod local;
pub use local::LocalExecutionProvider;
