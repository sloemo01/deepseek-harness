//! Exact MCP failure taxonomy and diagnostic/redaction helpers used by the
//! oracle files in this unit. This mirrors `diagnostic.ts` closely enough for
//! the probe, tool bridge, and OAuth state machine; SDK-class recognition is
//! represented by explicit [`McpToolErrorCode`] classifications at native
//! transport boundaries.

use std::error::Error;
use std::fmt::{Display, Formatter};

use super::types::McpAuthorizationReason;

/// Every local MCP failure code whose consumer action is instance-level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpLocalErrorCode {
    ConnectionClosed,
    Timeout,
    CredentialsUnavailable,
    CredentialNotFound,
    InstructionsTooLarge,
    ToolRegistrationFailed,
    AuthorizationRequired,
    OAuthFailed,
}

impl McpLocalErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConnectionClosed => "MCP_CONNECTION_CLOSED",
            Self::Timeout => "MCP_TIMEOUT",
            Self::CredentialsUnavailable => "MCP_CREDENTIALS_UNAVAILABLE",
            Self::CredentialNotFound => "MCP_CREDENTIAL_NOT_FOUND",
            Self::InstructionsTooLarge => "MCP_INSTRUCTIONS_TOO_LARGE",
            Self::ToolRegistrationFailed => "MCP_TOOL_REGISTRATION_FAILED",
            Self::AuthorizationRequired => "MCP_AUTHORIZATION_REQUIRED",
            Self::OAuthFailed => "MCP_OAUTH_FAILED",
        }
    }
}

/// Local failure whose message contains no expanded configuration or upstream text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpLocalError {
    pub message: String,
    pub code: McpLocalErrorCode,
}

impl McpLocalError {
    pub fn new(message: impl Into<String>, code: McpLocalErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl Display for McpLocalError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for McpLocalError {}

/// Safe authorization failure with no upstream messages or token values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationRequired {
    pub reason: McpAuthorizationReason,
    pub error: McpLocalError,
}

impl McpAuthorizationRequired {
    pub fn new(reason: McpAuthorizationReason) -> Self {
        Self {
            reason,
            error: McpLocalError::new(
                format!(
                    "MCP OAuth requires authorization: {}",
                    authorization_reason_text(reason)
                ),
                McpLocalErrorCode::AuthorizationRequired,
            ),
        }
    }
}

fn authorization_reason_text(reason: McpAuthorizationReason) -> &'static str {
    match reason {
        McpAuthorizationReason::Missing => "missing",
        McpAuthorizationReason::Expired => "expired",
        McpAuthorizationReason::Binding => "binding",
        McpAuthorizationReason::Rejected => "rejected",
        McpAuthorizationReason::Scope => "scope",
    }
}

/// Every tool/request failure code whose consumer action differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpToolErrorCode {
    ToolError,
    UnsupportedTaskExecution,
    InvalidResult,
    ConnectionClosed,
    Timeout,
    ServerUnavailable,
    RequestFailed,
}

impl McpToolErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToolError => "MCP_TOOL_ERROR",
            Self::UnsupportedTaskExecution => "MCP_UNSUPPORTED_TASK_EXECUTION",
            Self::InvalidResult => "MCP_INVALID_RESULT",
            Self::ConnectionClosed => "MCP_CONNECTION_CLOSED",
            Self::Timeout => "MCP_TIMEOUT",
            Self::ServerUnavailable => "MCP_SERVER_UNAVAILABLE",
            Self::RequestFailed => "MCP_REQUEST_FAILED",
        }
    }
}

/// Failure of one MCP tool or resource request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolError {
    pub message: String,
    pub code: McpToolErrorCode,
}

impl McpToolError {
    pub fn new(message: impl Into<String>, code: McpToolErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl Display for McpToolError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for McpToolError {}

/// Registration failed after the prior generation was removed and partial
/// registrations were rolled back.
pub fn tool_registration_error() -> McpLocalError {
    McpLocalError::new(
        "MCP tool registration failed",
        McpLocalErrorCode::ToolRegistrationFailed,
    )
}

/// Placeholder written in place of a known secret value.
pub const REDACTED: &str = "[redacted]";

/// Replace every occurrence of known secret values, longest first so a secret
/// that contains another is replaced whole.
pub fn redact_secrets<'a>(text: &str, secrets: impl IntoIterator<Item = &'a str>) -> String {
    let mut secrets = secrets
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .collect::<Vec<_>>();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut out = text.to_owned();
    for secret in secrets {
        out = out.replace(secret, REDACTED);
    }
    out
}

/// Flatten a displayable error chain into `outer, cause: inner, …`.
pub fn describe_error(error: &(dyn Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut current = error.source();
    while let Some(source) = current {
        out.push_str(", cause: ");
        out.push_str(&source.to_string());
        current = source.source();
    }
    out
}

/// Format a caught non-error value or error display string. Rust transports
/// already normalize their failures to strings at the process/wire boundary.
pub fn describe_message(message: impl Display) -> String {
    message.to_string()
}

/// Classify one failed MCP request. Native transport implementations provide
/// the SDK-equivalent classification explicitly; unknown failures remain
/// `MCP_REQUEST_FAILED`.
pub fn mcp_request_error(
    detail: &str,
    operation: &str,
    classified: Option<McpToolErrorCode>,
    redact: Option<&dyn Fn(&str) -> String>,
) -> McpToolError {
    let message = format!("MCP {operation} failed: {detail}");
    McpToolError::new(
        redact.map_or_else(|| message.clone(), |redact| redact(&message)),
        classified.unwrap_or(McpToolErrorCode::RequestFailed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_uses_longest_secret_first() {
        assert_eq!(
            redact_secrets("abcdef abc", ["abc", "abcdef"]),
            "[redacted] [redacted]"
        );
    }

    #[test]
    fn authorization_messages_are_safe_and_actionable() {
        assert_eq!(
            McpAuthorizationRequired::new(McpAuthorizationReason::Scope)
                .error
                .message,
            "MCP OAuth requires authorization: scope"
        );
    }
}
