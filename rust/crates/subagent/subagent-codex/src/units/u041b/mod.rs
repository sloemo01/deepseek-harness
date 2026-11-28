//! Rust implementation of the Codex out-of-process subagent provider.
//!
//! The process and registry seams are narrow local facades because their
//! cross-lane Rust service definitions are still migration placeholders; the
//! Codex-owned protocol, validation, failure vocabulary, diagnostics, and
//! lifecycle semantics are implemented exactly in this unit.

mod provider;
mod run;
mod types;
mod wire;

pub use provider::*;
pub use run::*;
pub use types::*;
pub use wire::*;
