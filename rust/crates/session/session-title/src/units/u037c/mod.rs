//! Session title projection and fallback title derivation.
//!
//! Ported from `packages/session/session-title/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub const SESSION_TITLE_EVENT: &str = "session/title";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionTitleSource {
    User,
    Generated,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionTitleState {
    pub title: Option<String>,
    pub source: Option<SessionTitleSource>,
    pub updated_at_seq: Option<u64>,
}

/// Derive a clean single-line fallback title from a first user prompt.
pub fn derive_fallback_title(prompt: &str, max_chars: usize) -> String {
    let collapsed = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, ch) in collapsed.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

impl SessionTitleState {
    pub fn apply_event(&mut self, kind: &str, seq: u64, data: &Value) {
        if kind == SESSION_TITLE_EVENT {
            if let Some(t) = data.get("title").and_then(Value::as_str) {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    self.title = Some(trimmed.to_owned());
                    self.source = Some(match data.get("source").and_then(Value::as_str) {
                        Some("user") => SessionTitleSource::User,
                        Some("generated") => SessionTitleSource::Generated,
                        _ => SessionTitleSource::Fallback,
                    });
                    self.updated_at_seq = Some(seq);
                }
            }
        } else if self.title.is_none() && kind == "message/user" {
            if let Some(content) = data.get("content").and_then(Value::as_str) {
                let fallback = derive_fallback_title(content, 60);
                if !fallback.is_empty() {
                    self.title = Some(fallback);
                    self.source = Some(SessionTitleSource::Fallback);
                    self.updated_at_seq = Some(seq);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn falls_back_to_first_prompt_and_overrides_with_explicit_title() {
        let mut st = SessionTitleState::default();
        st.apply_event(
            "message/user",
            0,
            &json!({ "content": "  Fix   auth bug\nnow  " }),
        );
        assert_eq!(st.title.as_deref(), Some("Fix auth bug now"));
        assert_eq!(st.source, Some(SessionTitleSource::Fallback));

        st.apply_event(
            "session/title",
            3,
            &json!({ "title": "Auth bug fix", "source": "user" }),
        );
        assert_eq!(st.title.as_deref(), Some("Auth bug fix"));
        assert_eq!(st.source, Some(SessionTitleSource::User));
    }
}
