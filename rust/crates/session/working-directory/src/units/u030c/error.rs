//! Machine-routable Session working-directory failures.
//!
//! Cross-lane note: the TypeScript `HarnessError` base lives in
//! `packages/util/error` (`@deepseek-ai/dsh-error`), owned by another
//! migration unit. Until that unit lands, this file carries the exact base
//! shape (`name`/`message`/`code`/`cause`) locally; integrators should
//! re-home it without changing behavior.

use std::error::Error;
use std::fmt::{Display, Formatter};

/// Every `WorkingDirectoryError` code:
/// - `WORKING_DIRECTORY_INVALID` — a requested directory is empty or otherwise malformed.
/// - `WORKING_DIRECTORY_NOT_FOUND` — the requested directory does not exist or is not a directory;
///   the caller picks another path.
/// - `WORKING_DIRECTORY_UNAVAILABLE` — neither the current directory nor the original project
///   exists, or the owning service was disposed.
pub const WORKING_DIRECTORY_ERROR_CODES: [&str; 3] = [
    "WORKING_DIRECTORY_INVALID",
    "WORKING_DIRECTORY_NOT_FOUND",
    "WORKING_DIRECTORY_UNAVAILABLE",
];

pub const WORKING_DIRECTORY_INVALID: &str = "WORKING_DIRECTORY_INVALID";
pub const WORKING_DIRECTORY_NOT_FOUND: &str = "WORKING_DIRECTORY_NOT_FOUND";
pub const WORKING_DIRECTORY_UNAVAILABLE: &str = "WORKING_DIRECTORY_UNAVAILABLE";

/// One code from [`WORKING_DIRECTORY_ERROR_CODES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkingDirectoryErrorCode {
    /// A requested directory is empty or otherwise malformed.
    Invalid,
    /// The requested directory does not exist or is not a directory.
    NotFound,
    /// Neither the current directory nor the original project exists,
    /// or the owning service was disposed.
    Unavailable,
}

impl WorkingDirectoryErrorCode {
    /// Stable machine-routable code string, exactly as on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invalid => WORKING_DIRECTORY_INVALID,
            Self::NotFound => WORKING_DIRECTORY_NOT_FOUND,
            Self::Unavailable => WORKING_DIRECTORY_UNAVAILABLE,
        }
    }

    /// Route a code string back to its typed variant.
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            WORKING_DIRECTORY_INVALID => Some(Self::Invalid),
            WORKING_DIRECTORY_NOT_FOUND => Some(Self::NotFound),
            WORKING_DIRECTORY_UNAVAILABLE => Some(Self::Unavailable),
            _ => None,
        }
    }
}

/// Harness error base with a stable machine-routable code and chained cause.
///
/// Mirrors `HarnessError` from `@deepseek-ai/dsh-error`: `code` is stable and
/// programmatic (route on it, never by parsing `message`), `name` defaults to
/// the subclass constructor name.
#[derive(Clone, Debug)]
pub struct HarnessError {
    /// Error class name (`WorkingDirectoryError`, or `Error` for plain failures).
    pub name: String,
    /// Human-readable failure description.
    pub message: String,
    /// Stable machine-routable failure class. Plain (non-harness) errors carry
    /// an empty code, matching the absence of `code` on a JavaScript `Error`.
    pub code: String,
    /// Standard `cause` chaining, rendered as on the wire.
    pub cause: Option<String>,
}

impl HarnessError {
    /// A plain error without a harness code, mirroring a JavaScript `Error`.
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            name: "Error".to_string(),
            message: message.into(),
            code: String::new(),
            cause: None,
        }
    }

    /// A harness-coded failure with the given error class name.
    pub fn coded(
        name: impl Into<String>,
        message: impl Into<String>,
        code: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
            code: code.into(),
            cause: None,
        }
    }

    /// Attach a standard `cause` chain.
    pub fn with_cause(mut self, cause: impl Into<String>) -> Self {
        self.cause = Some(cause.into());
        self
    }

    /// Replicates JavaScript `String(error)`: `${name}: ${message}`.
    /// Used wherever the oracle interpolates errors into user- or log-visible text.
    pub fn js_string(&self) -> String {
        format!("{}: {}", self.name, self.message)
    }
}

impl Display for HarnessError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.js_string())
    }
}

impl Error for HarnessError {}

/// Working-directory failure carrying a stable [`WorkingDirectoryErrorCode`].
///
/// This is a constructor view over [`HarnessError`] with `name` fixed to
/// `WorkingDirectoryError`, exactly like the TypeScript subclass.
pub struct WorkingDirectoryError;

impl WorkingDirectoryError {
    /// @param message - names the directory and the safe next step.
    /// @param code - the failure class consumers route on.
    pub fn new(message: impl Into<String>, code: WorkingDirectoryErrorCode) -> HarnessError {
        HarnessError::coded("WorkingDirectoryError", message, code.as_str())
    }

    /// Route a harness error back to its working-directory code, when it is one.
    pub fn code_of(error: &HarnessError) -> Option<WorkingDirectoryErrorCode> {
        if error.name != "WorkingDirectoryError" {
            return None;
        }
        WorkingDirectoryErrorCode::parse(&error.code)
    }
}
