//! Error taxonomy, redaction, and diagnostic formatting for MCP.

use std::error::Error;
use std::fmt::{Display, Formatter};

/// Every local MCP failure code whose consumer action is instance-level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpLocalErrorCode {
    McpTimeout,
    McpCredentialNotFound,
    McpInstructionsTooLarge,
    McpToolRegistrationFailed,
    McpAuthorizationRequired,
    McpOauthFailed,
}

impl McpLocalErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::McpTimeout => "MCP_TIMEOUT",
            Self::McpCredentialNotFound => "MCP_CREDENTIAL_NOT_FOUND",
            Self::McpInstructionsTooLarge => "MCP_INSTRUCTIONS_TOO_LARGE",
            Self::McpToolRegistrationFailed => "MCP_TOOL_REGISTRATION_FAILED",
            Self::McpAuthorizationRequired => "MCP_AUTHORIZATION_REQUIRED",
            Self::McpOauthFailed => "MCP_OAUTH_FAILED",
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

/// Every tool/request failure code whose consumer action differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpToolErrorCode {
    McpToolError,
    McpUnsupportedTaskExecution,
    McpInvalidResult,
    McpConnectionClosed,
    McpTimeout,
    McpServerUnavailable,
    McpRequestFailed,
}

impl McpToolErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::McpToolError => "MCP_TOOL_ERROR",
            Self::McpUnsupportedTaskExecution => "MCP_UNSUPPORTED_TASK_EXECUTION",
            Self::McpInvalidResult => "MCP_INVALID_RESULT",
            Self::McpConnectionClosed => "MCP_CONNECTION_CLOSED",
            Self::McpTimeout => "MCP_TIMEOUT",
            Self::McpServerUnavailable => "MCP_SERVER_UNAVAILABLE",
            Self::McpRequestFailed => "MCP_REQUEST_FAILED",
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

/// Classify one failed MCP request. Explicit SDK classifications are supplied
/// by callers because the Rust bridge does not use the TypeScript SDK's error
/// classes; unknown failures remain `MCP_REQUEST_FAILED`.
pub fn mcp_request_error(
    detail: &str,
    operation: &str,
    classified: Option<McpToolErrorCode>,
    redact: Option<&dyn Fn(&str) -> String>,
) -> McpToolError {
    let message = format!("MCP {operation} failed: {detail}");
    let message = redact.map_or(message.clone(), |redact| redact(&message));
    McpToolError::new(
        message,
        classified.unwrap_or(McpToolErrorCode::McpRequestFailed),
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
}
