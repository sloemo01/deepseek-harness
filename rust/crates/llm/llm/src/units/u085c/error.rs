//! LLM failure taxonomy, validation, and diagnostic classification.

use std::error::Error;
use std::fmt::{Display, Formatter};

use regex::Regex;

use crate::units::u085b::types::LlmFailure;

pub const EMPTY_RESPONSE_CODE: &str = "EMPTY_RESPONSE";
pub const CONTEXT_WINDOW_EXCEEDED_CODE: &str = "CONTEXT_WINDOW_EXCEEDED";
pub const QUOTA_EXCEEDED_CODE: &str = "QUOTA";
pub const ACCOUNT_QUOTA_EXCEEDED_CODE: &str = "ACCOUNT_QUOTA";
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

/// Structured provider facts and optional cause accepted by `LlmError`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LlmErrorOptions {
    pub status: Option<f64>,
    pub provider_retry_after_ms: Option<f64>,
    pub request_id: Option<crate::units::u085b::types::ProviderRequestId>,
    pub offload_images: Option<f64>,
    pub cause: Option<String>,
}

/// Typed error for LLM-related failures, carrying serializable provider facts.
#[derive(Clone, Debug)]
pub struct LlmError {
    pub failure: LlmFailure,
    pub cause: Option<String>,
}

impl LlmError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        let failure = LlmFailure::new(message, code);
        assert!(
            !failure.message.is_empty(),
            "LlmError message must be a non-empty string"
        );
        assert!(
            !failure.code.is_empty(),
            "LlmError code must be a non-empty string"
        );
        Self {
            failure,
            cause: None,
        }
    }

    pub fn with_options(
        message: impl Into<String>,
        code: impl Into<String>,
        options: LlmErrorOptions,
    ) -> Self {
        let mut failure = LlmFailure::new(message, code);
        failure.status = options.status;
        failure.provider_retry_after_ms = options.provider_retry_after_ms;
        failure.request_id = options.request_id;
        failure.offload_images = options.offload_images;
        let mut error = Self::with_failure(failure);
        error.cause = options.cause;
        error
    }

    pub fn with_failure(failure: LlmFailure) -> Self {
        assert!(
            !failure.message.is_empty(),
            "LlmError message must be a non-empty string"
        );
        assert!(
            !failure.code.is_empty(),
            "LlmError code must be a non-empty string"
        );
        if let Some(status) = failure.status {
            assert!(
                status.fract() == 0.0 && (100.0..=599.0).contains(&status),
                "LlmError status must be an integer from 100 through 599"
            )
        }
        if let Some(delay) = failure.provider_retry_after_ms {
            assert!(
                delay.is_finite() && delay > 0.0,
                "LlmError providerRetryAfterMs must be a positive finite number"
            )
        }
        if let Some(request_id) = &failure.request_id {
            assert!(
                !request_id.is_empty(),
                "LlmError requestId must be a non-empty string"
            )
        }
        Self {
            failure,
            cause: None,
        }
    }

    pub fn status(mut self, status: f64) -> Self {
        self.failure.status = Some(status);
        self
    }
    pub fn provider_retry_after_ms(mut self, delay: f64) -> Self {
        self.failure.provider_retry_after_ms = Some(delay);
        self
    }
    pub fn request_id(mut self, id: impl Into<String>) -> Self {
        self.failure.request_id = Some(id.into());
        self
    }
    pub fn offload_images(mut self, count: f64) -> Self {
        self.failure.offload_images = Some(count);
        self
    }

    pub fn code(&self) -> &str {
        &self.failure.code
    }

    pub fn message(&self) -> &str {
        &self.failure.message
    }
}

impl Display for LlmError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.cause {
            Some(cause) if cause != &self.failure.message => {
                write!(f, "{}: {cause}", self.failure.message)
            }
            _ => f.write_str(&self.failure.message),
        }
    }
}
impl Error for LlmError {}

/// Normalize an arbitrary adapter-side error value into serializable provider facts.
pub fn normalize_llm_failure(value: &(dyn std::error::Error + 'static)) -> LlmFailure {
    if let Some(llm) = value.downcast_ref::<LlmError>() {
        return llm.failure.clone();
    }
    LlmFailure::new(value.to_string(), "UNKNOWN")
}

fn matches_any(detail: &str, patterns: &[&str]) -> bool {
    patterns
        .iter()
        .any(|pattern| Regex::new(pattern).is_ok_and(|re| re.is_match(detail)))
}

/// Recognize context-overflow wording used by OpenAI-compatible providers.
pub fn is_context_window_exceeded_error(detail: &str) -> bool {
    matches_any(
        detail,
        &[
            r"(?i)(?:^|[^a-z0-9])context[\s_-](?:length|window)[\s_-](?:exceed(?:ed|s)?|overflow(?:ed)?|limit[\s_-]exceeded)(?:$|[^a-z0-9])",
            r"(?i)\b(?:maximum|max)(?:\s+(?:allowed|supported))?\s+context\s+(?:length|window)\b",
            r"(?i)\b(?:request|prompt|input|messages?)\s+(?:is\s+|are\s+)?too\s+(?:large|long)\s+for\s+(?:(?:this|the)\s+)?(?:model(?:'s)?\s+)?context(?:\s+window)?\b",
            r"(?i)\b(?:input|prompt|request)\s+(?:is\s+)?too\s+(?:long|large)\s+for\s+(?:this|the)\s+model\b",
            r"(?i)\b(?:input|prompt|request|messages?)\b.{0,40}\b(?:exceed(?:s|ed)?|overflows?|is\s+larger\s+than)\b.{0,40}\b(?:the\s+)?(?:model(?:'s)?\s+)?context(?:\s+(?:length|window))?\b",
        ],
    )
}

/// Recognize terminal account quota, balance, credit, budget, or usage-limit wording.
pub fn is_quota_exceeded_error(detail: &str) -> bool {
    matches_any(
        detail,
        &[
            r"(?i)\binsufficient[\s_-]+(?:quota|balance|credits?)\b",
            r"(?i)\b(?:quota|usage[\s_-]+limit)[\s_-]+(?:exceeded|exhausted|reached)\b",
            r"(?i)\bexceed(?:ed|s)?[\s_-]+(?:(?:your|the)[\s_-]+)?(?:current[\s_-]+)?quota\b",
            r"(?i)\b(?:balance|credits?)[\s_-]+(?:exhausted|depleted)\b",
            r"(?i)\bout[\s_-]+of[\s_-]+(?:credits?|budget)\b",
        ],
    )
}

/// Render an error with its cause chain for diagnostics.
pub fn error_chain(value: &(dyn std::error::Error + 'static)) -> String {
    let mut out = value.to_string();
    let mut source = value.source();
    while let Some(error) = source {
        let text = error.to_string();
        if text != out && !out.ends_with(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        source = error.source();
    }
    out
}
