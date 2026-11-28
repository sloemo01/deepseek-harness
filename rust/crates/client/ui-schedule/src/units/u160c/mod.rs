//! Migration unit `u160c`: Session-link state, per-session catalog facts,
//! catalog record projections, and task-tab target recovery.

pub mod session_link;
pub mod session_schedule_state;
pub mod task_record;
pub mod task_tab_target;

pub use session_link::{SessionLinkState, session_link_state};
pub use session_schedule_state::{
    SessionScheduleFacts, same_session_schedule_facts, select_session_schedule_facts,
};
pub use task_record::{HostFrequencyKind, host_frequency_kind, task_next_run_at, task_session_id};
pub use task_tab_target::{
    TaskTabBindings, TaskTabPage, TaskTabSource, TaskTabTarget, TaskTabTargetResolution,
    resolve_task_tab_target,
};
