//! Machine-routable subprocess failures shared by providers and consumers.

use std::error::Error;
use std::fmt;
use std::io;
use std::ops::Deref;

use dsh_prelude::anyhow;
use dsh_util_error::HarnessError;
use serde::{Deserialize, Serialize};

/// Every [`SubprocessError`] code, in the oracle's declaration order.
pub const SUBPROCESS_ERROR_CODES: [SubprocessErrorCode; 7] = [
    SubprocessErrorCode::InvalidArgv,
    SubprocessErrorCode::ExecutableNotFound,
    SubprocessErrorCode::SpawnNotFound,
    SubprocessErrorCode::SpawnFailed,
    SubprocessErrorCode::RunnerFailed,
    SubprocessErrorCode::RunnerIpcFailed,
    SubprocessErrorCode::PtyUnavailable,
];

/// One code from [`SUBPROCESS_ERROR_CODES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubprocessErrorCode {
    /// The request names no program; the caller fixes its argv.
    #[serde(rename = "SUBPROCESS_INVALID_ARGV")]
    InvalidArgv,
    /// Executable lookup found no executable file.
    #[serde(rename = "SUBPROCESS_EXECUTABLE_NOT_FOUND")]
    ExecutableNotFound,
    /// The platform reported `ENOENT` for the program or working directory.
    #[serde(rename = "SUBPROCESS_SPAWN_NOT_FOUND")]
    SpawnNotFound,
    /// The platform refused the spawn for another reason.
    #[serde(rename = "SUBPROCESS_SPAWN_FAILED")]
    SpawnFailed,
    /// The provider runner exited before proving the process range empty.
    #[serde(rename = "SUBPROCESS_RUNNER_FAILED")]
    RunnerFailed,
    /// The provider runner channel was missing or malformed.
    #[serde(rename = "SUBPROCESS_RUNNER_IPC_FAILED")]
    RunnerIpcFailed,
    /// The host cannot load its terminal implementation.
    #[serde(rename = "SUBPROCESS_PTY_UNAVAILABLE")]
    PtyUnavailable,
}

impl SubprocessErrorCode {
    /// The exact `SCREAMING_SNAKE` spelling consumers route on.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgv => "SUBPROCESS_INVALID_ARGV",
            Self::ExecutableNotFound => "SUBPROCESS_EXECUTABLE_NOT_FOUND",
            Self::SpawnNotFound => "SUBPROCESS_SPAWN_NOT_FOUND",
            Self::SpawnFailed => "SUBPROCESS_SPAWN_FAILED",
            Self::RunnerFailed => "SUBPROCESS_RUNNER_FAILED",
            Self::RunnerIpcFailed => "SUBPROCESS_RUNNER_IPC_FAILED",
            Self::PtyUnavailable => "SUBPROCESS_PTY_UNAVAILABLE",
        }
    }
}

/// Subprocess failure carrying a stable [`SubprocessErrorCode`].
#[derive(Debug)]
pub struct SubprocessError {
    inner: HarnessError,
    /// The failure class consumers route on.
    pub code: SubprocessErrorCode,
    name: &'static str,
}

impl SubprocessError {
    /// Build one failure without a chained cause.
    pub fn new(message: impl Into<String>, code: SubprocessErrorCode) -> Self {
        let message = message.into();
        Self {
            inner: HarnessError::new(message, code.as_str()),
            code,
            name: "SubprocessError",
        }
    }

    /// Build one failure carrying the original error as its standard cause.
    pub fn with_cause(
        message: impl Into<String>,
        code: SubprocessErrorCode,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        let message = message.into();
        Self {
            inner: HarnessError::new(message, code.as_str()).with_cause(cause),
            code,
            name: "SubprocessError",
        }
    }

    /// Human-readable message passed at construction.
    pub fn message(&self) -> &str {
        self.inner.message()
    }

    /// Stable oracle error name: `SubprocessError`.
    pub fn error_name(&self) -> &'static str {
        self.name
    }
}

impl Deref for SubprocessError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SubprocessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl Error for SubprocessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

/// Executable lookup completed without finding an executable file.
#[derive(Debug)]
pub struct SubprocessExecutableNotFoundError {
    inner: SubprocessError,
}

impl SubprocessExecutableNotFoundError {
    /// Build one lookup failure without a chained cause.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            inner: SubprocessError::new(message, SubprocessErrorCode::ExecutableNotFound)
                .with_name("SubprocessExecutableNotFoundError"),
        }
    }

    /// Build one lookup failure carrying the original provider failure.
    pub fn with_cause(
        message: impl Into<String>,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner: SubprocessError::with_cause(
                message,
                SubprocessErrorCode::ExecutableNotFound,
                cause,
            )
            .with_name("SubprocessExecutableNotFoundError"),
        }
    }

    /// View this subclass as its base subprocess error.
    pub fn as_subprocess_error(&self) -> &SubprocessError {
        &self.inner
    }
}

impl SubprocessError {
    fn with_name(mut self, name: &'static str) -> Self {
        self.name = name;
        self
    }
}

impl Deref for SubprocessExecutableNotFoundError {
    type Target = SubprocessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SubprocessExecutableNotFoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl Error for SubprocessExecutableNotFoundError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

impl From<SubprocessError> for HarnessError {
    fn from(error: SubprocessError) -> Self {
        error.inner
    }
}

impl From<SubprocessExecutableNotFoundError> for SubprocessError {
    fn from(error: SubprocessExecutableNotFoundError) -> Self {
        error.inner
    }
}

impl From<SubprocessExecutableNotFoundError> for HarnessError {
    fn from(error: SubprocessExecutableNotFoundError) -> Self {
        error.inner.inner
    }
}

fn quoted_program(program: &str) -> String {
    serde_json::to_string(program).expect("serializing a string cannot fail")
}

/// Sized error wrapper used because `anyhow::Error` intentionally does not
/// implement `std::error::Error`; converting it recovers the original boxed cause.
struct BoxedCause(Box<dyn Error + Send + Sync + 'static>);

impl fmt::Debug for BoxedCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for BoxedCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for BoxedCause {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.source()
    }
}

/// Classify a spawn rejection for a consumer that reports it as its own failure.
///
/// Rust providers report platform spawn rejections as [`io::Error`]. The
/// oracle recognizes Node errors with a string errno `code`; the direct Rust
/// counterpart is an `io::Error` carrying an operating-system errno. Every
/// other value — including already-coded harness errors — is returned as the
/// same `anyhow::Error` value, matching the oracle's unchanged-value branch.
pub fn subprocess_spawn_failure(error: anyhow::Error, program: &str) -> anyhow::Error {
    if error.is::<HarnessError>()
        || error.is::<SubprocessError>()
        || error.is::<SubprocessExecutableNotFoundError>()
    {
        return error;
    }
    let Some(spawn_error) = error.downcast_ref::<io::Error>() else {
        return error;
    };
    if spawn_error.raw_os_error().is_none() {
        return error;
    }
    let detail = spawn_error.to_string();
    let not_found = spawn_error.kind() == io::ErrorKind::NotFound;
    let program = quoted_program(program);
    let cause = BoxedCause(error.into());
    if not_found {
        return anyhow::Error::new(SubprocessError::with_cause(
            format!(
                "cannot start {program}: the program or the working directory does not exist ({detail})"
            ),
            SubprocessErrorCode::SpawnNotFound,
            cause,
        ));
    }
    anyhow::Error::new(SubprocessError::with_cause(
        format!("cannot start {program}: {detail}"),
        SubprocessErrorCode::SpawnFailed,
        cause,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subprocess_error_carries_literal_name_code_and_cause() {
        let error = SubprocessError::with_cause(
            "runner failed",
            SubprocessErrorCode::RunnerFailed,
            io::Error::new(io::ErrorKind::Other, "low level"),
        );
        assert_eq!(error.error_name(), "SubprocessError");
        assert_eq!(error.code, SubprocessErrorCode::RunnerFailed);
        assert!(SUBPROCESS_ERROR_CODES.contains(&error.code));
        assert_eq!(
            error.source().map(ToString::to_string).as_deref(),
            Some("low level")
        );
    }

    #[test]
    fn executable_lookup_miss_is_its_own_named_subclass() {
        let error = SubprocessExecutableNotFoundError::new("not on PATH");
        assert_eq!(error.error_name(), "SubprocessExecutableNotFoundError");
        assert_eq!(error.code, SubprocessErrorCode::ExecutableNotFound);
    }

    #[test]
    fn spawn_failure_classifies_enoent_with_exact_message_and_cause() {
        let missing = anyhow::Error::new(io::Error::from_raw_os_error(2));
        let classified = subprocess_spawn_failure(missing, "pwsh");
        let error = classified.downcast_ref::<SubprocessError>().unwrap();
        assert_eq!(error.error_name(), "SubprocessError");
        assert_eq!(error.code, SubprocessErrorCode::SpawnNotFound);
        assert!(error.source().is_some());
        assert!(
            error.to_string().starts_with(
                "cannot start \"pwsh\": the program or the working directory does not exist ("
            ),
            "{}",
            error
        );
    }

    #[test]
    fn spawn_failure_classifies_other_os_rejections_and_keeps_plain_errors_unchanged() {
        let denied = anyhow::Error::new(io::Error::from_raw_os_error(13));
        let classified = subprocess_spawn_failure(denied, "bash");
        assert_eq!(
            classified.downcast_ref::<SubprocessError>().unwrap().code,
            SubprocessErrorCode::SpawnFailed
        );

        let plain =
            subprocess_spawn_failure(anyhow::anyhow!("implementation dropped a stream"), "bash");
        assert_eq!(plain.to_string(), "implementation dropped a stream");
    }

    #[test]
    fn coded_harness_errors_are_returned_unchanged() {
        let coded = anyhow::Error::new(HarnessError::new(
            "sandbox unavailable",
            "SANDBOX_UNAVAILABLE",
        ));
        let unchanged = subprocess_spawn_failure(coded, "bash");
        assert!(unchanged.is::<HarnessError>());
        assert_eq!(unchanged.to_string(), "sandbox unavailable");
    }
}
