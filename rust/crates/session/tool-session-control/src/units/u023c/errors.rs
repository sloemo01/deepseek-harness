//! Error vocabulary mirroring the TypeScript tool and its dependency failures.

use serde_json::Value;
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Stable failure classifications callers can distinguish without parsing text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionMessageErrorCode {
    SelfTarget,
    Archived,
    SubagentOwned,
}

impl SessionMessageErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SelfTarget => "SESSION_MESSAGE_SELF",
            Self::Archived => "SESSION_MESSAGE_ARCHIVED",
            Self::SubagentOwned => "SESSION_MESSAGE_SUBAGENT_OWNED",
        }
    }
}

impl Display for SessionMessageErrorCode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Structured `{ name, code }` retained by the tool pipeline for Harness errors.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ErrorInfo {
    pub name: String,
    pub code: String,
}

/// Rejection before the target inbox accepted the message.
///
/// This is the Rust representation of the exported TypeScript
/// `SessionMessageError` class. Conversion into [`SessionControlError`]
/// preserves its Harness name, stable code, message, and optional cause.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionMessageError {
    pub message: String,
    pub code: SessionMessageErrorCode,
    pub cause: Option<Box<SessionControlError>>,
}

impl SessionMessageError {
    pub fn new(
        message: impl Into<String>,
        code: SessionMessageErrorCode,
        cause: Option<SessionControlError>,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            cause: cause.map(Box::new),
        }
    }
}

impl Display for SessionMessageError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SessionMessageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

/// A Remote failure produced by the Session controller.
///
/// The wire shape remains the controller's stable `code`, `message`, and
/// `details` triple. Equality intentionally includes details.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    pub details: Value,
}

impl RemoteError {
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn session_not_found(session_id: &str) -> Self {
        Self::new(
            "session/not-found",
            format!("session \"{session_id}\" not found"),
            serde_json::json!({ "sessionId": session_id }),
        )
    }
}

impl Display for RemoteError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for RemoteError {}

/// A cancellation reason carried by this unit's narrow AbortSignal facade.
///
/// ECMAScript permits an arbitrary reason. Rust needs a typed boundary, so the
/// facade preserves the two fields every pipeline consumer reads from the
/// canonical DOMException-shaped reason. Harness classification still comes
/// from `name == "AbortError"`, not from these strings alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbortReason {
    pub name: String,
    pub message: String,
}

impl AbortReason {
    pub fn new(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new("AbortError", message)
    }
}

impl Default for AbortReason {
    fn default() -> Self {
        Self::cancelled("This operation was aborted")
    }
}

/// Error thrown by `execute` before the outer tool pipeline normalizes it.
///
/// `harness_code` is present exactly for HarnessError-shaped failures. Plain
/// inbox failures and abort reasons intentionally have no code, matching the
/// TypeScript pipeline's decision to omit `error.info` for non-Harness values.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionControlError {
    pub name: String,
    pub message: String,
    pub harness_code: Option<String>,
    pub details: Option<Value>,
    pub violations: Vec<String>,
    pub cause: Option<Box<SessionControlError>>,
}

impl SessionControlError {
    fn new(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
            harness_code: None,
            details: None,
            violations: Vec::new(),
            cause: None,
        }
    }

    /// Invalid model-generated arguments (`ToolArgsError` in the oracle).
    pub fn invalid_arguments(violations: Vec<String>) -> Self {
        let mut error = Self::new(
            "ToolArgsError",
            format!("invalid arguments: {}", violations.join("; ")),
        );
        error.harness_code = Some("INVALID_ARGS".to_owned());
        error.violations = violations;
        error
    }

    /// Missing runtime context (`ToolContextUnavailableError` in the oracle).
    pub fn context_unavailable(message: impl Into<String>) -> Self {
        let mut error = Self::new("ToolContextUnavailableError", message);
        error.harness_code = Some("TOOL_CONTEXT_UNAVAILABLE".to_owned());
        error
    }

    /// One delivery rejection classified by `SESSION_MESSAGE_*`.
    pub fn session_message(
        message: impl Into<String>,
        code: SessionMessageErrorCode,
        cause: Option<SessionControlError>,
    ) -> Self {
        SessionMessageError::new(message, code, cause).into()
    }

    /// Preserve one controller failure unchanged at the tool boundary.
    pub fn remote(remote: &RemoteError) -> Self {
        let mut error = Self::new("RemoteError", remote.message.clone());
        error.harness_code = Some(remote.code.clone());
        error.details = Some(remote.details.clone());
        error
    }

    /// Convert an abort reason into the same unclassified thrown shape a
    /// DOMException has before pipeline cancellation normalization.
    pub fn abort(reason: &AbortReason) -> Self {
        Self::new(reason.name.clone(), reason.message.clone())
    }

    /// Preserve a synchronous inbox failure's display message. Rust errors do
    /// not carry a reliable class name across trait boundaries, so this uses
    /// the ordinary JavaScript `Error` presentation contract.
    pub fn inbox(message: impl Into<String>) -> Self {
        Self::new("Error", message)
    }

    pub fn code(&self) -> Option<&str> {
        self.harness_code.as_deref()
    }

    pub fn info(&self) -> Option<ErrorInfo> {
        self.harness_code.as_ref().map(|code| ErrorInfo {
            name: self.name.clone(),
            code: code.clone(),
        })
    }

    /// Whether the pipeline would treat this value as unclassified cancellation.
    pub fn is_unclassified_abort(&self) -> bool {
        self.harness_code.is_none() && self.name == "AbortError"
    }
}

impl Display for SessionControlError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SessionControlError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

impl From<SessionMessageError> for SessionControlError {
    fn from(value: SessionMessageError) -> Self {
        let mut error = Self::new("SessionMessageError", value.message);
        error.harness_code = Some(value.code.as_str().to_owned());
        error.cause = value.cause;
        error
    }
}

impl From<RemoteError> for SessionControlError {
    fn from(value: RemoteError) -> Self {
        Self::remote(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_error_shapes_match_the_tool_pipeline_contract() {
        let invalid = SessionControlError::invalid_arguments(vec![
            "message must contain non-whitespace text".to_owned(),
        ]);
        assert_eq!(invalid.name, "ToolArgsError");
        assert_eq!(invalid.code(), Some("INVALID_ARGS"));
        assert_eq!(
            invalid.message,
            "invalid arguments: message must contain non-whitespace text"
        );

        let remote = RemoteError::new("session/agent-busy", "busy", serde_json::json!({}));
        let wrapped = SessionControlError::session_message(
            "unavailable",
            SessionMessageErrorCode::SubagentOwned,
            Some(remote.into()),
        );
        assert_eq!(wrapped.code(), Some("SESSION_MESSAGE_SUBAGENT_OWNED"));
        assert_eq!(
            wrapped.cause.as_deref().and_then(|cause| cause.code()),
            Some("session/agent-busy")
        );
    }
}
