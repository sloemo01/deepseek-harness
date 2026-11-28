//! Lifecycle transition guard. Invalid transitions fail before publication.

use super::error::{SubagentError, SubagentErrorCode, SubagentResult};
use super::types::SubagentLifecycle;

pub fn transition_lifecycle(
    from: SubagentLifecycle,
    to: SubagentLifecycle,
) -> SubagentResult<SubagentLifecycle> {
    let valid = match (from, to) {
        (
            SubagentLifecycle::Starting,
            SubagentLifecycle::Running
            | SubagentLifecycle::Completed
            | SubagentLifecycle::Failed
            | SubagentLifecycle::Cancelled,
        ) => true,
        (
            SubagentLifecycle::Running,
            SubagentLifecycle::Paused
            | SubagentLifecycle::Completed
            | SubagentLifecycle::Failed
            | SubagentLifecycle::Cancelled,
        ) => true,
        (
            SubagentLifecycle::Paused,
            SubagentLifecycle::Running | SubagentLifecycle::Cancelled | SubagentLifecycle::Failed,
        ) => true,
        (from, to) if from == to => true,
        _ => false,
    };
    if !valid {
        return Err(SubagentError::new(
            SubagentErrorCode::AlreadyTerminal,
            format!("subagent lifecycle cannot transition from {from:?} to {to:?}"),
        ));
    }
    Ok(to)
}

pub fn can_archive(lifecycle: SubagentLifecycle) -> bool {
    lifecycle.terminal()
}
