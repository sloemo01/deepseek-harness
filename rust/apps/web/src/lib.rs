//! Rust migration crate for `apps/web`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod backend;
pub mod units;
pub mod webhost;
