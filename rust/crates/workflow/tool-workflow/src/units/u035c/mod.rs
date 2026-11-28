//! Rust port of `packages/workflow/tool-workflow` (unit `u035c`).
//!
//! The model-facing workflow tool owns the exact schema, prompt guidance,
//! foreground/background run lifecycle, durable Session run records, and
//! observer-only job progress mirroring. Engine, job-registry, Session, and
//! Cordis registry implementations remain cross-lane; this unit exposes narrow
//! facades carrying the complete tool-owned behavior until integration wires
//! those services together.

pub mod contracts;
pub mod plugin;
pub mod record;
pub mod runtime;
pub mod types;

pub use contracts::*;
pub use plugin::*;
pub use record::*;
pub use runtime::*;
pub use types::*;

#[cfg(test)]
mod tests;
