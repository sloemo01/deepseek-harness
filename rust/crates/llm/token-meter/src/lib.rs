//! Rust migration crate for `packages/llm/token-meter`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod breakdown_projection;
pub mod estimate;
pub mod pressure_projection;
mod replay_tests;
pub mod surface_projection;
pub mod units;
pub mod usage_projection;
