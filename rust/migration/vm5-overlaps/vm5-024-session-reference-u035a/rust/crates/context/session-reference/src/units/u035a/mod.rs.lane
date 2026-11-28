//! Rust implementation of `packages/context/session-reference` (unit `u035a`).
//!
//! The unit implements canonical session URIs and mention normalization,
//! current-surface projection, exact byte-bounded retention, tag-safe prompt
//! serialization, full-transcript spill outcomes, candidate discovery, and
//! immutable referenced-session message preparation. Cordis composition is
//! represented by narrow ports in `resolver` because those service lanes are
//! outside this unit's ownership boundary.

pub mod config;
mod fuzzysort;
pub mod projection;
pub mod resolver;
pub mod search;
pub mod serialization;
pub mod spill;
pub mod types;
mod unicode_normalization;
pub mod uri;

pub use config::*;
pub use projection::*;
pub use resolver::*;
pub use search::{SearchKeys, TextSearchIndex};
pub use serialization::*;
pub use spill::*;
pub use types::*;
pub use uri::*;

#[cfg(test)]
mod tests;
