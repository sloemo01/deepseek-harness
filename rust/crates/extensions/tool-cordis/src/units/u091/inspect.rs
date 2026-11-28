//! Narrow inspect and tool failure vocabulary used by this migration unit.
//!
//! Final integration is expected to replace these with the owning crates'
//! concrete error types. The wire-visible messages and codes are fixed here so
//! the Host tool behavior is already exact behind that narrow facade.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Invalid model-generated arguments for a typed tool.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid arguments: {}", violations.join("; "))]
pub struct ToolArgsError {
    /// Individual violations in schema-walk order.
    pub violations: Vec<String>,
}

impl ToolArgsError {
    /// Stable Harness-style error code.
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
    /// Stable Harness-style error code.
    pub const CODE: &'static str = "TOOL_CONTEXT_UNAVAILABLE";

    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The Harness wire code of this failure.
    pub const fn code(&self) -> &'static str {
        Self::CODE
    }
}

impl ToolArgsError {
    /// The Harness wire code of this failure.
    pub const fn code(&self) -> &'static str {
        Self::CODE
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

/// One inspect method's machine-readable contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectMethodManifest {
    /// Method name, unique within its provider.
    pub name: String,
    /// What the query returns and when to use it.
    pub description: String,
    /// JSON Schema accepted by the query.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// JSON Schema produced by the query.
    #[serde(rename = "outputSchema")]
    pub output_schema: Value,
}

/// Serializable directory entry for one inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectProviderManifest {
    /// Provider identity, unique within one platform.
    pub id: String,
    /// Capability described by this provider.
    pub description: String,
    /// Explicit read-only queries.
    pub methods: Vec<CordisInspectMethodManifest>,
}

/// Correlation input supplied to one provider invocation.
#[derive(Debug, Clone)]
pub struct HostInspectQueryContext {
    /// Agent identity or handle key in the integrating runtime.
    pub agent: String,
    /// Whether the enclosing Tool call has been cancelled.
    pub cancelled: bool,
}
