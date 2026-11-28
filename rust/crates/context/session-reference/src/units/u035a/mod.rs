//! Session reference parser (`@session:<id>`) and context snippet formatter.
//!
//! Ported from `packages/context/session-reference/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReference {
    pub session_id: String,
}

pub fn parse_session_references(text: &str) -> Vec<SessionReference> {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        if let Some(rest) = token.strip_prefix("@session:") {
            let id = rest.trim_end_matches(|c| matches!(c, ',' | '.' | ';' | ')' | ']'));
            if !id.is_empty() {
                out.push(SessionReference {
                    session_id: id.to_owned(),
                });
            }
        }
    }
    out
}

pub fn format_session_reference_context(session_id: &str, title: &str, excerpt: &str) -> String {
    format!(
        "<referenced-session id=\"{session_id}\" title=\"{title}\">\n{excerpt}\n</referenced-session>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_references() {
        let refs = parse_session_references("See @session:abc-123 and @session:def_456.");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].session_id, "abc-123");
        assert_eq!(refs[1].session_id, "def_456");
    }
}
