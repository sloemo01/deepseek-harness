//! Migration unit `u140b`: standalone trajectory UI and live-result seams.
//!
//! This unit completes the fourth `packages/client/ui-trajectory` slice:
//! native GPUI presentations of `TrajectoryCell`, `TrajectoryGroupHeader`,
//! `TrajectoryToolbar`, `TrajectoryTurn`, and `TrajectoryTurnHeader`; exact
//! request-header/compaction definition state machines; the client live-result
//! watcher; the host live-result retention service; plugin composition facts;
//! and the `views.module.css` host geometry. Presentation-free ledger logic
//! already implemented by unit `u132a` is re-exported rather than duplicated.

pub mod components;
pub mod contract;
pub mod definitions;
pub mod host_results;
pub mod plugin;
pub mod style;
pub mod watcher;

pub use components::{
    BoolAction, TextAction, TrajectoryToolbarProps, TrajectoryToolbarView, UiAction,
    trajectory_bottom_clearance, trajectory_cell, trajectory_group_header, trajectory_ledger,
    trajectory_turn, trajectory_turn_header, trajectory_view_root,
};
pub use contract::{
    CompactionRequestView, ConversationLocationValue, ConversationPromptSnapshot,
    PositionedSystemPromptNode, RequestPromptChange, RequestPromptChangeKind,
    RequestPromptInspection, RequestStatus, TrajectoryContribution, TrajectoryConversationViewNode,
    TrajectoryPartialAssistant, TrajectoryRequestHeaderState, TrajectorySnapshot,
    empty_trajectory_snapshot, unresolved_location,
};
pub use definitions::{
    CompactionState, ConversationMatch, ConversationMatchRole, ConversationNodeContext,
    PositionedSystem, SessionEndState, SurfaceOp, SystemPromptState, TrajectoryDefinitionReader,
    TrajectoryEvent, TrajectorySystemMessageState, checkpoint_id, compaction_request_from_state,
    event_compaction_id, trajectory_compaction_build_view_node, trajectory_compaction_match,
    trajectory_compaction_start, trajectory_compaction_update, trajectory_node,
    trajectory_request_header_build_view_node, trajectory_request_header_match,
    trajectory_request_header_start, trajectory_request_header_update,
    trajectory_session_end_build_view_node, trajectory_session_end_match,
    trajectory_session_end_start, trajectory_system_message_build_view_node,
    trajectory_system_message_match, trajectory_system_message_start,
    trajectory_system_message_update,
};
pub use host_results::{
    LiveResultKey, LiveSessionHandle, SessionToolResults, SessionToolResultsConfig, ToolResultWatch,
};
pub use plugin::{
    CSS_MODULE_CLASSES_SHAPE, IMAGE_CHILD_SLOT, INJECT, SLOT_ID, SLOT_NAME, SLOT_ORDER,
    TSDOWN_ENTRY_TYPES, TSDOWN_HOST_PHASE, TrajectoryClientStores, TrajectorySnapshotSource,
    TrajectorySnapshotSources, dictionaries, unavailable_session_error, view_label,
};
pub use watcher::{
    LiveToolResultTransport, PublishToolResult, ReportWatchError, ToolResultSubscription,
    create_tool_result_watcher,
};

// Presentation-free behavior owned by the same source files and already
// implemented in the crate's first trajectory unit. Re-exporting keeps this
// lane's public behavior complete without forking its tested implementation.
pub use crate::units::u132a::code_program::{
    CodeProgram, ProgramLanguage, code_program, is_program_tool,
};
pub use crate::units::u132a::copy_codes::COMPACTION_INTERRUPTED_ERROR;
pub use crate::units::u132a::event_projection::{
    ContextProducerRole, ContextProducerView, DisplayFailure, KNOWN_FORMS, context_form,
    context_producer, display_failure, empty_assistant_block, is_token_delta, to_assistant_block,
    to_assistant_blocks,
};
pub use crate::units::u132a::preview::{
    MarkdownPlainTextMode, extract_markdown_plain_text, trajectory_preview_text,
};
pub use crate::units::u132a::search_index::TrajectorySearchIndex;
pub use crate::units::u132a::stores::{
    BoolPreferenceStore, DURATION_STORE_KEY, STRING_WRAPPING_STORE_KEY,
    create_trajectory_duration_store, create_trajectory_string_wrapping_store,
};
pub use crate::units::u132a::timeline::{
    TrajectoryTimeRange, TrajectoryTimelineMode, TrajectoryTimelineModel, TrajectoryTimelineSpan,
    TrajectoryTimelineTurnBoundary, derive_trajectory_timeline, format_timeline_offset,
    trajectory_timeline_focus_indexes,
};
pub use crate::units::u132a::types::{
    AssistantMetricDetail, SessionToolResultRequest, SessionToolResultValue, TrajectoryCellKind,
    TrajectoryCellProps, TrajectorySourceBlock, format_duration_millis, format_elapsed_seconds,
    trajectory_record_id,
};
pub use crate::units::u132a::virtual_rows::{
    CollapsedSummaryKind, TrajectoryVirtualRow, TrajectoryVirtualRowEntry,
    VirtualizableTrajectoryRecord, group_trajectory_virtual_rows, trajectory_virtual_record_key,
};
