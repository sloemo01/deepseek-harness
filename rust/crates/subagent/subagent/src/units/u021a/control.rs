//! Browser-facing request validation and stable prompt failure mapping.

use dsh_attachment_attachment::units::u009a::error::AttachmentError;
use dsh_core::ids::SessionId;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u021a::cancellation::AbortSignal;
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};

/// Structured Remote-compatible failure used by the control surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
}

impl RemoteError {
    pub fn new(code: &str, message: &str, details: Value, cause: Option<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.to_owned(),
            details,
            cause,
        }
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

fn validation_error(method: &str, issues: Vec<String>) -> RemoteError {
    RemoteError::new(
        "gateway/bad-request",
        &format!("invalid payload for {method}"),
        dsh_prelude::serde_json::json!({ "issues": issues }),
        None,
    )
}

/// Apply subagent payload checks stricter than generated branded-string codecs.
pub fn validate_control_request(method: &str, payload: &Value) -> Result<(), RemoteError> {
    let mut issues = Vec::new();
    let object = payload.as_object();
    if object.is_none() {
        issues.push("payload must be an object".to_owned());
    }
    if let Some(object) = object {
        let child_valid = object
            .get("childSessionId")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty());
        if !child_valid {
            issues.push("childSessionId must be a nonempty string".to_owned());
        }
        if method == "subagent.prompt" {
            match object.get("delivery").and_then(Value::as_str) {
                Some("queue" | "steer") => {}
                _ => issues.push("delivery must be \"queue\" or \"steer\"".to_owned()),
            }
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(validation_error(method, issues))
    }
}

/// Inputs to prompt-failure mapping; Rust callers classify their error at the boundary.
#[derive(Debug)]
pub enum PromptRejectionCause {
    Subagent(SubagentError),
    Attachment(AttachmentError),
    Other(String),
}

/// Refuse one continuation prompt without exposing provider detail.
pub fn reject_prompt(
    error: PromptRejectionCause,
    child_session_id: &SessionId,
    signal: &AbortSignal,
) -> RemoteError {
    let cancellation = signal.aborted()
        || matches!(
            &error,
            PromptRejectionCause::Subagent(subagent)
                if subagent.code == SubagentErrorCode::Cancelled
        );
    if cancellation {
        return RemoteError::new(
            "gateway/cancelled",
            "subagent prompt was cancelled",
            Value::Object(Default::default()),
            Some(error_message(&error)),
        );
    }
    match error {
        PromptRejectionCause::Attachment(error) => RemoteError::new(
            "subagent/attachment-invalid",
            &error.message,
            dsh_prelude::serde_json::json!({ "reason": error.code }),
            Some(error.message.clone()),
        ),
        PromptRejectionCause::Subagent(error) => match error.code {
            SubagentErrorCode::ModelDoesNotSupportImages => RemoteError::new(
                "subagent/attachment-invalid",
                &error.message,
                dsh_prelude::serde_json::json!({ "reason": error.code.as_str() }),
                Some(error.message.clone()),
            ),
            SubagentErrorCode::NotResumable => RemoteError::new(
                "subagent/not-resumable",
                "subagent cannot be resumed",
                dsh_prelude::serde_json::json!({ "childSessionId": child_session_id }),
                Some(error.message.clone()),
            ),
            SubagentErrorCode::Unauthorized => RemoteError::new(
                "subagent/unauthorized",
                "subagent membership in the active tree could not be verified",
                dsh_prelude::serde_json::json!({ "childSessionId": child_session_id }),
                Some(error.message.clone()),
            ),
            SubagentErrorCode::Draining
            | SubagentErrorCode::ActivationClosing
            | SubagentErrorCode::ActivationLimitReached
            | SubagentErrorCode::ContinuationUnavailable
            | SubagentErrorCode::PersistenceUnavailable => RemoteError::new(
                "subagent/delivery-unavailable",
                "subagent follow-up is temporarily unavailable",
                dsh_prelude::serde_json::json!({ "childSessionId": child_session_id }),
                Some(error.message.clone()),
            ),
            _ => RemoteError::new(
                "gateway/internal",
                "subagent prompt failed",
                Value::Object(Default::default()),
                Some(error.message),
            ),
        },
        PromptRejectionCause::Other(error) => RemoteError::new(
            "gateway/internal",
            "subagent prompt failed",
            Value::Object(Default::default()),
            Some(error),
        ),
    }
}

fn error_message(error: &PromptRejectionCause) -> String {
    match error {
        PromptRejectionCause::Subagent(error) => error.message.clone(),
        PromptRejectionCause::Attachment(error) => error.message.clone(),
        PromptRejectionCause::Other(error) => error.clone(),
    }
}
