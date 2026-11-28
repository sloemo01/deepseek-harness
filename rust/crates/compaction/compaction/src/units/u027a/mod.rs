//! Migration unit `u027a`: backend-independent compaction contracts.
//!
//! This crate corresponds to `packages/compaction/compaction`: it owns the
//! compaction transaction identity, checkpoint source marker, durable
//! `compaction/*` payload vocabulary, service contracts, and the tool-pairing
//! surface-cut algorithm. Backend policy and summarization live in sibling
//! crates.

mod brand;
mod checkpoint;
mod service;
mod tool_pairing;
mod types;

pub use brand::{CommandId, CompactionId};
pub use checkpoint::{
    CompactionCheckpointSource, compact_checkpoint_source, is_compact_checkpoint_source,
};
pub use service::{
    AgentRoutingOptions, CancellationSignal, CompactionAgentContext, CompactionEngine,
    ManualCompactAgentContext, ManualCompactionError, ManualCompactionErrorCode,
};
pub use tool_pairing::{
    CompactionSessionSurface, ToolPairingBalance, ToolPairingError, tool_pairing_balanced_after,
    tool_pairing_balanced_before,
};
pub use types::{
    CompactionEnd, CompactionPrune, CompactionResult, CompactionStart, CompactionSummary,
    CompactionTrigger, ShadowedRange,
};
