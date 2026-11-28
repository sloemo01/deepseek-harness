//! Migration unit `u089a`: local retry decisions, cancellable waits, and retry event facts.

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::{LlmFailure, ResolvedRetryPolicy, RetryMode};

/// Exact local jittered exponential retry delay.
pub fn local_delay(config: &ResolvedRetryPolicy, retry: u32, random: impl FnOnce() -> f64) -> u64 {
    let exponent = retry.saturating_sub(1).min(1024);
    let exponential = (config.initial_delay_ms as u128)
        .saturating_mul(1u128 << exponent.min(63))
        .min(config.max_delay_ms as u128) as f64;
    let jitter = 1.0 - config.jitter_ratio + 2.0 * config.jitter_ratio * random();
    (exponential * jitter)
        .min(config.max_delay_ms as f64)
        .round() as u64
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmRetryEventData {
    pub provider: String,
    pub model: String,
    pub retry: u32,
    pub delay_ms: u64,
    pub failure: LlmFailure,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_delay_ms: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmRetryStartedEventData {
    pub provider: String,
    pub model: String,
    pub retry: u32,
}

/// Exact state keys used to fold repeated retry events.
pub fn retry_policy_key(policy: &ResolvedRetryPolicy) -> String {
    match policy.mode {
        RetryMode::Normal => serde_json::json!({
            "mode":"normal",
            "maxRetries":policy.max_retries,
            "initialDelayMs":policy.initial_delay_ms,
            "maxDelayMs":policy.max_delay_ms,
            "jitterRatio":policy.jitter_ratio,
            "retryableCodes":policy.retryable_codes,
        })
        .to_string(),
        RetryMode::Always => serde_json::json!({
            "mode":"always",
            "initialDelayMs":policy.initial_delay_ms,
            "maxDelayMs":policy.max_delay_ms,
            "jitterRatio":policy.jitter_ratio,
        })
        .to_string(),
    }
}

pub fn retry_state_key(provider: &str, policy: &ResolvedRetryPolicy) -> String {
    serde_json::json!([provider, retry_policy_key(policy)]).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub enum RetryDecision {
    NoRetry,
    Retry {
        delay_ms: u64,
        provider_delay_ms: Option<f64>,
    },
}

/// Resolve whether one failure receives another attempt and which delay governs the wait.
pub fn retry_decision(
    policy: &ResolvedRetryPolicy,
    failure: &LlmFailure,
    retry: u32,
    random: impl FnOnce() -> f64,
) -> RetryDecision {
    let provider_delay = failure
        .provider_retry_after_ms
        .filter(|delay| delay.is_finite() && *delay > 0.0);
    if policy.mode == RetryMode::Normal {
        if retry > policy.max_retries {
            return RetryDecision::NoRetry;
        }
        if !policy
            .retryable_codes
            .iter()
            .any(|code| code == &failure.code)
        {
            return RetryDecision::NoRetry;
        }
        if provider_delay.is_some_and(|delay| delay > policy.max_delay_ms as f64) {
            return RetryDecision::NoRetry;
        }
    }
    let delay_ms = if policy.mode == RetryMode::Always && provider_delay.is_some() {
        provider_delay
            .unwrap()
            .ceil()
            .min(policy.max_delay_ms as f64) as u64
    } else {
        local_delay(policy, retry, random)
    };
    RetryDecision::Retry {
        delay_ms,
        provider_delay_ms: provider_delay,
    }
}

/// Wait for a retry delay; cancellation wins immediately and no retry-start event may be emitted.
pub async fn wait_for_retry(delay_ms: u64, cancellation: Option<&CancellationToken>) -> bool {
    let sleep = tokio::time::sleep(std::time::Duration::from_millis(delay_ms));
    match cancellation {
        None => {
            sleep.await;
            true
        }
        Some(token) => tokio::select! {
            _ = sleep => true,
            _ = token.cancelled() => false,
        },
    }
}

/// Event facts are committed in order by callers: durable `llm/retry` before wait,
/// `llm/retry-started` only after the wait completes successfully.
pub fn retry_event(
    provider: &str,
    model: &str,
    retry: u32,
    failure: &LlmFailure,
    delay_ms: u64,
) -> LlmRetryEventData {
    LlmRetryEventData {
        provider: provider.into(),
        model: model.into(),
        retry,
        delay_ms,
        failure: failure.clone(),
        provider_delay_ms: failure.provider_retry_after_ms,
    }
}

pub fn retry_started_event(provider: &str, model: &str, retry: u32) -> LlmRetryStartedEventData {
    LlmRetryStartedEventData {
        provider: provider.into(),
        model: model.into(),
        retry,
    }
}
