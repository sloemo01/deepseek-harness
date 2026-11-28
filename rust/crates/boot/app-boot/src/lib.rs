//! Rust migration crate for `packages/boot/app-boot`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub use dsh_cordis::js_bridge;

pub mod legacy_resolver;
pub mod units;

pub use legacy_resolver::WorkspaceLegacyResolver;
