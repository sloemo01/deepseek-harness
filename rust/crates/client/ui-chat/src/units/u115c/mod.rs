//! `u115c` — Chat-owned conversation-node business logic.
//!
//! This unit ports durable event projection, command/manual-compaction folding,
//! input-message classification, recursive PTC tool-call pairing, and incremental
//! process grouping. UI toolkit code is deliberately absent: every result is a
//! platform-neutral value consumed by native render adapters.

pub mod command;
pub mod event_projection;
pub mod events;
pub mod message;
pub mod process_groups;
pub mod tool_call_tree;

pub use command::*;
pub use event_projection::*;
pub use events::*;
pub use message::*;
pub use process_groups::*;
pub use tool_call_tree::*;
