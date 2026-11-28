use std::time::{Duration, SystemTime};

use reqwest::{Response, header::RETRY_AFTER};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProviderErrorKind {
    #[error("invalid provider configuration")]
    Configuration,
    #[error("missing, invalid or rejected provider credential")]
    Auth,
    #[error("provider quota exhausted")]
    Quota,
    #[error("provider rate limit exceeded")]
    RateLimit,
    #[error("model context window exceeded")]
    ContextLength,
    #[error("provider rejected the request")]
    InvalidRequest,
    #[error("provider server failed")]
    Server,
    #[error("provider connection failed or stream ended before completion")]
    Network,
    #[error("provider timed out")]
    Timeout,
    #[error("provider returned a malformed stream")]
    Parse,
    #[error("provider completed without output")]
    EmptyResponse,
    #[error("provider request cancelled")]
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub status: Option<u16>,
    pub retry_after: Option<Duration>,
    pub message: String,
}

impl ProviderError {
    pub(super) fn new(kind: ProviderErrorKind) -> Self {
        Self {
            kind,
            status: None,
            retry_after: None,
            message: kind.to_string(),
        }
    }

    pub fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            ProviderErrorKind::RateLimit
                | ProviderErrorKind::Server
                | ProviderErrorKind::Network
                | ProviderErrorKind::Timeout
                | ProviderErrorKind::EmptyResponse
        )
    }

    pub(super) fn transport(error: reqwest::Error) -> Self {
        Self::new(if error.is_timeout() {
            ProviderErrorKind::Timeout
        } else if error.is_builder() {
            ProviderErrorKind::Configuration
        } else {
            ProviderErrorKind::Network
        })
    }

    pub(super) async fn http(mut response: Response) -> Self {
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| retry_after_at(value, SystemTime::now()));
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            if chunk.len() > 64 * 1024 - body.len() {
                break;
            }
            body.extend_from_slice(&chunk);
        }
        let envelope: Value = serde_json::from_slice(&body).unwrap_or_default();
        let kind = classify(Some(status), &envelope["error"]);
        Self {
            kind,
            status: Some(status),
            retry_after,
            message: envelope["error"]["message"]
                .as_str()
                .unwrap_or(&kind.to_string())
                .to_owned(),
        }
    }

    pub(super) fn in_band(error: &Value) -> Self {
        let kind = classify(None, error);
        let message = error["message"]
            .as_str()
            .unwrap_or(&kind.to_string())
            .to_owned();
        Self {
            kind,
            status: None,
            retry_after: None,
            message,
        }
    }
}

pub(super) fn retry_after_at(value: &str, now: SystemTime) -> Option<Duration> {
    value
        .parse::<f64>()
        .ok()
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .or_else(|| {
            httpdate::parse_http_date(value)
                .ok()?
                .duration_since(now)
                .ok()
        })
        .filter(|delay| !delay.is_zero())
}

pub(super) fn classify(status: Option<u16>, error: &Value) -> ProviderErrorKind {
    use ProviderErrorKind::*;
    let code = error["code"].as_str().unwrap_or_default();
    let kind = error["type"].as_str().unwrap_or_default();
    let message = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let has =
        |candidate| code.eq_ignore_ascii_case(candidate) || kind.eq_ignore_ascii_case(candidate);
    if matches!(status, Some(401 | 403))
        || [
            "authentication_error",
            "permission_error",
            "invalid_api_key",
        ]
        .into_iter()
        .any(has)
    {
        Auth
    } else if status == Some(402)
        || [
            "insufficient_quota",
            "quota_exceeded",
            "billing_hard_limit_reached",
        ]
        .into_iter()
        .any(has)
    {
        Quota
    } else if status == Some(429)
        || ["rate_limit_error", "rate_limit_exceeded"]
            .into_iter()
            .any(has)
    {
        RateLimit
    } else if ["context_length_exceeded", "context_window_exceeded"]
        .into_iter()
        .any(has)
        || [
            "maximum context length",
            "maximum context window",
            "context length exceeded",
            "context window exceeded",
            "too long for the model",
            "too long for this model",
        ]
        .iter()
        .any(|phrase| message.contains(phrase))
    {
        ContextLength
    } else if status == Some(408) || has("timeout") {
        Timeout
    } else if matches!(status, Some(500..=599))
        || ["api_error", "overloaded_error", "server_error"]
            .into_iter()
            .any(has)
    {
        Server
    } else if status.is_some()
        || ["invalid_request_error", "invalid_request"]
            .into_iter()
            .any(has)
    {
        InvalidRequest
    } else {
        Server
    }
}
