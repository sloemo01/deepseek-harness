//! CLI-account connector service primitives.
//!
//! This unit ports `packages/connector/cli-account` across focused modules:
//! context text/registration, localized presenter text, bounded command execution,
//! and the single-operation account runtime. The narrow facade traits in
//! `context` and `executor` are the integration seams for the system-prompt and
//! subprocess lanes.

pub mod context;
pub mod executor;
pub mod runtime;
pub mod service;
pub mod text;
pub mod types;

pub use context::*;
pub use executor::*;
pub use runtime::*;
pub use service::*;
pub use text::*;
pub use types::*;
