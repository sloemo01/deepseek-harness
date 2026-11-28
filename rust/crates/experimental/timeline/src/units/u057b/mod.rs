//! Native Timeline client components and user-action behavior.
//!
//! The modules in this unit are split by oracle file while sharing small platform-neutral
//! helpers for view state and progress presentation. GPUI code is confined to `Render`
//! adapters; serialization, control reconciliation, transfer validation, draft transitions,
//! and request orchestration are plain Rust and reusable by another native frontend.

pub mod actions;
pub mod annotations;
pub mod interfaces;
pub mod panel;
pub mod progress;
pub mod store;
pub mod task_actions;
pub mod task_card;
pub mod task_tree;
pub mod tree_transfer;

pub use actions::*;
pub use annotations::*;
pub use interfaces::*;
pub use panel::*;
pub use progress::*;
pub use store::*;
pub use task_actions::*;
pub use task_card::*;
pub use task_tree::*;
pub use tree_transfer::*;
