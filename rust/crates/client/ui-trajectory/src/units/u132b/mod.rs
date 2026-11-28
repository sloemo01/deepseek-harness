//! Migration unit `u132b`: trajectory layout and assistant/input definitions.
//!
//! This unit owns the native port of `layout.ts`,
//! `trajectory-assistant-definition.ts`, and
//! `trajectory-message-definitions.ts`. The actual ledger fold is shared with
//! the already landed ledger engine through the explicit adapter in
//! [`layout`]; the conversation assembler dependency is represented by the
//! narrow documented facade in [`contract`] until its owning lane lands.

pub mod assistant_definition;
pub mod contract;
pub mod event_stream;
pub mod layout;
pub mod message_definitions;

pub use assistant_definition::{
    AssistantState, DefinitionStartError, RetryValue, TrajectoryAssistantDefinition,
    TrajectoryTurnEndDefinition, TurnEndState, assistant_request, block_is_visible, compact_blocks,
    count_visible_blocks, fallback_state, final_node, has_interruption_evidence, initial_state,
    register_trajectory_assistant_definition, settle_message, settle_timing, update_chunk,
};
pub use contract::{
    AssistantMessageNode, AssistantProviderMetadataView, AssistantRequestConfig,
    AssistantRequestView, AssistantTiming, CompactionRequestView, CompactionSummaryNode,
    ContextMessageNode, ConversationLocation, ConversationMatch, ConversationMatchResult,
    ConversationMatchRole, ConversationNode, ConversationNodeContext, ConversationPromptSnapshot,
    ConversationPublication, LocationBoundary, LocationStatus, RequestPromptChange,
    RequestPromptChangeKind, RequestStatus, RequestView, RequestViewBase, RunningToolCall,
    SessionEvent, StepLocation, SystemPromptNode, ToolCallBlock, ToolCallPhase, ToolCallRef,
    ToolError, ToolResultNode, ToolSchema, TrajectoryContribution, TrajectoryConversationViewNode,
    TrajectoryDefinitionRegistrar, TrajectoryEventDefinitionFace, TrajectoryPartialAssistant,
    TrajectoryPartialTiming, TrajectoryRequestHeaderState, TrajectorySnapshot,
    TrajectoryViewDefinitionFace, TurnLocation, UnknownSurfaceNode, UserMessageNode,
    empty_trajectory_snapshot, trajectory_node,
};
pub use event_stream::{
    StreamChunk, UsageValue, assistant_stream_first_token_time, stream_chunk_from_json,
};
pub use layout::{
    TrajectoryLayoutInput, append_trajectory_partial_layout, derive_trajectory_layout,
    derive_trajectory_layout_from_snapshot, narrow_layout_input,
};
pub use message_definitions::{
    InboxIdentity, InboxSplice, InboxState, MessageDefinitionStartError, MessageNode, PendingState,
    TrajectoryInboxDefinition, TrajectoryMessageDefinition, apply_splice, materialize_pending,
    register_trajectory_message_definitions, without_inserted,
};

#[cfg(test)]
mod tests;
