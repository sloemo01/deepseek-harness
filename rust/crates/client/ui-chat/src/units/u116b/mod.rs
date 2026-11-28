//! `u116b` — Chat row chrome, context disclosures, reasoning, usage details,
//! turn-tail derivation, and flow ordering.
//!
//! The unit keeps behavior logic platform-neutral and isolates GPUI composition
//! in render functions. Assistant Markdown and compaction preview behavior are
//! compatibility re-exports from `u115a`, not independent implementations.
//! Slot-runtime registration and document-preview host wiring are represented
//! by explicit narrow seams because those shared runtime services belong to
//! other migration units.

pub mod assistant;
pub mod chrome;
pub mod compaction;
pub mod context_injection;
pub mod controls;
pub mod flow;
pub mod message_actions;
pub mod process_group;
pub mod reasoning;
pub mod registry;
pub mod turn_tail;
pub mod usage;

pub use assistant::*;
pub use chrome::*;
pub use compaction::*;
pub use context_injection::*;
pub use flow::*;
pub use message_actions::*;
pub use process_group::*;
pub use reasoning::*;
pub use registry::*;
pub use turn_tail::*;
pub use usage::*;
