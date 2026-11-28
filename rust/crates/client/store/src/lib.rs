//! Rust migration crate for `packages/client/store`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.
//!
//! [`cell`] is the crate-owned single-threaded single-cell primitive for
//! UI-thread feature state that cannot satisfy the canonical engine's
//! `Serialize + Send + Sync` bounds; it is documented at its module.

pub mod cell;
pub mod units;
