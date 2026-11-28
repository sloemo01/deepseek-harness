//! Native client presentation and interaction logic for Timeline detail surfaces,
//! progress bars, compact Markdown, minute clocks, navigation, and session-scoped stores.
//!
//! This unit owns the client modules listed in migration bundle u074b. Cross-lane
//! panel/action surfaces are represented by narrow injected callbacks in `details` and
//! `task_dock` rather than by edits to other owners.

pub mod clock;
pub mod datetime;
pub mod detail_header;
pub mod details;
pub mod locales;
pub mod markdown;
pub mod navigation;
pub mod progress;
pub mod report_details;
pub mod status;
pub mod store;
pub mod task_dock;
pub mod task_history;
pub mod timeline_icon;

pub use clock::start_minute_clock;
pub use datetime::{iso_timestamp, local_datetime};
pub use detail_header::{DetailBackAction, render_detail_header};
pub use details::{DetailsSlots, is_group_task, render_details, render_task_details};
pub use locales::{TimelineCopy, dictionary, interpolate, lookup};
pub use markdown::{MarkdownControls, MarkdownLabels, markdown_plain_text, render_markdown};
pub use navigation::DetailTarget;
pub use progress::{
    ProgressInteraction, ProgressModel, ProgressPrecision, ProgressState, breakdown, describe_part,
    format_progress, format_weight, progress_aria_value_text, progress_model, render_progress,
    tooltip_lines,
};
pub use report_details::{
    ReportDetailSlots, render_report_details, report_level_color, report_meta_parts,
};
pub use status::{StatusTone, status_tone};
pub use store::{
    AnnotationDraft, AnnotationDraftPatch, DetailStackEntry, DetailStacks, PeriodUnit,
    ScheduleLevel, SettingsState, SettingsStatePatch, TimelineTab, ViewState, ViewStatePatch,
    create_settings_store, create_view_store, empty_draft,
};
pub use task_dock::{
    RemoveTreeAction, TaskDockModel, ToggleTreeAction, render_task_dock, task_dock_model,
    task_dock_toggle,
};
pub use task_history::{
    TaskHistoryRow, render_task_history, revision_progress_text, task_history_rows,
};
pub use timeline_icon::{paint_timeline_icon, render_timeline_icon};

pub use crate::units::u053b::time_scale::{TimeScale, scale_at, zoom_for};
