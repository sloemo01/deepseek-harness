//! Provider-owned request-retry policy validation and resolution.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::error::DEFAULT_RETRYABLE_CODES;

pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_MAX_RETRIES: u64 = 5;
pub const DEFAULT_INITIAL_DELAY_MS: u64 = 500;
pub const DEFAULT_MAX_DELAY_MS: u64 = 10_000;
pub const DEFAULT_JITTER_RATIO: f64 = 0.1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode")]
pub enum RetryPolicyConfig {
    #[serde(rename = "normal")]
    Normal {
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "maxRetries")]
        max_retries: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "retryableCodes")]
        retryable_codes: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
    #[serde(rename = "always")]
    Always {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackoffConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_delay_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_delay_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedRetryPolicy {
    Normal {
        max_retries: u64,
        retryable_codes: Vec<String>,
        backoff: ResolvedRetryBackoff,
    },
    Always { backoff: ResolvedRetryBackoff },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedRetryBackoff {
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub jitter_ratio: f64,
}

impl ResolvedRetryPolicy {
    pub fn backoff(&self) -> ResolvedRetryBackoff {
        match self {
            Self::Normal { backoff, .. } | Self::Always { backoff } => *backoff,
        }
    }

    /// Whether the failure code is eligible at zero-based retry ordinal `retry`.
    pub fn permits(&self, failure_code: &str, retry: u64) -> bool {
        match self {
            Self::Always { .. } => true,
            Self::Normal { max_retries, retryable_codes, .. } => {
                retry < *max_retries && retryable_codes.iter().any(|code| code == failure_code)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct RetryPolicyError(pub String);

impl std::fmt::Display for RetryPolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}

fn resolve_backoff(config: Option<BackoffConfig>, path: &str) -> Result<ResolvedRetryBackoff, RetryPolicyError> {
    let initial_delay_ms = config.and_then(|config| config.initial_delay_ms).unwrap_or(DEFAULT_INITIAL_DELAY_MS);
    let max_delay_ms = config.and_then(|config| config.max_delay_ms).unwrap_or(DEFAULT_MAX_DELAY_MS);
    let jitter_ratio = config.and_then(|config| config.jitter_ratio).unwrap_or(DEFAULT_JITTER_RATIO);
    if initial_delay_ms == 0 || initial_delay_ms > MAX_TIMER_DELAY_MS {
        return Err(RetryPolicyError(format!("{path}.initialDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}")));
    }
    if max_delay_ms == 0 || max_delay_ms > MAX_TIMER_DELAY_MS {
        return Err(RetryPolicyError(format!("{path}.maxDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}")));
    }
    if initial_delay_ms > max_delay_ms {
        return Err(RetryPolicyError(format!("{path}.initialDelayMs must be less than or equal to maxDelayMs")));
    }
    if !jitter_ratio.is_finite() || !(0.0..=1.0).contains(&jitter_ratio) {
        return Err(RetryPolicyError(format!("{path}.jitterRatio must be between 0 and 1")));
    }
    Ok(ResolvedRetryBackoff { initial_delay_ms, max_delay_ms, jitter_ratio })
}

/// Validate, default, and detach one provider-owned retry policy.
pub fn resolve_retry_policy(config: Option<&RetryPolicyConfig>, path: &str) -> Result<ResolvedRetryPolicy, RetryPolicyError> {
    let Some(config) = config else {
        return Ok(ResolvedRetryPolicy::Normal {
            max_retries: DEFAULT_MAX_RETRIES,
            retryable_codes: DEFAULT_RETRYABLE_CODES.iter().map(|code| (*code).to_owned()).collect(),
            backoff: resolve_backoff(None, &format!("{path}.backoff"))?,
        });
    };
    match config {
        RetryPolicyConfig::Normal { max_retries, retryable_codes, backoff } => {
            let max_retries = max_retries.unwrap_or(DEFAULT_MAX_RETRIES);
            let retryable_codes = retryable_codes.clone().unwrap_or_else(|| DEFAULT_RETRYABLE_CODES.iter().map(|code| (*code).to_owned()).collect());
            if retryable_codes.is_empty() {
                return Err(RetryPolicyError(format!("{path}.retryableCodes must not be empty")));
            }
            if retryable_codes.iter().any(|code| code.is_empty()) {
                return Err(RetryPolicyError(format!("{path}.retryableCodes must contain only non-empty strings")));
            }
            let mut unique = std::collections::HashSet::new();
            if retryable_codes.iter().any(|code| !unique.insert(code)) {
                return Err(RetryPolicyError(format!("{path}.retryableCodes must not contain duplicates")));
            }
            Ok(ResolvedRetryPolicy::Normal {
                max_retries,
                retryable_codes,
                backoff: resolve_backoff(*backoff, &format!("{path}.backoff"))?,
            })
        }
        RetryPolicyConfig::Always { backoff } => Ok(ResolvedRetryPolicy::Always {
            backoff: resolve_backoff(*backoff, &format!("{path}.backoff"))?,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_oracle() {
        let policy = resolve_retry_policy(None, "provider.retry").unwrap();
        assert!(policy.permits("RATE_LIMIT", 4));
        assert!(!policy.permits("RATE_LIMIT", 5));
        assert!(!policy.permits("AUTH", 0));
    }

    #[test]
    fn duplicate_codes_are_rejected() {
        let config = RetryPolicyConfig::Normal {
            max_retries: None,
            retryable_codes: Some(vec!["X".into(), "X".into()]),
            backoff: None,
        };
        assert!(resolve_retry_policy(Some(&config), "retry").is_err());
    }
}
