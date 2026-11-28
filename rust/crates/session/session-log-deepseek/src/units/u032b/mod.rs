//! DeepSeek session log upload batching and secret scrubbing.
//!
//! Ported from `packages/session/session-log-deepseek/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DeepSeekSessionLogConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub max_batch_events: usize,
    pub redact_secrets: bool,
}

impl Default for DeepSeekSessionLogConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            max_batch_events: 100,
            redact_secrets: true,
        }
    }
}

/// Scrub common API key / bearer token patterns before log upload.
pub fn redact_sensitive_value(value: &Value) -> Value {
    match value {
        Value::String(s) => {
            if s.starts_with("sk-") || s.starts_with("Bearer ") {
                Value::String("[REDACTED]".into())
            } else {
                Value::String(s.clone())
            }
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_sensitive_value).collect()),
        Value::Object(map) => {
            let mut out = dsh_prelude::serde_json::Map::new();
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if lower.contains("apikey")
                    || lower.contains("api_key")
                    || lower.contains("token")
                    || lower.contains("secret")
                    || lower.contains("password")
                {
                    out.insert(k.clone(), Value::String("[REDACTED]".into()));
                } else {
                    out.insert(k.clone(), redact_sensitive_value(v));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

pub fn chunk_upload_batches(events: &[Value], max_batch: usize) -> Vec<Vec<Value>> {
    let size = max_batch.max(1);
    events.chunks(size).map(|c| c.to_vec()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn scrubs_secret_keys_and_bearer_values() {
        let input = json!({ "apiKey": "abc", "note": "Bearer xyz", "ok": "hello" });
        let out = redact_sensitive_value(&input);
        assert_eq!(out["apiKey"], "[REDACTED]");
        assert_eq!(out["note"], "[REDACTED]");
        assert_eq!(out["ok"], "hello");
    }
}
