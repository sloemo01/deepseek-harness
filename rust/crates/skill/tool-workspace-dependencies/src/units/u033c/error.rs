//! Typed `load_workspace_dependencies` payload preparation failures.

use std::fmt;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Every [`WorkspaceDependencyError`] code, mirroring
/// `WORKSPACE_DEPENDENCY_ERROR_CODES` in `error.ts`.
pub const WORKSPACE_DEPENDENCY_ERROR_CODES: [&str; 3] = [
    "WORKSPACE_DEPENDENCY_INVALID_PAYLOAD",
    "WORKSPACE_DEPENDENCY_UNSUPPORTED_PLATFORM",
    "WORKSPACE_DEPENDENCY_PREPARATION_FAILED",
];

/// One [`WorkspaceDependencyError`] code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum WorkspaceDependencyErrorCode {
    /// `runtime.json` is missing, unreadable, malformed, or inconsistent, or a
    /// payload entry or interpreter alias is missing or of the wrong kind.
    InvalidPayload,
    /// The payload targets another platform or architecture.
    UnsupportedPlatform,
    /// A filesystem operation failed while installing or validating the
    /// payload, including an installation path that is a filesystem link.
    PreparationFailed,
}

impl WorkspaceDependencyErrorCode {
    /// The exact wire/diagnostic code string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPayload => "WORKSPACE_DEPENDENCY_INVALID_PAYLOAD",
            Self::UnsupportedPlatform => "WORKSPACE_DEPENDENCY_UNSUPPORTED_PLATFORM",
            Self::PreparationFailed => "WORKSPACE_DEPENDENCY_PREPARATION_FAILED",
        }
    }
}

/// Typed payload preparation failure; `code` is one of
/// [`WORKSPACE_DEPENDENCY_ERROR_CODES`].
#[derive(Debug, Clone)]
pub struct WorkspaceDependencyError {
    /// The exact message text, matching the TypeScript `message` argument.
    pub message: String,
    /// Typed failure code.
    pub code: WorkspaceDependencyErrorCode,
    /// Message of the original causing error, when one exists.
    pub cause_message: Option<String>,
    /// I/O error kind of the causing error, when the cause was a filesystem
    /// failure (parallel to the `cause.code === 'ENOENT'` checks in the
    /// TypeScript tests).
    pub cause_io_kind: Option<std::io::ErrorKind>,
}

impl WorkspaceDependencyError {
    /// Construct a typed failure with an optional cause message.
    pub fn new(
        message: impl Into<String>,
        code: WorkspaceDependencyErrorCode,
        cause_message: Option<String>,
        cause_io_kind: Option<std::io::ErrorKind>,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            cause_message,
            cause_io_kind,
        }
    }
}

impl fmt::Display for WorkspaceDependencyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for WorkspaceDependencyError {}

impl PartialEq for WorkspaceDependencyError {
    fn eq(&self, other: &Self) -> bool {
        self.message == other.message && self.code == other.code
    }
}

impl Eq for WorkspaceDependencyError {}

/// Failure of payload preparation: either a typed
/// [`WorkspaceDependencyError`] or a raw filesystem error propagating
/// unchanged, mirroring the TypeScript rethrow paths.
#[derive(Debug)]
pub enum PreparationFailure {
    /// A typed payload failure (`WorkspaceDependencyError` in TypeScript).
    Dependency(WorkspaceDependencyError),
    /// A raw error propagating unchanged, such as `EACCES`.
    Io(std::io::Error),
}

impl fmt::Display for PreparationFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dependency(error) => fmt::Display::fmt(error, formatter),
            Self::Io(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl std::error::Error for PreparationFailure {}

impl From<WorkspaceDependencyError> for PreparationFailure {
    fn from(error: WorkspaceDependencyError) -> Self {
        Self::Dependency(error)
    }
}

impl From<std::io::Error> for PreparationFailure {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Build the `WORKSPACE_DEPENDENCY_INVALID_PAYLOAD` failure with an optional
/// cause, mirroring `invalidPayload` in `index.ts`.
pub(crate) fn invalid_payload(
    message: impl Into<String>,
    cause: Option<&PreparationFailure>,
) -> WorkspaceDependencyError {
    let (cause_message, cause_io_kind) = match cause {
        Some(PreparationFailure::Io(error)) => (Some(error.to_string()), Some(error.kind())),
        Some(PreparationFailure::Dependency(error)) => (Some(error.message.clone()), None),
        None => (None, None),
    };
    WorkspaceDependencyError::new(
        message,
        WorkspaceDependencyErrorCode::InvalidPayload,
        cause_message,
        cause_io_kind,
    )
}

/// Build the invalid-payload failure directly from an I/O error cause.
pub(crate) fn invalid_payload_io(
    message: impl Into<String>,
    cause: &std::io::Error,
) -> WorkspaceDependencyError {
    WorkspaceDependencyError::new(
        message,
        WorkspaceDependencyErrorCode::InvalidPayload,
        Some(cause.to_string()),
        Some(cause.kind()),
    )
}
