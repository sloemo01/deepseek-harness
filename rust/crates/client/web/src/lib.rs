//! Rust migration crate for `packages/client/web`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod webclient;

#[cfg(all(not(target_arch = "wasm32"), feature = "native-boot"))]
pub mod units;
