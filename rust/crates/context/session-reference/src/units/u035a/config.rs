//! Configuration and stable diagnostics for session references.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Hard maximum references accepted by one message.
pub const MAX_REFERENCES: i64 = 3;
/// Default number of discovery candidates returned to a host.
pub const DEFAULT_CANDIDATE_LIMIT: i64 = 50;
/// Minimum automatic UTF-8 budget for one rendered reference JSON object.
pub const DEFAULT_MAX_REFERENCE_BYTES: u64 = 65_536;
/// Default fraction of the model context window assigned to one reference.
pub const DEFAULT_REFERENCE_CONTEXT_FRACTION: f64 = 0.2;

/// Session-reference service configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase", default)]
pub struct Config {
    /// Maximum distinct source sessions referenced by one message, from one to three.
    pub max_references: Option<i64>,
    /// Default host candidate-list limit.
    pub candidate_limit: Option<i64>,
    /// Explicit maximum rendered UTF-8 bytes per source.
    pub max_reference_bytes: Option<i64>,
    /// Fraction of the model context window per source, estimated at four bytes per token.
    pub reference_context_fraction: Option<f64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_references: None,
            candidate_limit: None,
            max_reference_bytes: None,
            reference_context_fraction: None,
        }
    }
}

/// Resolved service configuration. `maxReferenceBytes` remains optional because
/// its absence selects the model-relative automatic budget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedConfig {
    pub max_references: i64,
    pub candidate_limit: i64,
    pub max_reference_bytes: Option<i64>,
    pub reference_context_fraction: f64,
}

/// Stable failure codes exposed to host adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum SessionReferenceErrorCode {
    #[serde(rename = "SESSION_REFERENCE_INVALID_CONFIG")]
    InvalidConfig,
    #[serde(rename = "SESSION_REFERENCE_INVALID_REFERENCE")]
    InvalidReference,
    #[serde(rename = "SESSION_REFERENCE_SELF_REFERENCE")]
    SelfReference,
    #[serde(rename = "SESSION_REFERENCE_TOO_MANY")]
    TooMany,
    #[serde(rename = "SESSION_REFERENCE_READ_FAILED")]
    ReadFailed,
    #[serde(rename = "SESSION_REFERENCE_BUDGET_EXCEEDED")]
    BudgetExceeded,
    #[serde(rename = "SESSION_REFERENCE_CANCELLED")]
    Cancelled,
}

impl SessionReferenceErrorCode {
    /// Exact wire/configuration code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidConfig => "SESSION_REFERENCE_INVALID_CONFIG",
            Self::InvalidReference => "SESSION_REFERENCE_INVALID_REFERENCE",
            Self::SelfReference => "SESSION_REFERENCE_SELF_REFERENCE",
            Self::TooMany => "SESSION_REFERENCE_TOO_MANY",
            Self::ReadFailed => "SESSION_REFERENCE_READ_FAILED",
            Self::BudgetExceeded => "SESSION_REFERENCE_BUDGET_EXCEEDED",
            Self::Cancelled => "SESSION_REFERENCE_CANCELLED",
        }
    }
}

/// Typed session-reference failure suitable for host protocol error mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionReferenceError {
    pub message: String,
    pub code: SessionReferenceErrorCode,
    /// Lossless diagnostic representation of the causing value, when one exists.
    pub cause: Option<String>,
}

impl SessionReferenceError {
    pub fn new(message: impl Into<String>, code: SessionReferenceErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        code: SessionReferenceErrorCode,
        cause: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            cause: Some(cause.into()),
        }
    }

    pub fn invalid_config(message: impl Into<String>) -> Self {
        Self::new(message, SessionReferenceErrorCode::InvalidConfig)
    }

    pub fn invalid_reference(message: impl Into<String>) -> Self {
        Self::new(message, SessionReferenceErrorCode::InvalidReference)
    }
}

impl std::fmt::Display for SessionReferenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SessionReferenceError {}

fn is_safe_integer(value: i64) -> bool {
    value.abs() <= (1_i64 << 53) - 1
}

/// Resolve and validate configuration with the same direct-construction checks
/// as the TypeScript service.
pub fn resolve_config(config: Config) -> Result<ResolvedConfig, SessionReferenceError> {
    let resolved = ResolvedConfig {
        max_references: config.max_references.unwrap_or(MAX_REFERENCES),
        candidate_limit: config.candidate_limit.unwrap_or(DEFAULT_CANDIDATE_LIMIT),
        max_reference_bytes: config.max_reference_bytes,
        reference_context_fraction: config
            .reference_context_fraction
            .unwrap_or(DEFAULT_REFERENCE_CONTEXT_FRACTION),
    };
    for (name, value) in [
        ("maxReferences", Some(resolved.max_references)),
        ("candidateLimit", Some(resolved.candidate_limit)),
        ("maxReferenceBytes", resolved.max_reference_bytes),
    ] {
        if let Some(value) = value {
            if !is_safe_integer(value) || value <= 0 {
                return Err(SessionReferenceError::invalid_config(format!(
                    "session-reference: {name} must be a positive safe integer"
                )));
            }
        }
    }
    if resolved.max_references > MAX_REFERENCES {
        return Err(SessionReferenceError::invalid_config(format!(
            "session-reference: maxReferences must not exceed {MAX_REFERENCES}"
        )));
    }
    if !(resolved.reference_context_fraction >= 0.0 && resolved.reference_context_fraction <= 1.0) {
        return Err(SessionReferenceError::invalid_config(
            "session-reference: referenceContextFraction must be between zero and one",
        ));
    }
    Ok(resolved)
}
