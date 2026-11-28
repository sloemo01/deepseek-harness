//! Windows process-table inspection, Windows parent-side Job launch ownership,
//! and the local terminal handle decision logic. Ported from
//! `windows-inspector.ts`, `windows-job.ts`, and `terminal.ts`. Platform
//! primitives are injectable so the decision logic is testable on any host.

pub mod terminal;
pub mod windows_inspector;
pub mod windows_job;

pub use terminal::{
    ActivityState, TerminalActivityTracker, TerminalCleanupDecision, descendants_adoption,
    union_members,
};
pub use windows_inspector::{
    ProcessEntry, WindowsProcessInspector, WindowsProcessInternals, WindowsProcessState,
    windows_process_tree,
};
pub use windows_job::{
    RangeSettlement, WindowsJobOwnerState, is_windows_start_cancellation_error, settle_range,
};
