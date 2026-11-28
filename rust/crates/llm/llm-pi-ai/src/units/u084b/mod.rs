//! Migration unit `u084b` for `packages/llm/llm-pi-ai`.
//!
//! Owns configuration validation, request-context conversion, endpoint model
//! discovery, image-request budgets, login translation, and plugin-level pure
//! registration/directory facts. Cordis, installed catalog, adapter, auth, and
//! attachment-service composition are integration seams supplied by their
//! owning crates.

pub mod config;
pub mod context;
pub mod discovery;
pub mod image_policy;
pub mod index;
pub mod login;

pub use config::*;
pub use context::*;
pub use discovery::*;
pub use image_policy::*;
pub use index::*;
pub use login::*;
