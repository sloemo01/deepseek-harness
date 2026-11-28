//! Typed plan-mode failures, ported from `packages/plan/plan-mode/src/error.ts`.

use std::error::Error;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Every machine-routable plan-mode failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlanModeErrorCode {
    /// The caller's committed state is not plan mode; work without the exit tool.
    #[serde(rename = "PLAN_NOT_ACTIVE")]
    NotActive,
    /// The plan-mode service was reloaded during the review; present the plan again.
    #[serde(rename = "PLAN_REVIEW_INTERRUPTED")]
    ReviewInterrupted,
    /// The user chose to keep planning; revise the plan from the feedback in `message`.
    #[serde(rename = "PLAN_REVISION_REQUESTED")]
    RevisionRequested,
    /// The plan projection reader is not registered yet; await plugin activation.
    #[serde(rename = "PLAN_STATE_UNAVAILABLE")]
    StateUnavailable,
}

impl PlanModeErrorCode {
    /// The TypeScript wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotActive => "PLAN_NOT_ACTIVE",
            Self::ReviewInterrupted => "PLAN_REVIEW_INTERRUPTED",
            Self::RevisionRequested => "PLAN_REVISION_REQUESTED",
            Self::StateUnavailable => "PLAN_STATE_UNAVAILABLE",
        }
    }
}

/// Typed plan-mode failure; `code` is one [`PlanModeErrorCode`].
#[derive(Debug)]
pub struct PlanModeError {
    message: String,
    code: PlanModeErrorCode,
    source: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl PlanModeError {
    /// Build one typed failure.
    pub fn new(message: impl Into<String>, code: PlanModeErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            source: None,
        }
    }

    /// Build one typed failure carrying a cause, matching the oracle's `ErrorOptions`.
    pub fn with_cause(
        message: impl Into<String>,
        code: PlanModeErrorCode,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            source: Some(Box::new(cause)),
        }
    }

    /// The machine-routable failure class.
    pub fn code(&self) -> PlanModeErrorCode {
        self.code
    }

    /// The oracle's stable JavaScript class name.
    pub fn error_name(&self) -> &'static str {
        "PlanModeError"
    }
}

impl fmt::Display for PlanModeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for PlanModeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_ref()
            .map(|source| source.as_ref() as &(dyn Error + 'static))
    }
}
