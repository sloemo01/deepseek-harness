//! Migration unit `u085c`: native LLM runtime service.
//!
//! Ports `index.ts` adapter registration, configurable-provider topology,
//! discovery, exact-route validation, call preparation, content projection,
//! replay stripping, stream interception, and terminal failure normalization.
//! `content.rs` is a scoped compatibility port of the cross-lane projection
//! helpers consumed by that oracle until integration owns a single canonical
//! content module.

pub mod content;
pub mod error;
pub mod runtime;

pub use content::*;
pub use error::*;
pub use runtime::*;
