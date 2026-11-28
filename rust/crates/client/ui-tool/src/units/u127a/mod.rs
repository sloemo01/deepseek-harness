//! Native Rust implementation of the Tool-call presentation unit.
//!
//! This module owns the migration of `packages/client/ui-tool`'s pure row and
//! card derivations plus GPUI-native rendering adapters. Platform-neutral
//! parsing, formatting, localization parameterization, and validation live in
//! the model modules; GPUI composition lives in [`render`].

pub mod ask;
pub mod assembly;
pub mod cards;
pub mod details;
pub mod regexlite;
pub mod render;
pub mod row;
pub mod types;

pub use ask::*;
pub use assembly::*;
pub use cards::*;
pub use details::*;
pub use render::*;
pub use row::*;
pub use types::*;
