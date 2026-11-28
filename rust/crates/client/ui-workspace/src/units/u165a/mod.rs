//! Workspace locale dictionaries and browser-tree derivation (`u165a`).
//!
//! This unit owns the Rust counterpart of `client/locales.ts` and
//! `client/tree.ts`. The tree derivation is controller-independent and UI-neutral;
//! GPUI rows consume its immutable nodes from sibling unit `u165b`.

pub mod locales;
pub mod model;
pub mod tree;

pub use locales::{WorkspaceCopy, workspace_copy};
pub use model::*;
pub use tree::*;
