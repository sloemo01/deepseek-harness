//! Error behavior of the present tool.
//!
//! CROSS-LANE FACADE: in TypeScript these are `HarnessError` subclasses owned
//! by `@deepseek-ai/dsh-tools` (`ToolArgsError`, `ToolContextUnavailableError`)
//! and `@deepseek-ai/dsh-fs` (`FsError`). Those crates are owned by other
//! migration lanes; this module reproduces the exact recorded `name`, `code`,
//! and `message` strings so the durable failure facts are byte-identical.
//! Integration should replace this type with the shared harness error type
//! once the owning lanes land, keeping the constructors' strings unchanged.

use dsh_prelude::thiserror;

/// Code of `ToolContextUnavailableError`, from
/// `packages/core/tools/src/error-codes.ts`.
pub const TOOL_CONTEXT_UNAVAILABLE: &str = "TOOL_CONTEXT_UNAVAILABLE";

/// Code of `ToolArgsError` (`INVALID_ARGS`).
pub const INVALID_ARGS: &str = "INVALID_ARGS";

/// Filesystem failure code for an absent target.
pub const FS_NOT_FOUND: &str = "FS_NOT_FOUND";

/// Filesystem failure code for a target that is not a regular file.
pub const FS_NOT_REGULAR_FILE: &str = "FS_NOT_REGULAR_FILE";

/// A harness error with the exact name/code/message facts the TypeScript
/// error classes record on failed tool results.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct HarnessError {
    /// Internal error class name, e.g. `ToolArgsError`.
    pub name: &'static str,
    /// Routable error code, e.g. `INVALID_ARGS`.
    pub code: &'static str,
    /// Human-readable failure message without any `Error: ` envelope.
    pub message: String,
    /// Individual violations in schema-walk order, for argument errors.
    pub violations: Option<Vec<String>>,
}

impl HarnessError {
    /// `new ToolArgsError(violations)`: message joins the violations with
    /// `'; '` after the `invalid arguments: ` prefix.
    pub fn tool_args(violations: Vec<String>) -> Self {
        Self {
            name: "ToolArgsError",
            code: INVALID_ARGS,
            message: format!("invalid arguments: {}", violations.join("; ")),
            violations: Some(violations),
        }
    }

    /// `new ToolContextUnavailableError(message)`.
    pub fn tool_context_unavailable(message: impl Into<String>) -> Self {
        Self {
            name: "ToolContextUnavailableError",
            code: TOOL_CONTEXT_UNAVAILABLE,
            message: message.into(),
            violations: None,
        }
    }

    /// `new FsError(message, code)`.
    pub fn fs(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            name: "FsError",
            code,
            message: message.into(),
            violations: None,
        }
    }
}

/// Failure of one `present` execution: either a routable harness error or the
/// caller's cancellation surfacing at the post-validation abort check
/// (`exec.signal.throwIfAborted()` in TypeScript).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresentFailure {
    #[error(transparent)]
    Harness(#[from] HarnessError),
    /// The execution signal was aborted; carries no model-facing detail,
    /// matching the abort the TypeScript executor observes.
    #[error("present execution aborted")]
    Aborted,
}
