//! Error types mirroring the `dsh-tools` error contract the oracle raises.
//!
//! CROSS-LANE FACADE: `ToolArgsError` and `ToolContextUnavailableError` are
//! owned by `packages/core/tools` (Rust lanes `u022a`/`u022b` of
//! `dsh-core-tools`), which is still a placeholder. These local definitions
//! reproduce the exact externally visible contract — error `name`, HarnessError
//! `code`, and message format — and must be replaced by re-exports of the
//! shared crate's types once that lane lands.

use dsh_prelude::thiserror;

/// HarnessError code for {@link ToolArgsError} in the oracle.
pub const INVALID_ARGS_CODE: &str = "INVALID_ARGS";

/// HarnessError code of `ToolContextUnavailableError`
/// (`error-codes.ts` `TOOL_CONTEXT_UNAVAILABLE`).
pub const TOOL_CONTEXT_UNAVAILABLE_CODE: &str = "TOOL_CONTEXT_UNAVAILABLE";

/// Invalid model-generated arguments for a typed tool.
///
/// Message format: `invalid arguments: {violations.join('; ')}`, recorded
/// under error name `ToolArgsError` and code `INVALID_ARGS`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid arguments: {}", violations.join("; "))]
pub struct ToolArgsError {
    /// Individual violations in schema-walk order.
    pub violations: Vec<String>,
}

impl ToolArgsError {
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }

    /// The error name the registry records on failed tool results.
    pub fn error_name(&self) -> &'static str {
        "ToolArgsError"
    }

    /// The HarnessError code.
    pub fn code(&self) -> &'static str {
        INVALID_ARGS_CODE
    }
}

/// Thrown by a tool body when its composition or call lacks context the tool
/// requires, such as a calling Agent. The failure is not an argument the model
/// can correct; `message` names the missing context. Recorded under error name
/// `ToolContextUnavailableError` and code `TOOL_CONTEXT_UNAVAILABLE`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ToolContextUnavailableError {
    pub message: String,
}

impl ToolContextUnavailableError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn error_name(&self) -> &'static str {
        "ToolContextUnavailableError"
    }

    pub fn code(&self) -> &'static str {
        TOOL_CONTEXT_UNAVAILABLE_CODE
    }
}

/// Failure of `todo_write` execution, before output rendering.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TodoWriteError {
    #[error(transparent)]
    Args(#[from] ToolArgsError),
    #[error(transparent)]
    ContextUnavailable(#[from] ToolContextUnavailableError),
}

impl TodoWriteError {
    /// The error name the oracle's `HarnessError` subclass carries.
    pub fn error_name(&self) -> &'static str {
        match self {
            TodoWriteError::Args(e) => e.error_name(),
            TodoWriteError::ContextUnavailable(e) => e.error_name(),
        }
    }

    /// The HarnessError code.
    pub fn code(&self) -> &'static str {
        match self {
            TodoWriteError::Args(e) => e.code(),
            TodoWriteError::ContextUnavailable(e) => e.code(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_error_message_joins_violations() {
        let err = ToolArgsError::new(vec!["a".into(), "b".into()]);
        assert_eq!(err.to_string(), "invalid arguments: a; b");
        assert_eq!(err.error_name(), "ToolArgsError");
        assert_eq!(err.code(), "INVALID_ARGS");
    }

    #[test]
    fn context_error_carries_the_oracle_code() {
        let err = ToolContextUnavailableError::new("todo_write requires an owning agent session");
        assert_eq!(
            err.to_string(),
            "todo_write requires an owning agent session"
        );
        assert_eq!(err.error_name(), "ToolContextUnavailableError");
        assert_eq!(err.code(), "TOOL_CONTEXT_UNAVAILABLE");
    }
}
