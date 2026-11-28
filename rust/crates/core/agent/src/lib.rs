//! Rust migration crate for `packages/core/agent`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod units;

mod cancellation;
pub mod live;

pub use cancellation::{CancelCause, CancelSource, Cancellation};
pub use live::{
    Agent, AgentError, AgentLifecycleEdge, InboxNotification, InboxState, InboxTarget,
    LiveAgentRegistry, UserMessage, fold_inbox_events,
};
