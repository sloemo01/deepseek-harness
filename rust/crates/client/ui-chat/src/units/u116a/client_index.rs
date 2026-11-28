//! Public browser/client type surface mirrored by `client/index.ts`.
//!
//! Runtime plugin composition (`apply`/`inject`) is owned by the shell integration
//! units; this module exposes the stable data contracts that Chat contributors and
//! native render adapters consume.

pub use crate::units::u115a::model::{
    AssistantBlock, AssistantChatData, AssistantMessageNode, AssistantProviderMetadataView,
    AssistantRequestConfig, AssistantTiming, ChatGroupTree, ChatNode, ChatNodeData, ChatVisibility,
    CommandNode, CompactionSummaryNode, ContentBlock, ConversationLocation,
    ManualCompactionChatData, ModelRetryNode, PartialAssistant, PreparingToolCall, RetryChatData,
    StartedToolCall, SteeringMessageNode, ToolArgs, ToolCallBlock, ToolChatData, ToolResultNode,
    TurnContext, TurnEndReason, TurnErrorNode, TurnMaxTokensNode, TurnProcessChatData, TurnStatus,
    TurnTailChatData, UnknownSurfaceNode, UserMessageNode, is_running_tool, is_settled_tool,
};
pub use crate::units::u115a::model::{
    ProcessActivity, ProcessActivityCount, ProcessActivitySummary, ProcessGroupData,
};
pub use crate::units::u115a::store::{ChatStoreState, TurnProcessViewEntry, turn_process_open};
pub use crate::units::u115b::snapshot::{
    ChatLocationNodeIndex, ChatNodeProcessSource, ChatNodeSource, ChatNodeStore, ChatSnapshot,
    ChatTurnNavigationIndex, ChatTurnProcessPresentation, ChatTurnProcessSpec,
    LegacyConversationSlice, RunningToolCall, StaticSnapshot, TurnNavigationItem,
    empty_chat_snapshot,
};
pub use crate::units::u115c::event_projection::{
    ContextProducerView, ContextRole, KnownContextForm,
};
pub use crate::units::u115c::message::ContextMessageNode;
pub use crate::units::u116a::chat_settings::TranscriptViewMode;
pub use crate::units::u116a::presentation_policy::ChatPresentationPolicy;
pub use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, TodoItem};

/// Public merge surface for Chat renderer payloads contributed by other plugins.
///
/// TypeScript uses declaration merging. Rust represents the shipped closed set
/// as [`ChatNodeData`]; out-of-tree plugin payloads travel through the
/// `Unknown` value variant until the integration generator adds typed variants.
pub type ChatNodeDataMap = ChatNodeData;
pub type PublicChatNodeDataMap = ChatNodeDataMap;

/// Conversation view node specialized for Chat renderers.
pub type ChatConversationViewNode = ChatNode;
/// Stable business Node kind string.
pub type ChatNodeKind = &'static str;
/// Final settled assistant payload; running/settled state lives in `AssistantChatData`.
pub type FinalAssistantChatData = AssistantChatData;
/// Categories a live Tool call can report; `context` is only a settled group category.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    dsh_prelude::serde::Serialize,
    dsh_prelude::serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RunningProcessActivity {
    Read,
    ReadImage,
    Search,
    Write,
    Edit,
    Commands,
    Code,
    WebSearch,
    WebFetch,
    Subagents,
    Plan,
    Questions,
    Tools,
}
