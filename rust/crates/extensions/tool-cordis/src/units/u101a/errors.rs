//! Exact failure vocabulary crossing the tool, provider, and inspect-registry seam.

use serde::{Deserialize, Serialize};

/// Invalid model-generated arguments for a typed tool.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid arguments: {}", violations.join("; "))]
pub struct ToolArgsError {
    /// Individual violations in schema-walk order.
    pub violations: Vec<String>,
}

impl ToolArgsError {
    /// Stable Harness error code.
    pub const CODE: &'static str = "INVALID_ARGS";

    pub fn new(violations: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            violations: violations.into_iter().map(Into::into).collect(),
        }
    }
}

/// A tool requiring an Agent-backed or Host-composed runtime was invoked elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ToolContextUnavailableError {
    /// Actionable availability explanation.
    pub message: String,
}

impl ToolContextUnavailableError {
    /// Stable Harness error code.
    pub const CODE: &'static str = "TOOL_CONTEXT_UNAVAILABLE";

    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Inspect failure codes exactly as declared by the Host registry contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InspectErrorCode {
    #[serde(rename = "INSPECT_PROVIDER_NOT_FOUND")]
    ProviderNotFound,
    #[serde(rename = "INSPECT_METHOD_NOT_FOUND")]
    MethodNotFound,
    #[serde(rename = "INSPECT_TARGET_NOT_FOUND")]
    TargetNotFound,
    #[serde(rename = "INSPECT_INVALID_INPUT")]
    InvalidInput,
    #[serde(rename = "INSPECT_INVALID_OUTPUT")]
    InvalidOutput,
    #[serde(rename = "INSPECT_CLIENT_UNAVAILABLE")]
    ClientUnavailable,
    #[serde(rename = "INSPECT_TIMEOUT")]
    Timeout,
    #[serde(rename = "INSPECT_FAILED")]
    Failed,
}

impl InspectErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderNotFound => "INSPECT_PROVIDER_NOT_FOUND",
            Self::MethodNotFound => "INSPECT_METHOD_NOT_FOUND",
            Self::TargetNotFound => "INSPECT_TARGET_NOT_FOUND",
            Self::InvalidInput => "INSPECT_INVALID_INPUT",
            Self::InvalidOutput => "INSPECT_INVALID_OUTPUT",
            Self::ClientUnavailable => "INSPECT_CLIENT_UNAVAILABLE",
            Self::Timeout => "INSPECT_TIMEOUT",
            Self::Failed => "INSPECT_FAILED",
        }
    }
}

/// Typed Cordis inspect query failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct InspectError {
    /// Human/model-readable failure text.
    pub message: String,
    /// Stable machine-readable failure code.
    pub code: InspectErrorCode,
}

impl InspectError {
    pub fn new(message: impl Into<String>, code: InspectErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }

    pub fn unknown_method(provider: &str, method: &str) -> Self {
        Self::new(
            format!("unknown {provider} inspect method \"{method}\""),
            InspectErrorCode::MethodNotFound,
        )
    }
}

/// Error raised by one first-party provider before the registry classifies it.
///
/// The TypeScript registry rethrows every `HarnessError` unchanged and wraps
/// only plain failures in `INSPECT_FAILED`. These variants preserve that
/// distinction without depending on the unfinished host-runner lane.
#[derive(Debug, thiserror::Error)]
pub enum ProviderQueryError {
    #[error(transparent)]
    Inspect(#[from] InspectError),
    #[error(transparent)]
    Args(#[from] ToolArgsError),
    #[error(transparent)]
    ContextUnavailable(#[from] ToolContextUnavailableError),
    /// A plain non-Harness failure, such as an unknown generated-catalog key or
    /// a Config projection rejection.
    #[error("{0}")]
    Plain(String),
}

impl ProviderQueryError {
    /// The Harness code the registry must preserve, when this is coded.
    pub fn harness_code(&self) -> Option<&'static str> {
        match self {
            Self::Inspect(error) => Some(error.code.as_str()),
            Self::Args(_) => Some(ToolArgsError::CODE),
            Self::ContextUnavailable(_) => Some(ToolContextUnavailableError::CODE),
            Self::Plain(_) => None,
        }
    }
}

/// Failure returned by the cross-lane inspect-registry facade.
///
/// Host inspection normally uses `INSPECT_*` codes, while cancellation may carry
/// the caller-owned abort failure instead. The tool does not rewrite either form.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct InspectQueryFailure {
    pub message: String,
    pub code: Option<String>,
    pub name: Option<String>,
}

impl InspectQueryFailure {
    pub fn new(message: impl Into<String>, code: Option<String>) -> Self {
        Self {
            message: message.into(),
            code,
            name: None,
        }
    }
}
