//! Conversation skeleton, context meter, hero chrome, and width-axis port.

pub mod content;
pub mod context_meter;
pub mod hero;
pub mod session;
pub mod styles;
pub mod width;

pub use content::{
    ComposerBlock, ComposerChainInput, ComposerDisposition, ComposerDispositionInput,
    ConversationContentState, ConversationVariant, PendingInteraction,
    PublishedConversationMeasurements, WorkspaceRegistryPhase, WorkspaceSelectionEffect,
    WorkspaceSelectionState, composer_chain_input, composer_disposition,
    resolve_composer_disposition, width_controls_seat_present, workspace_selection_state,
};
pub use context_meter::{
    ContextBreakdown, ContextBreakdownColor, ContextMeterDispatch, ContextMeterGesture,
    ContextMeterSegment, ContextMeterState, ContextOccupancy, ContextPressureProjection,
    context_occupancy, format_tokens, render_context_meter,
};
pub use hero::{
    HeroGesture, render_composer_seat, render_conversation_scroll_body, render_hero_shell,
    render_hero_workspace_row, render_workspace_chip,
};
pub use session::{
    Breadcrumb, ConversationSessionGesture, ConversationSessionHeaderState, DEFAULT_VIEW_ID,
    DEFAULT_WORKSPACE_DIRECTORY, FIXED_VIEW_ID, SessionListState, SessionSummary,
    TRAJECTORY_VIEW_ID, ViewActionEntry, ViewTab, WorkspaceChipResolutionInput, WorkspaceSummary,
    derive_ancestry, equal_breadcrumbs, label_needs_tooltip, render_conversation_session_header,
    resolve_active_view, resolve_workspace_chip_title, resolve_workspace_chip_title_for_language,
    split_visible_views, view_action_entries, visible_view_limit, workspace_display_title,
    workspace_label, workspace_title_of,
};
pub use width::{
    CONTENT_EDGE_BUDGET, CONTENT_MIN, ConversationPhase, ConversationWidthControls,
    FALLBACK_WHEEL_LINE_PX, MemoryWidthPreferenceStorage, PublishedWidths, WIDTH_PREF_KEY,
    WidthDrag, WidthGesture, WidthGestureDispatch, WidthHandleMetrics, WidthHandleSide,
    WidthPreferenceStorage, WidthWheelDeltaMode, publish_widths, read_width_preference,
    render_width_handles, resolve_content_width, wheel_delta_y, width_handle_metrics,
    width_per_pixel,
};
