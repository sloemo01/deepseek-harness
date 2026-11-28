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

pub use checkpoint::{Checkpoint, CheckpointData, CHECKPOINT_BYTES};
pub use config::Config;
pub use controls::{control_targets_overlap, latest_control, pending_control, reconcile_control, CONTROL_WAIT_MS};
pub use error::{TimelineError, TimelineResult};
pub use periods::{active_ranges, format_duration, format_period, merge_ranges, report_periods, report_ranges, saved_period, valid_report_periods};
pub use policy::{app_language, fixed_text, language_instruction, minute_at, output_language, task_language_instruction, Language, OutputLanguage, ReportCadence, DEFAULT_REPORT_CADENCE, HISTORY_MS, MAX_ANNOTATIONS, MINUTE_MS, PROMPT_LIMIT, TIMELINE_CONFIG_ID};
pub use projection::{apply_session_event, fold_record, fold_record_value, TimelineCall, TimelineSessionEvent, TimelineState};
pub use protocol::{UserEdit, UserEditResult, TIMELINE_CHANNEL, TIMELINE_EDIT, TIMELINE_LOCALE};
pub use receipts::task_receipt;
pub use records::*;
pub use tasks::{measure_all, patch_tasks, prioritized_tasks, priorities_of, record_task_history, Measure, ProgressParts, PrioritizedTask, PROGRESS_STATES};
