//! Delegation-depth accounting.

use dsh_core::ids::MAX_SAFE_INTEGER;
use dsh_prelude::serde_json::Value;

use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::types::Agent;

/// Read an agent's delegation depth, treating absence as top-level depth zero.
/// The persisted session header is a monotone floor.
pub fn delegation_depth_of(agent: &Agent) -> Result<u64, SubagentError> {
    if let Some(runtime) = agent.options.subagent_depth
        && runtime > MAX_SAFE_INTEGER
    {
        return Err(SubagentError::new(
            "agent subagentDepth must be a non-negative safe integer",
            SubagentErrorCode::InvalidDepth,
        ));
    }
    Ok(agent
        .session_header
        .delegation_depth
        .unwrap_or(0)
        .max(agent.options.subagent_depth.unwrap_or(0)))
}

/// Validate a runtime numeric delegation-depth cap decoded from JSON.
pub fn assert_subagent_max_depth_value(max_depth: &Value) -> Result<(), String> {
    if max_depth.is_null() {
        return Ok(());
    }
    let valid = max_depth
        .as_u64()
        .is_some_and(|value| value <= MAX_SAFE_INTEGER)
        || max_depth.as_f64().is_some_and(|value| {
            value.is_finite()
                && value.fract() == 0.0
                && value >= 0.0
                && !(value == 0.0 && value.is_sign_negative())
                && value <= MAX_SAFE_INTEGER as f64
        });
    if valid {
        Ok(())
    } else {
        Err("subagent maxDepth must be a non-negative safe integer".to_owned())
    }
}

/// Validate an already typed cap. Presence is valid because Rust's `u64` excludes
/// negative, fractional, NaN, and infinite values at the static boundary.
pub fn assert_subagent_max_depth(max_depth: Option<u64>) -> Result<(), String> {
    if max_depth.is_some_and(|value| value > MAX_SAFE_INTEGER) {
        Err("subagent maxDepth must be a non-negative safe integer".to_owned())
    } else {
        Ok(())
    }
}
