//! Native port of conversation composer editor adapters, skeleton chrome,
//! settings rows, and user-text presentation owned by migration unit `u125b`.

pub mod chip_selection;
pub mod chips;
pub mod draft_editor;
pub mod editor_model;
pub mod enter_behavior;
pub mod skeleton_model;
pub mod skeleton_view;
pub mod todo_panel;
pub mod user_text_rules;
pub mod user_text_view;

pub use chip_selection::{
    ChipSelectionSurface, CommandChipSelection, PASSIVE_KEYS, ReferenceActivation,
    ReferenceActivationNode, ReferenceClick, deletion_direction, is_passive_key,
    reference_activation,
};
pub use chips::{
    CommandChipProps, DecoratorChip, REFERENCE_CHIP_PRESENTATION, ReferenceChipPresentation,
    ReferenceChipProps, command_chip, decorator_portals, reference_chip,
};
pub use draft_editor::{
    ComposerBindingEffect, ComposerContentEditableBinding, DraftEditorPresentation,
    WorkspaceTriggerState, composer_content_editable_state, draft_editor,
    draft_editor_bound_editor, workspace_trigger_state,
};
pub use editor_model::{
    ATOMIC_CHAR, BLOCK_KEY, CommandChipNodeData, ComposerLayout, ComposerLeaf, ComposerSegment,
    ComposerSegmentKind, DetectSelection, EditorProjection, NativeComposerDocument, NodeKey,
    ROOT_KEY, ReferenceChipNodeData, ResolvedPoint, detect_offset_of_point,
    replace_detect_span_with_nodes, replace_detect_span_with_text, resolve_point,
    select_detect_span, select_span_points,
};
pub use enter_behavior::{
    EnterBehaviorPreference, EnterBehaviorRow, MemoryEnterBehaviorPreference,
};
pub use skeleton_model::{
    BrowserIdentity, ControlRowMeasurement, ControlRowObserver, ConversationPhase,
    ConversationPhaseFacts, MainPanelPhase, MainPanelPhaseInput, SessionOpenState,
    SessionPhaseFacts, StateDotState, TodoItem, TodoItemStatus, ViewTab, assert_never,
    control_row_needs_compact, conversation_header_blank, conversation_phase, is_safari_browser,
    main_panel_phase, observe_control_row, progress_label, repair_safari_textarea_layout,
    resolve_active_view, safari_textarea_repair_plan, status_dot_state,
};
pub use skeleton_view::{
    ConversationHeaderInput, DraftPersistenceGuard, conversation_header, conversation_main_panel,
    conversation_panel, conversation_root, default_conversation_views,
};
pub use todo_panel::{
    TODO_DOCK_REGISTRATION, TodoDock, TodoPanel, status_label, todo_panel_present,
};
pub use user_text_rules::{collapse_whitespace_rule, session_reference_rule, trim_whitespace_rule};
pub use user_text_view::{
    UserTextEvaluation, UserTextNodeOwner, UserTextNodeRenderer, UserTextPresenter,
    plain_user_text, session_reference, user_text,
};
