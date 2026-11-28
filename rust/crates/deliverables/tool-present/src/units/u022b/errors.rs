//! Error behavior of the present tool.
//!
//! Tool argument/context errors are the canonical `dsh-core-tools` wire types;
//! this plugin adds only the filesystem error constructor belonging to its
//! injected filesystem boundary.

use dsh_prelude::thiserror;

pub use dsh_core_tools::units::u022b::{
    HarnessError, ToolArgsError, ToolContextUnavailableError, tool_args_error,
};

pub const TOOL_CONTEXT_UNAVAILABLE: &str = "TOOL_CONTEXT_UNAVAILABLE";
pub const INVALID_ARGS: &str = "INVALID_ARGS";
pub const FS_NOT_FOUND: &str = "FS_NOT_FOUND";
pub const FS_NOT_REGULAR_FILE: &str = "FS_NOT_REGULAR_FILE";

/// `new FsError(message, code)` at the filesystem service boundary.
pub fn fs_error(message: impl Into<String>, code: impl Into<String>) -> HarnessError {
    HarnessError::named("FsError", message, code)
}

/// Failure of one `present` execution.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresentFailure {
    #[error(transparent)]
    Harness(#[from] HarnessError),
    #[error("present execution aborted")]
    Aborted,
}

impl PresentFailure {
    pub fn into_harness_error(self) -> HarnessError {
        match self {
            Self::Harness(error) => error,
            Self::Aborted => HarnessError::abort("present execution aborted", "ABORT_ERR"),
        }
    }
}
