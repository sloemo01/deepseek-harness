//! Rust migration crate for `packages/terminal/terminal`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod units;

mod backend;
mod scrollback;
pub use backend::*;
pub use scrollback::*;
