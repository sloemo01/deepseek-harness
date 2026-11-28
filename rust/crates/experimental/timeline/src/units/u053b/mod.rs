//! Timeline shared domain model, validation, pure reducers, checkpoint format,
//! protocol vocabulary, and native client presentation owned by migration unit `u053b`.

pub mod checkpoint;
pub mod config;
pub mod controls;
pub mod error;
pub mod periods;
pub mod policy;
pub mod projection;
pub mod protocol;
pub mod receipts;
pub mod records;
pub mod tasks;
pub mod time;

pub use checkpoint::{CHECKPOINT_BYTES, Checkpoint, CheckpointData};
pub use config::Config;
pub use controls::{
    CONTROL_WAIT_MS, control_targets_overlap, latest_control, pending_control, reconcile_control,
};
pub use error::{TimelineError, TimelineResult};
pub use periods::{
    active_ranges, format_duration, format_period, merge_ranges, report_periods, report_ranges,
    saved_period, valid_report_periods,
};
pub use policy::{
    DEFAULT_REPORT_CADENCE, HISTORY_MS, Language, MAX_ANNOTATIONS, MINUTE_MS, OutputLanguage,
    PROMPT_LIMIT, ReportCadence, TIMELINE_CONFIG_ID, app_language, fixed_text,
    language_instruction, minute_at, output_language, task_language_instruction,
};
pub use projection::{
    TimelineCall, TimelineSessionEvent, TimelineState, apply_session_event, fold_record,
    fold_record_value,
};
pub use protocol::{TIMELINE_CHANNEL, TIMELINE_EDIT, TIMELINE_LOCALE, UserEdit, UserEditResult};
pub use receipts::task_receipt;
pub use records::*;
pub use tasks::{
    Measure, PROGRESS_STATES, PrioritizedTask, ProgressParts, measure_all, patch_tasks,
    priorities_of, prioritized_tasks, record_task_history,
};
pub mod schedule;
pub mod store;
pub mod time_scale;
