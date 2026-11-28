//! Migration unit `u160b`: schedule catalog interaction models and native GPUI
//! cards, pickers, menus, empty states, marks, and task-tab presentation.

pub mod artwork;
pub mod clear_ended;
pub mod create_card_model;
pub mod definition;
pub mod editor_store;
pub mod pickers;
pub mod recent_time_zones;
pub mod relative_clock;
pub mod rules;
pub mod schedule_turn;
pub mod task_tab;
pub mod turn_card;
pub mod vector;
pub mod views;

pub use artwork::{
    RecommendationGlyphKind, calendar_icon, empty_illustration, recommendation_glyph,
};
pub use clear_ended::{ClearEndedDependencies, ClearEndedOutcome, clear_ended};
pub use create_card_model::{
    SCHEDULE_CREATE_TOOL, ScheduleCreateCardModel, narrow_schedule_record, pending_title,
    schedule_create_card_model,
};
pub use definition::{
    SCHEDULE_TASK_ID, SCHEDULE_TASK_KIND, SCHEDULE_TASK_PRIORITY, SCHEDULE_TASK_TITLE_KEY,
    SidebarRightTabDefinition, schedule_task_definition, schedule_task_params,
};
pub use editor_store::{
    EditorAction, EditorDraft, EditorFailure, EditorState, EditorStore, TaskEditorDraft,
    TaskEditorTarget, reduce_editor_state,
};
pub use pickers::{
    ClockCursor, MonthView, PopoverPlacement, clock_base, clock_column_index, clock_columns,
    clock_horizontal, clock_vertical, clock_with_component, days_in_month, iso_of,
    month_grid_layout, month_view_of, padded, place_popover, render_clock_picker,
    render_date_picker, render_picker_popover, shift_month, shift_month_day,
};
pub use recent_time_zones::{
    RECENT_TIME_ZONE_LIMIT, RECENT_TIME_ZONE_STORAGE_KEY, RecentTimeZoneStorage,
    decode_recent_time_zones, defaults, load_recent_time_zones,
    load_recent_time_zones_from_storage, remember_time_zone, remember_time_zone_in_storage,
    serialize_recent_time_zones,
};
pub use relative_clock::{RELATIVE_CLOCK_PERIOD_MS, TIMER_LIMIT_MS, wake_delay_ms, wake_sample};
pub use rules::{
    NewSessionLimitLoader, NewSessionLimitState, TaskMenuEntry, ZoneMenuRow,
    load_new_session_limit, new_session_limit_text, render_new_session_limit,
    render_rule_select_row, zone_menu_catalog, zone_menu_entries,
};
pub use schedule_turn::{
    ScheduleCall, ScheduleTurnData, ScheduleTurnState, build_schedule_turn_location,
    schedule_tasks_for_closing, select_schedule_tasks,
};
pub use task_tab::{
    TaskDetailRetention, TaskTabBaseline, render_schedule_task_tab_body,
    render_schedule_task_tab_title, resolve_schedule_task_tab, schedule_task_tab_title,
    should_forget_recovered, should_write_navigation,
};
pub use turn_card::{render_created_task_nodes, render_schedule_turn_cards};
pub use views::{
    CatalogFeedbackStatus, DeleteToastSource, DeleteToastState, IdCallback,
    SESSION_HOVER_TASK_LIMIT, ScheduleCreateCardInput, TOAST_FADE_MS, TOAST_HOLD_MS, TextCallback,
    UiCallback, WEEKDAY_LABEL_KEYS, clamp_stepper_value, create_card_from_block, delete_toast_text,
    new_session_interval_label, new_session_interval_parts, reconciled_current_task,
    render_catalog_feedback, render_delete_toast, render_rule_stepper, render_rule_weekday_row,
    render_schedule_create_card, render_schedule_empty_illustration,
    render_schedule_recommendations, render_schedule_recommendations_for_width,
    render_session_schedule_hover, render_session_schedule_mark, stepper_input_value,
    task_manager_icon, turn_records_after_baseline,
};
