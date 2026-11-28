//! Error vocabulary of `todo_write`.
//!
//! `ToolArgsError` and `ToolContextUnavailableError` are canonical
//! `dsh-core-tools` types re-exported here so this plugin carries no shadow
//! implementation of their name/code/message contract.

use dsh_prelude::thiserror;

pub use dsh_core_tools::units::u022b::{ToolArgsError, ToolContextUnavailableError};

/// HarnessError code for `ToolArgsError` in the oracle.
pub const INVALID_ARGS_CODE: &str = "INVALID_ARGS";

/// HarnessError code of `ToolContextUnavailableError`.
pub const TOOL_CONTEXT_UNAVAILABLE_CODE: &str = "TOOL_CONTEXT_UNAVAILABLE";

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

    /// Convert to the canonical structured harness error consumed by the
    /// tool execution pipeline.
    pub fn into_harness_error(self) -> dsh_core_tools::units::u022b::HarnessError {
        match self {
            TodoWriteError::Args(e) => e.into(),
            TodoWriteError::ContextUnavailable(e) => e.into(),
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
        assert_eq!(err.code(), INVALID_ARGS_CODE);
    }

    #[test]
    fn context_error_carries_the_oracle_code() {
        let err = ToolContextUnavailableError::new("todo_write requires an owning agent session");
        assert_eq!(
            err.to_string(),
            "todo_write requires an owning agent session"
        );
        assert_eq!(err.error_name(), "ToolContextUnavailableError");
        assert_eq!(err.code(), TOOL_CONTEXT_UNAVAILABLE_CODE);
    }
}
