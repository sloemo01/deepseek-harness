//! Migration unit `u149a`: interactive timing pickers, manual task editor,
//! delivery history, Session catalog action, and the task-manager list.
//!
//! Pure state and formatting live ahead of the GPUI render adapters so the
//! future browser UI can reuse the behavior. Cross-lane transport objects are
//! intentionally narrow in [`wire`]: once the schedule API lane lands its
//! canonical client, integration can type-alias these wire structs without
//! changing component behavior.

pub mod catalog_action;
pub mod clock_picker;
pub mod date_picker;
pub mod delivery_history;
pub mod task_editor;
pub mod task_manager;
pub mod task_menu;
pub mod wire;

pub use catalog_action::{
    CatalogGesture, CatalogReadStatus, CatalogTriggerAction, catalog_next_run, catalog_row_overdue,
    catalog_trigger_action, render_catalog_menu, render_catalog_trigger, trigger_label,
    trigger_visible,
};
pub use clock_picker::{
    ClockCursor, ClockKeyOutcome, ClockPickerGesture, clock_base, clock_option_key, column_index,
    padded, picked_clock, render_clock_panel,
};
pub use date_picker::{
    DateKeyOutcome, DatePickerGesture, MonthView, date_cell_key, day_step, days_in, iso_of,
    iso_parts, month_title, pad, render_date_panel, shift_month, view_of,
};
pub use delivery_history::{
    DeliveryFailure, DeliveryHistoryEffect, DeliveryHistoryEvent, DeliveryHistoryGesture,
    DeliveryHistoryReducer, DeliveryHistoryResult, DeliveryHistorySnapshot,
    render_delivery_history,
};
pub use task_editor::{
    DEFAULT_WORKSPACE_DIRECTORY, DraftTargetKind, ProjectChoice, ProjectChoices, TaskDraftIssue,
    TaskEditorDraft, TaskEditorGesture, WorkspaceChoiceInput, apply_clock_pick, apply_date_pick,
    change_frequency, change_target, draft_target, new_task_draft, project_choices,
    reapply_task_draft, render_task_editor_fields, task_draft, task_draft_issue, task_draft_patch,
    toggle_weekday, workspace_display_title,
};
pub use task_menu::catalog_menu;

pub use task_manager::{
    ClearEndedEffect, ClearEndedEvent, ClearEndedState, StatusFilter, TaskManagerDispatch,
    TaskManagerGesture, TaskSearchIndex, empty_title, ended_count, render_task_manager_list,
    show_recommendations, task_name,
};
pub use wire::{
    RemoteResult, ScheduleCreateRequest, ScheduleDeliveryHistoryMiss,
    ScheduleDeliveryHistoryMissCode, ScheduleDeliveryHistoryRequest, SchedulePatch,
    ScheduleTargetRequest,
};
