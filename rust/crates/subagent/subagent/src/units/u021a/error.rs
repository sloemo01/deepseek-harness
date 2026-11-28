//! Typed failures shared by subagent service and provider operations.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Every machine-routable subagent failure code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum SubagentErrorCode {
    #[serde(rename = "UNSUPPORTED_CAPABILITY")]
    UnsupportedCapability,
    #[serde(rename = "DUPLICATE_PROVIDER")]
    DuplicateProvider,
    #[serde(rename = "NO_PROVIDER")]
    NoProvider,
    #[serde(rename = "PROVIDER_CHANGED")]
    ProviderChanged,
    #[serde(rename = "PRESET_UNAVAILABLE")]
    PresetUnavailable,
    #[serde(rename = "PRESET_SELECTION_DISABLED")]
    PresetSelectionDisabled,
    #[serde(rename = "PRESET_NOT_ALLOWED")]
    PresetNotAllowed,
    #[serde(rename = "MODEL_SELECTION_DISABLED")]
    ModelSelectionDisabled,
    #[serde(rename = "INVALID_MODEL_SELECTION_SETTINGS")]
    InvalidModelSelectionSettings,
    #[serde(rename = "MODEL_ROUTE_NOT_ALLOWED")]
    ModelRouteNotAllowed,
    #[serde(rename = "LLM_PROVIDER_NOT_FOUND")]
    LlmProviderNotFound,
    #[serde(rename = "MODEL_DOES_NOT_SUPPORT_IMAGES")]
    ModelDoesNotSupportImages,
    #[serde(rename = "DEPTH_EXCEEDED")]
    DepthExceeded,
    #[serde(rename = "INVALID_DEPTH")]
    InvalidDepth,
    #[serde(rename = "INVALID_CWD")]
    InvalidCwd,
    #[serde(rename = "WORKING_DIRECTORY_UNAVAILABLE")]
    WorkingDirectoryUnavailable,
    #[serde(rename = "UNAUTHORIZED")]
    Unauthorized,
    #[serde(rename = "ACTIVATION_LIMIT_REACHED")]
    ActivationLimitReached,
    #[serde(rename = "ACTIVATION_CLOSING")]
    ActivationClosing,
    #[serde(rename = "ACTIVATION_TEARDOWN_FAILED")]
    ActivationTeardownFailed,
    #[serde(rename = "DUPLICATE_CHILD")]
    DuplicateChild,
    #[serde(rename = "DRAINING")]
    Draining,
    #[serde(rename = "INPUT_CLOSED")]
    InputClosed,
    #[serde(rename = "STRUCTURED_OUTPUT_PENDING_INPUT")]
    StructuredOutputPendingInput,
    #[serde(rename = "CANCELLED")]
    Cancelled,
    #[serde(rename = "NOT_RESUMABLE")]
    NotResumable,
    #[serde(rename = "NOT_CONTINUABLE")]
    NotContinuable,
    #[serde(rename = "CONTINUATION_UNAVAILABLE")]
    ContinuationUnavailable,
    #[serde(rename = "PERSISTENCE_UNAVAILABLE")]
    PersistenceUnavailable,
    #[serde(rename = "INVALID_AGENT_NAME")]
    InvalidAgentName,
    #[serde(rename = "DUPLICATE_AGENT_NAME")]
    DuplicateAgentName,
    #[serde(rename = "AGENT_NAME_NOT_FOUND")]
    AgentNameNotFound,
    #[serde(rename = "SUBAGENT_CONTROL_QUERY_UNAVAILABLE")]
    SubagentControlQueryUnavailable,
    #[serde(rename = "SUBAGENT_CONTROL_PROJECTIONS_UNAVAILABLE")]
    SubagentControlProjectionsUnavailable,
    #[serde(rename = "SUBAGENT_CONTROL_SESSION_STORE_UNAVAILABLE")]
    SubagentControlSessionStoreUnavailable,
}

impl SubagentErrorCode {
    /// Exact protocol string used by the TypeScript implementation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedCapability => "UNSUPPORTED_CAPABILITY",
            Self::DuplicateProvider => "DUPLICATE_PROVIDER",
            Self::NoProvider => "NO_PROVIDER",
            Self::ProviderChanged => "PROVIDER_CHANGED",
            Self::PresetUnavailable => "PRESET_UNAVAILABLE",
            Self::PresetSelectionDisabled => "PRESET_SELECTION_DISABLED",
            Self::PresetNotAllowed => "PRESET_NOT_ALLOWED",
            Self::ModelSelectionDisabled => "MODEL_SELECTION_DISABLED",
            Self::InvalidModelSelectionSettings => "INVALID_MODEL_SELECTION_SETTINGS",
            Self::ModelRouteNotAllowed => "MODEL_ROUTE_NOT_ALLOWED",
            Self::LlmProviderNotFound => "LLM_PROVIDER_NOT_FOUND",
            Self::ModelDoesNotSupportImages => "MODEL_DOES_NOT_SUPPORT_IMAGES",
            Self::DepthExceeded => "DEPTH_EXCEEDED",
            Self::InvalidDepth => "INVALID_DEPTH",
            Self::InvalidCwd => "INVALID_CWD",
            Self::WorkingDirectoryUnavailable => "WORKING_DIRECTORY_UNAVAILABLE",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::ActivationLimitReached => "ACTIVATION_LIMIT_REACHED",
            Self::ActivationClosing => "ACTIVATION_CLOSING",
            Self::ActivationTeardownFailed => "ACTIVATION_TEARDOWN_FAILED",
            Self::DuplicateChild => "DUPLICATE_CHILD",
            Self::Draining => "DRAINING",
            Self::InputClosed => "INPUT_CLOSED",
            Self::StructuredOutputPendingInput => "STRUCTURED_OUTPUT_PENDING_INPUT",
            Self::Cancelled => "CANCELLED",
            Self::NotResumable => "NOT_RESUMABLE",
            Self::NotContinuable => "NOT_CONTINUABLE",
            Self::ContinuationUnavailable => "CONTINUATION_UNAVAILABLE",
            Self::PersistenceUnavailable => "PERSISTENCE_UNAVAILABLE",
            Self::InvalidAgentName => "INVALID_AGENT_NAME",
            Self::DuplicateAgentName => "DUPLICATE_AGENT_NAME",
            Self::AgentNameNotFound => "AGENT_NAME_NOT_FOUND",
            Self::SubagentControlQueryUnavailable => "SUBAGENT_CONTROL_QUERY_UNAVAILABLE",
            Self::SubagentControlProjectionsUnavailable => {
                "SUBAGENT_CONTROL_PROJECTIONS_UNAVAILABLE"
            }
            Self::SubagentControlSessionStoreUnavailable => {
                "SUBAGENT_CONTROL_SESSION_STORE_UNAVAILABLE"
            }
        }
    }
}

impl std::fmt::Display for SubagentErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed failure for the subagent seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentError {
    pub message: String,
    pub code: SubagentErrorCode,
    /// Lossless display text of an optional chained cause. Rust errors are not
    /// cloneable across the seam, so the cloneable public failure stores its text.
    pub cause: Option<String>,
}

impl SubagentError {
    pub fn new(message: impl Into<String>, code: SubagentErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        code: SubagentErrorCode,
        cause: impl std::fmt::Display,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            cause: Some(cause.to_string()),
        }
    }
}

impl std::fmt::Display for SubagentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SubagentError {}

pub type SubagentFallible<T> = Result<T, SubagentError>;
