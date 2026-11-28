//! Migration unit `u116c`: chat formatting, rail helpers, process scrolling,
//! conversation-node contracts, and turn-level node state machines.

pub mod chat_nodes;
pub mod common;
pub mod compaction;
pub mod framework;
pub mod group_tree_segments;
pub mod inbox;
pub mod process_activity;
pub mod process_scroll;
pub mod request_prompt;
pub mod retry;
pub mod token_format;
pub mod turn_error;
pub mod turn_max_tokens;
pub mod turn_navigation;
pub mod turn_process_presentation;
pub mod turn_rail;
pub mod turn_tail;
pub mod turn_trigger;

// `chat_nodes` is the pre-canonical renderer-internal model. It remains available
// to the sibling state machines that still migrate through it, but is deliberately
// not re-exported: public chat-node wire consumers use the canonical `u115a`/ui-core
// representation re-exported by `u126a::contracts`.
pub use common::*;
pub use compaction::*;
pub use framework::*;
pub use group_tree_segments::*;
pub use inbox::*;
pub use process_activity::*;
pub use process_scroll::*;
pub use request_prompt::*;
pub use retry::*;
pub use token_format::*;
pub use turn_error::*;
pub use turn_max_tokens::*;
pub use turn_navigation::*;
pub use turn_process_presentation::*;
pub use turn_rail::*;
pub use turn_tail::*;
pub use turn_trigger::*;
