//! Timeline durable records, task-tree semantics, checkpoint transfer, live
//! configuration, projection folding, and system-prompt guidance owned by unit `u057a`.
//!
//! This unit is intentionally platform-neutral. Cordis, Session-projection, and tool
//! registry integration enter through the narrow facades in `guidance`; the pure model
//! logic is reusable by the native GPUI host and a future browser UI.

pub mod checkpoint;
pub mod config;
pub mod controls;
pub mod error;
pub mod guidance;
pub mod periods;
pub mod policy;
pub mod projection;
pub mod records;
pub mod tasks;
pub mod time;

pub use checkpoint::{CHECKPOINT_BYTES, Checkpoint, CheckpointData};
pub use config::{Config, ConfigInput, LiveConfig, PluginConfig, Volatile, live_config, volatile};
pub use error::{TimelineError, TimelineResult};
pub use guidance::{
    CONTEXT_ITEM_LIMIT, CONTEXT_NOTE_LIMIT, GuidanceAgentInfo, GuidanceController, GuidanceStorage,
    INSTRUCTIONS, TodoGuardInput, TodoGuardOutcome, TodoMaskReconciliation, WORKER_INSTRUCTIONS,
    install_guidance, planning_section_text, timeline_turn_context, todo_guard_decision,
};
pub use projection::{
    SessionProjectionRegistry, TIMELINE_PROJECTION_KEY, TIMELINE_STATE_VERSION, TimelineCall,
    TimelineProjection, TimelineReader, TimelineSessionEvent, TimelineSessionHeader, TimelineState,
    apply_session_event, create_projection, fold_record, fold_record_data, fold_record_value,
    register_projection,
};
pub use records::*;
pub use tasks::{
    Measure, PROGRESS_STATES, PrioritizedTask, ProgressParts, measure_all, patch_tasks,
    priorities_of, prioritized_tasks, record_task_history,
};
