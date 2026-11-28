//! Display-name validation, normalization, collision handling, and stable ids.

use super::error::{SubagentError, SubagentErrorCode, SubagentResult};
use uuid::Uuid;

pub const MAX_SUBAGENT_NAME_LENGTH: usize = 80;

pub fn normalize_subagent_name(name: Option<&str>, goal: &str) -> SubagentResult<String> {
    let raw = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let words: Vec<&str> = goal.split_whitespace().take(5).collect();
            if words.is_empty() {
                "subagent".into()
            } else {
                words.join(" ")
            }
        });
    if raw.chars().count() > MAX_SUBAGENT_NAME_LENGTH {
        return Err(SubagentError::new(
            SubagentErrorCode::InvalidName,
            format!("subagent name must be at most {MAX_SUBAGENT_NAME_LENGTH} characters"),
        ));
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(SubagentError::new(
            SubagentErrorCode::InvalidName,
            "subagent name must not contain control characters",
        ));
    }
    Ok(raw)
}

pub fn validate_goal(goal: &str) -> SubagentResult<String> {
    let normalized = goal.trim();
    if normalized.is_empty() {
        return Err(SubagentError::new(
            SubagentErrorCode::InvalidGoal,
            "subagent goal is required and must be non-empty after trimming",
        ));
    }
    Ok(normalized.to_owned())
}

pub fn new_subagent_id() -> String {
    Uuid::new_v4().to_string()
}

/// Choose a unique display name by suffixing ` (n)` without mutating a name already free.
pub fn unique_name(base: &str, existing: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let names: Vec<String> = existing
        .into_iter()
        .map(|v| v.as_ref().to_owned())
        .collect();
    if !names.iter().any(|name| name == base) {
        return base.to_owned();
    }
    for index in 2..10_000 {
        let candidate = format!("{base} ({index})");
        if !names.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base} ({})", Uuid::new_v4().simple())
}
