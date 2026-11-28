//! Delegation-depth admission shared by in-process and out-of-process launch paths.

use super::error::{SubagentError, SubagentErrorCode, SubagentResult};

pub const DEFAULT_MAX_DELEGATION_DEPTH: u32 = 8;

/// Child depth is parent + 1 and is rejected before any session is created.
pub fn child_depth(parent_depth: u32, max_depth: u32) -> SubagentResult<u32> {
    let child = parent_depth.checked_add(1).ok_or_else(|| {
        SubagentError::new(SubagentErrorCode::DepthLimit, "delegation depth overflowed")
    })?;
    if child > max_depth {
        return Err(SubagentError::new(
            SubagentErrorCode::DepthLimit,
            format!("delegation depth limit {max_depth} would be exceeded"),
        ));
    }
    Ok(child)
}
