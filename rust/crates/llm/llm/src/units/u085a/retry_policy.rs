//! Shared retry-policy configuration parsing and validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::LlmError;

pub const DEFAULT_MAX_RETRIES: u32 = 5;
pub const DEFAULT_INITIAL_DELAY_MS: u64 = 500;
pub const DEFAULT_MAX_DELAY_MS: u64 = 10_000;
pub const DEFAULT_JITTER_RATIO: f64 = 0.1;
pub const DEFAULT_RETRYABLE_CODES: &[&str] = &[
    "EMPTY_RESPONSE",
    "RATE_LIMIT",
    "SERVER",
    "TIMEOUT",
    "TRANSPORT",
];

/// Provider-independent retry-policy request.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetryPolicyOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jitter_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable_codes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

impl RetryPolicyOptions {
    pub fn json(value: &Value) -> Result<Self, LlmError> {
        let Some(object) = value.as_object() else {
            return Err(LlmError::new(
                "retry policy must be an object",
                "INVALID_CONFIG",
            ));
        };
        for key in object.keys() {
            if ![
                "maxRetries",
                "initialDelayMs",
                "maxDelayMs",
                "jitterRatio",
                "retryableCodes",
                "mode",
            ]
            .contains(&key.as_str())
            {
                return Err(LlmError::new(
                    format!("retry policy does not support setting \"{key}\""),
                    "INVALID_CONFIG",
                ));
            }
        }
        serde_json::from_value(value.clone()).map_err(|error| {
            LlmError::new(
                format!("retry policy is invalid: {error}"),
                "INVALID_CONFIG",
            )
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RetryMode {
    Normal,
    Always,
}

/// Validated retry policy used by turn execution.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRetryPolicy {
    pub max_retries: u32,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub jitter_ratio: f64,
    pub retryable_codes: Vec<String>,
    pub mode: RetryMode,
}

pub fn resolve_retry_policy(
    options: Option<&RetryPolicyOptions>,
) -> Result<ResolvedRetryPolicy, LlmError> {
    let empty = RetryPolicyOptions::default();
    let options = options.unwrap_or(&empty);
    let resolved = ResolvedRetryPolicy {
        max_retries: options.max_retries.unwrap_or(DEFAULT_MAX_RETRIES),
        initial_delay_ms: options.initial_delay_ms.unwrap_or(DEFAULT_INITIAL_DELAY_MS),
        max_delay_ms: options.max_delay_ms.unwrap_or(DEFAULT_MAX_DELAY_MS),
        jitter_ratio: options.jitter_ratio.unwrap_or(DEFAULT_JITTER_RATIO),
        retryable_codes: options.retryable_codes.clone().unwrap_or_else(|| {
            DEFAULT_RETRYABLE_CODES
                .iter()
                .map(|code| (*code).to_owned())
                .collect()
        }),
        mode: match options.mode.as_deref() {
            None | Some("normal") => RetryMode::Normal,
            Some("always") => RetryMode::Always,
            Some(_) => {
                return Err(LlmError::new(
                    "retry policy mode must be \"normal\" or \"always\"",
                    "INVALID_CONFIG",
                ));
            }
        },
    };
    for (key, value) in [
        ("initialDelayMs", resolved.initial_delay_ms),
        ("maxDelayMs", resolved.max_delay_ms),
    ] {
        if value == 0 {
            return Err(LlmError::new(
                format!("retry policy {key} must be a positive finite number"),
                "INVALID_CONFIG",
            ));
        }
    }
    if resolved.initial_delay_ms > resolved.max_delay_ms {
        return Err(LlmError::new(
            format!(
                "retry policy initialDelayMs must be less than or equal to maxDelayMs; got {} > {}",
                resolved.initial_delay_ms, resolved.max_delay_ms
            ),
            "INVALID_CONFIG",
        ));
    }
    if !(0.0..=1.0).contains(&resolved.jitter_ratio) {
        return Err(LlmError::new(
            format!(
                "retry policy jitterRatio must be in [0, 1]; got {}",
                resolved.jitter_ratio
            ),
            "INVALID_CONFIG",
        ));
    }
    if resolved.retryable_codes.is_empty() {
        return Err(LlmError::new(
            "retry policy retryableCodes must not be empty",
            "INVALID_CONFIG",
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for code in &resolved.retryable_codes {
        if code.is_empty() {
            return Err(LlmError::new(
                "retry policy retryableCodes entries must be non-empty strings",
                "INVALID_CONFIG",
            ));
        }
        if !seen.insert(code) {
            return Err(LlmError::new(
                format!("retry policy retryableCodes entry \"{code}\" is duplicated"),
                "INVALID_CONFIG",
            ));
        }
    }
    Ok(resolved)
}
