//! Normalize HTTP and in-band Messages errors into provider-neutral failures.

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;

use dsh_llm_llm::units::u085a::{
    LlmError, is_context_window_exceeded_error, is_quota_exceeded_error,
};

/// Read only provider error fields used by bounded Files recovery.
pub fn provider_error_detail(raw: &Value) -> String {
    let Some(error) = raw.get("error").and_then(Value::as_object) else {
        return String::new();
    };
    ["code", "type", "message"]
        .iter()
        .filter_map(|key| error.get(*key).and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Provider-requested wait, in milliseconds, for an HTTP retry.
pub fn retry_after_ms(headers: Option<&reqwest::header::HeaderMap>) -> Option<f64> {
    let retry = headers?.get("retry-after")?.to_str().ok()?;
    let delay = if Regex::new(r"^\d+(?:\.\d+)?$")
        .expect("static retry regex")
        .is_match(retry)
    {
        retry.parse::<f64>().ok()? * 1000.0
    } else {
        let parsed = DateTime::parse_from_rfc2822(retry)
            .or_else(|_| DateTime::parse_from_rfc3339(retry))
            .or_else(|_| DateTime::parse_from_str(retry, "%A, %d-%b-%y %H:%M:%S GMT"))
            .or_else(|_| DateTime::parse_from_str(retry, "%a %b %e %H:%M:%S %Y"))
            .ok()?
            .with_timezone(&Utc);
        parsed.timestamp_millis() as f64 - now_ms()
    };
    (delay.is_finite() && delay > 0.0).then_some(delay)
}

/// Classify a provider error without trusting arbitrary response fields.
pub fn provider_error(
    raw: &Value,
    status: Option<u16>,
    headers: Option<&reqwest::header::HeaderMap>,
) -> LlmError {
    let error = raw
        .as_object()
        .and_then(|envelope| envelope.get("error"))
        .and_then(Value::as_object);
    let message = error
        .and_then(|fields| fields.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "DeepSeek Messages request failed ({})",
                status
                    .map(|status| status.to_string())
                    .unwrap_or_else(|| "stream error".into())
            )
        });
    let kind = error
        .and_then(|fields| fields.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let provider_code = error
        .and_then(|fields| fields.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let detail = format!("{kind} {provider_code} {message}");
    let code = if matches!(status, Some(401 | 403))
        || matches!(kind, "authentication_error" | "permission_error")
    {
        "AUTH".to_owned()
    } else if is_quota_exceeded_error(&detail) || status == Some(402) {
        "QUOTA".into()
    } else if status == Some(429) || kind == "rate_limit_error" {
        "RATE_LIMIT".into()
    } else if is_context_window_exceeded_error(&detail) {
        "CONTEXT_WINDOW_EXCEEDED".into()
    } else if matches!(status, Some(400 | 413)) || kind == "invalid_request_error" {
        "INVALID_REQUEST".into()
    } else if status.is_some_and(|status| status >= 500)
        || matches!(kind, "api_error" | "overloaded_error")
    {
        "SERVER".into()
    } else {
        match status {
            None => "SERVER".into(),
            Some(status) => format!("HTTP_{status}"),
        }
    };
    let mut failure = LlmError::new(message, code);
    if let Some(status) = status {
        failure = failure.status(status);
    }
    let id = ["request-id", "x-request-id", "x-deepseek-request-id"]
        .iter()
        .find_map(|name| headers.and_then(|headers| headers.get(*name)))
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty());
    if let Some(id) = id {
        failure = failure.request_id(id);
    }
    if let Some(delay) = retry_after_ms(headers) {
        failure = failure.provider_retry_after_ms(delay);
    }
    failure
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_statuses_and_types() {
        for (status, kind, expected) in [
            (Some(401), "", "AUTH"),
            (Some(402), "", "QUOTA"),
            (Some(429), "", "RATE_LIMIT"),
            (Some(400), "", "INVALID_REQUEST"),
            (Some(413), "", "INVALID_REQUEST"),
            (Some(503), "", "SERVER"),
            (Some(404), "", "HTTP_404"),
            (None, "authentication_error", "AUTH"),
            (None, "rate_limit_error", "RATE_LIMIT"),
            (None, "invalid_request_error", "INVALID_REQUEST"),
            (None, "", "SERVER"),
        ] {
            let raw = json!({"error":{"type":kind}});
            assert_eq!(provider_error(&raw, status, None).failure.code, expected);
        }
        assert_eq!(
            provider_error(
                &json!({"error":{"message":"insufficient balance"}}),
                Some(400),
                None
            )
            .failure
            .code,
            "QUOTA"
        );
        assert_eq!(
            provider_error(
                &json!({"error":{"message":"maximum context length exceeded"}}),
                Some(400),
                None
            )
            .failure
            .code,
            "CONTEXT_WINDOW_EXCEEDED"
        );
    }

    #[test]
    fn retains_identity_and_retry_delay() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("retry-after", "2".parse().unwrap());
        headers.insert("request-id", "r1".parse().unwrap());
        let error = provider_error(&Value::Null, Some(429), Some(&headers));
        assert_eq!(error.failure.request_id.as_deref(), Some("r1"));
        assert_eq!(error.failure.provider_retry_after_ms, Some(2000.0));
    }
}
