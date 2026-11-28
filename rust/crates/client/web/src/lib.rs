//! Rust migration crate for `packages/client/web`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod composition;
pub mod slots;
pub mod units;

pub use composition::*;
pub use slots::*;
