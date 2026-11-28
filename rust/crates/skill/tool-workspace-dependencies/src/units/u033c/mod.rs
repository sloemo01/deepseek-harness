//! Rust port of `packages/skill/tool-workspace-dependencies` (unit `u033c`).
//!
//! Model-facing query for a bundled Python, Node.js, and pnpm payload, in
//! place or installed under the Harness home. The Cordis tool registry and
//! plugin lifecycle are cross-lane; this unit implements the complete payload
//! and tool contract — exact validation, installation state machine, error
//! codes, model-visible copy, output schema, and preparation caching — behind
//! narrow facades.

pub mod error;
mod runtime;
#[cfg(test)]
mod tests;
mod tool;

pub use error::*;
pub use runtime::*;
pub use tool::*;
