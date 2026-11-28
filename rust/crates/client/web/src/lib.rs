//! Rust migration crate for `packages/client/web`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod boot_adapter;
#[cfg(target_arch = "wasm32")]
pub mod browser_app;
pub mod chat_composition;
pub mod composition;
pub mod manifest;
pub mod navigation;
pub mod renderer;
pub mod shell_manifest;
pub mod slots;
pub mod static_shell;
pub mod units;
pub mod webclient;

pub use boot_adapter::*;
pub use chat_composition::*;
pub use composition::*;
pub use manifest::*;
pub use renderer::*;
pub use shell_manifest::*;
pub use slots::*;
