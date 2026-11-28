//! Rust migration crate for `packages/client/ui-chat`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod browser;
pub mod leptos;
pub mod units;
