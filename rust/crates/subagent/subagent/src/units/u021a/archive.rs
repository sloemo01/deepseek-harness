//! Archive admission shared with workspace archive policies.

use super::error::{SubagentError, SubagentErrorCode, SubagentResult};
use super::lifecycle::can_archive;
use super::types::SubagentState;

/// Active children may never be archived implicitly. Terminal children are
/// admitted only when the caller explicitly requested archive admission.
pub fn admit_archive(state: &SubagentState, explicit: bool) -> SubagentResult<()> {
    if !explicit {
        return Err(SubagentError::new(
            SubagentErrorCode::ArchiveRejected,
            "archive admission requires an explicit archive request",
        ));
    }
    if !can_archive(state.lifecycle) {
        return Err(SubagentError::new(
            SubagentErrorCode::ArchiveRejected,
            "active subagent cannot be archived",
        ));
    }
    Ok(())
}
