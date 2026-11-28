//! `u120d` — Chat conversation-node lifecycle projections.
//!
//! This unit owns the native, UI-toolkit-independent business state machines
//! for Assistant steps, root/nested Tool calls, and Turn process disclosure.
//! GPUI renderers consume the typed nodes and data produced here; no browser or
//! TypeScript runtime participates in the projection.

pub mod assistant;
pub mod events;
pub mod tool;
pub mod turn_process;

pub use assistant::{
    AssistantChatData, AssistantMessageNode, AssistantProjection, AssistantState, AssistantStatus,
    AssistantTiming,
};
pub use events::{
    AssistantBlock, CHAT_SYNTHETIC_SEQ_OFFSETS, ChatGroupTree, ChatNode, ChatNodeData,
    ChatSyntheticSeqOffsets, ChatVisibility, ConversationEvent, ConversationLocation,
    ConversationLocationData, ConversationLocationDataStore, ConversationMatch,
    ConversationMatchResult, ConversationMatchRole, ConversationNodeContext,
    ConversationNodeRegistration, ConversationNodeRegistry, ConversationPublication,
    LocationStatus, LocationValue, StepLocation, StreamChunk, TurnLocation, chat_node,
    context_location, empty_assistant_block, is_token_delta, json_id, to_assistant_block,
    to_assistant_blocks,
};
pub use tool::{
    DispatchData, PreparingToolCall, StartedToolCall, ToolCallBlock, ToolCallHead, ToolCallSummary,
    ToolChatData, ToolError, ToolResultNode, ToolState,
};
pub use turn_process::{
    ProcessEvidence, ProcessEvidenceState, TurnProcessChatData, TurnProcessSpec, TurnProcessState,
};

#[cfg(test)]
mod tests;
