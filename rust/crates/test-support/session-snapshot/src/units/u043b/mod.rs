//! Session snapshot normalization, scenario input scripts, and suite projection.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::Value as JsonValue;

pub const REPLAY_CREDENTIAL_ENV: &str = "DEEPSEEK_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputStep {
    pub delay_ms: u64,
    pub text: String,
    pub permission: Option<bool>,
}

pub type InputScript = Vec<InputStep>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOptions {
    pub timeout_ms: u64,
    pub input: InputScript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub stdout: String,
    pub stderr: String,
    pub status: i32,
}

pub fn snapshot_spill_root(session_id: &str) -> PathBuf {
    PathBuf::from("snapshots").join("spill").join(session_id)
}

/// Normalize volatile process output: paths, timing, ANSI control sequences, and trailing whitespace.
pub fn normalize_stdout(text: &str) -> String {
    let mut output = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
                continue;
            }
        }
        output.push(c);
    }
    output
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end_matches('\n')
        .to_string()
        + "\n"
}

/// Scrub bulk model request bodies while preserving structural request facts.
pub fn scrub_model_request_bulk(value: &mut JsonValue) {
    if let JsonValue::Object(map) = value {
        for key in ["apiKey", "authorization", "promptCacheKey"] {
            if map.contains_key(key) {
                map.insert(key.into(), JsonValue::String(format!("<{key}>")));
            }
        }
        for member in map.values_mut() {
            scrub_model_request_bulk(member);
        }
    } else if let JsonValue::Array(items) = value {
        for member in items {
            scrub_model_request_bulk(member);
        }
    }
}

/// Normalize one session event recursively. IDs are already handled by identity
/// redaction; this function keeps data stable across spill paths and timestamps.
pub fn normalize_session_log(value: &mut JsonValue, cwd_token: Option<&str>) {
    match value {
        JsonValue::Object(map) => {
            for (key, member) in map.iter_mut() {
                if key == "timestamp" || key == "time" {
                    *member = JsonValue::String("<timestamp>".into());
                }
                normalize_session_log(member, cwd_token);
            }
        }
        JsonValue::String(text) => {
            if let Some(cwd) = cwd_token {
                *text = text.replace(cwd, "<cwd>");
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                normalize_session_log(item, cwd_token)
            }
        }
        _ => {}
    }
}

pub fn normalize_session_snapshot(mut value: JsonValue, cwd_token: Option<&str>) -> JsonValue {
    crate::units::u043a::redact_session_snapshot_ids(&mut value);
    normalize_session_log(&mut value, cwd_token);
    value
}

pub fn tokenize_session_fixture_cwd(text: &str, cwd: &Path) -> String {
    text.replace(&cwd.to_string_lossy().into_owned(), "<cwd>")
}

/// Count system-prompt changes represented in normalized headers.
pub fn header_change_count(headers: &[JsonValue]) -> usize {
    headers
        .iter()
        .filter(|header| header.get("change").is_some())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn stdout_normalization_strips_ansi_and_trailing_space() {
        assert_eq!(normalize_stdout("a\u{1b}[31mred\u{1b}[0m  \n"), "ared\n");
    }
    #[test]
    fn session_normalization_scrubs_times_and_cwd() {
        let mut v = json!({"timestamp":1,"path":"/tmp/ws/file"});
        normalize_session_log(&mut v, Some("/tmp/ws"));
        assert_eq!(v["timestamp"], "<timestamp>");
        assert_eq!(v["path"], "<cwd>/file");
    }
}
