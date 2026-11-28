//! Machine-routable background-job failures.
//!
//! Ported from `packages/jobs/jobs/src/error.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_util_error::HarnessError;
use std::error::Error;
use std::fmt;
use std::ops::Deref;

/// Every [`JobError`] code, in the declaration order of the TypeScript seam.
pub const JOB_ERROR_CODES: [JobErrorCode; 6] = [
    JobErrorCode::ControllerUnavailable,
    JobErrorCode::NotFound,
    JobErrorCode::ForeignSession,
    JobErrorCode::OwnerNotLive,
    JobErrorCode::OwnerRegistryUnavailable,
    JobErrorCode::LimitReached,
];

/// One stable machine-routable background-job failure class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum JobErrorCode {
    /// The jobs service is composed but no attached job controller serves the owner.
    #[serde(rename = "JOB_CONTROLLER_UNAVAILABLE")]
    ControllerUnavailable,
    /// The job id names no listed job.
    #[serde(rename = "JOB_NOT_FOUND")]
    NotFound,
    /// The job belongs to another Session.
    #[serde(rename = "JOB_FOREIGN_SESSION")]
    ForeignSession,
    /// The owning Agent is no longer live.
    #[serde(rename = "JOB_OWNER_NOT_LIVE")]
    OwnerNotLive,
    /// The composition has no Agent registry to resolve the owner.
    #[serde(rename = "JOB_OWNER_REGISTRY_UNAVAILABLE")]
    OwnerRegistryUnavailable,
    /// The registry's configured job limit is reached.
    #[serde(rename = "JOB_LIMIT_REACHED")]
    LimitReached,
}

impl JobErrorCode {
    /// The exact stable wire/code string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ControllerUnavailable => "JOB_CONTROLLER_UNAVAILABLE",
            Self::NotFound => "JOB_NOT_FOUND",
            Self::ForeignSession => "JOB_FOREIGN_SESSION",
            Self::OwnerNotLive => "JOB_OWNER_NOT_LIVE",
            Self::OwnerRegistryUnavailable => "JOB_OWNER_REGISTRY_UNAVAILABLE",
            Self::LimitReached => "JOB_LIMIT_REACHED",
        }
    }
}

impl fmt::Display for JobErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Background-job failure carrying a stable [`JobErrorCode`].
///
/// Rust has no exception subclassing, so the error wraps [`HarnessError`] and
/// dereferences to it while exposing the code as the typed enum.
#[derive(Debug)]
pub struct JobError {
    /// The failure class consumers route on.
    pub code: JobErrorCode,
    inner: HarnessError,
}

impl JobError {
    /// Construct a job failure whose harness-error name is exactly `JobError`.
    pub fn new(message: impl Into<String>, code: JobErrorCode) -> Self {
        Self {
            code,
            inner: HarnessError::named("JobError", message, code.as_str()),
        }
    }

    /// Attach standard `cause` chaining.
    pub fn with_cause(mut self, cause: impl Error + Send + Sync + 'static) -> Self {
        let inner = std::mem::replace(
            &mut self.inner,
            HarnessError::named("JobError", "", self.code.as_str()),
        );
        self.inner = inner.with_cause(cause);
        self
    }

    /// Borrow the generic harness-error representation.
    pub fn as_harness_error(&self) -> &HarnessError {
        &self.inner
    }

    /// Convert into the generic harness-error representation. The stable code
    /// remains present as `HarnessError.code` in exact string form.
    pub fn into_harness_error(self) -> HarnessError {
        self.inner
    }
}

impl Deref for JobError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl Error for JobError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}
