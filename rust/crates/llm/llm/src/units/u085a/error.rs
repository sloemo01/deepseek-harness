//! LLM failure codes, typed errors, and provider wording classifiers.

use super::types::LlmFailure;

pub const CONTEXT_WINDOW_EXCEEDED_CODE: &str = "CONTEXT_WINDOW_EXCEEDED";
pub const QUOTA_EXCEEDED_CODE: &str = "QUOTA";
pub const ACCOUNT_QUOTA_EXCEEDED_CODE: &str = "ACCOUNT_QUOTA";
pub const EMPTY_RESPONSE_CODE: &str = "EMPTY_RESPONSE";
pub const INVALID_CREDENTIAL_CODE: &str = "INVALID_CREDENTIAL";
pub const IMAGE_OFFLOAD_REQUIRED_CODE: &str = "IMAGE_OFFLOAD_REQUIRED";

pub const RETRY_CODE_CHOICES: &[&str] = &[
    "EMPTY_RESPONSE",
    "MALFORMED_RESPONSE",
    "QUOTA",
    "RATE_LIMIT",
    "SERVER",
    "STREAM_CLOSED",
    "TIMEOUT",
    "TRANSPORT",
];

pub const DEFAULT_RETRYABLE_CODES: &[&str] = &[
    "EMPTY_RESPONSE",
    "RATE_LIMIT",
    "SERVER",
    "TIMEOUT",
    "TRANSPORT",
];

/// Typed error for LLM-related failures, carrying serializable provider facts.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{failure}{}", cause.as_deref().map(|cause| format!(": {cause}")).unwrap_or_default())]
pub struct LlmError {
    pub failure: LlmFailure,
    pub cause: Option<String>,
}

impl LlmError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Result<Self, LlmErrorValidation> {
        let failure = LlmFailure::new(message, code);
        validate_failure(&failure)?;
        Ok(Self { failure, cause: None })
    }

    pub fn from_failure(failure: LlmFailure) -> Result<Self, LlmErrorValidation> {
        validate_failure(&failure)?;
        Ok(Self { failure, cause: None })
    }

    pub fn with_status(mut self, status: u16) -> Result<Self, LlmErrorValidation> {
        if !(100..=599).contains(&status) {
            return Err(LlmErrorValidation::InvalidStatus);
        }
        self.failure.status = Some(status);
        Ok(self)
    }

    pub fn with_cause(mut self, cause: impl Into<String>) -> Self {
        self.cause = Some(cause.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LlmErrorValidation {
    #[error("LlmError message must be a non-empty string")]
    EmptyMessage,
    #[error("LlmError code must be a non-empty string")]
    EmptyCode,
    #[error("LlmError status must be an integer from 100 through 599")]
    InvalidStatus,
    #[error("LlmError providerRetryAfterMs must be a positive finite number")]
    InvalidRetryAfter,
    #[error("LlmError requestId must be a non-empty string")]
    InvalidRequestId,
}

fn validate_failure(failure: &LlmFailure) -> Result<(), LlmErrorValidation> {
    if failure.message.is_empty() { return Err(LlmErrorValidation::EmptyMessage); }
    if failure.code.is_empty() { return Err(LlmErrorValidation::EmptyCode); }
    if let Some(status) = failure.status {
        if !(100..=599).contains(&status) { return Err(LlmErrorValidation::InvalidStatus); }
    }
    if failure.provider_retry_after_ms.is_some_and(|value| !value.is_finite() || value <= 0.0) {
        return Err(LlmErrorValidation::InvalidRetryAfter);
    }
    if failure.request_id.as_ref().is_some_and(|id| id.as_str().is_empty()) {
        return Err(LlmErrorValidation::InvalidRequestId);
    }
    Ok(())
}

fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    haystack.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

/// Recognize context-overflow wording used by OpenAI-compatible providers and adapters.
pub fn is_context_window_exceeded_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    let structured = ["context length", "context window", "context_length", "context_window"].iter().any(|prefix| {
        lower.contains(prefix) && (lower.contains("exceed") || lower.contains("overflow") || lower.contains("limit"))
    });
    structured
        || (lower.contains("maximum context length") || lower.contains("max context length"))
        || (["request", "prompt", "input", "message"].iter().any(|word| lower.contains(word))
            && (lower.contains("too large") || lower.contains("too long"))
            && (lower.contains("context") || lower.contains("model")))
        || (lower.contains("exceed") && lower.contains("context"))
}

/// Recognize terminal account quota, balance, credit, budget, or usage-limit wording.
pub fn is_quota_exceeded_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    (lower.contains("insufficient") && (lower.contains("quota") || lower.contains("balance") || lower.contains("credit")))
        || ((lower.contains("quota") || lower.contains("usage limit") || lower.contains("usage_limit"))
            && (lower.contains("exceeded") || lower.contains("exhausted") || lower.contains("reached")))
        || (lower.contains("exceed") && lower.contains("quota"))
        || ((lower.contains("balance") || lower.contains("credit")) && (lower.contains("exhausted") || lower.contains("depleted")))
        || (lower.contains("out of") && (lower.contains("credit") || lower.contains("budget")))
}

/// Diagnostic rendering of an error chain. Rust errors do not share JS's
/// arbitrary cause object graph, so this accepts pre-rendered chain segments.
pub fn error_chain(messages: &[impl AsRef<str>]) -> String {
    let mut output = String::new();
    for message in messages {
        let message = message.as_ref();
        if message.is_empty() || output.contains(message) { continue; }
        if !output.is_empty() { output.push_str(": "); }
        output.push_str(message);
    }
    output
}

pub fn failure_is_retry_choice(code: &str) -> bool {
    RETRY_CODE_CHOICES.contains(&code)
}

pub fn is_context_or_quota_code(code: &str) -> bool {
    contains_case_insensitive(code, CONTEXT_WINDOW_EXCEEDED_CODE) || contains_case_insensitive(code, QUOTA_EXCEEDED_CODE)
}
