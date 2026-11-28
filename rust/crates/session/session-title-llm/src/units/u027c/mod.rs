//! LLM-backed session title synthesis facade and output sanitizer.
//!
//! Ported from `packages/session/session-title-llm/src/index.ts`.

use dsh_prelude::async_trait;

/// Narrow cross-lane LLM facade for generating session titles.
#[async_trait]
pub trait TitleLlmFacade: Send + Sync {
    async fn complete_title(&self, prompt: &str) -> Result<String, String>;
}

/// Sanitize raw LLM title output (strip surrounding quotes, collapse whitespace, bound length).
pub fn sanitize_generated_title(raw: &str, max_chars: usize) -> Option<String> {
    let first_line = raw.lines().find(|l| !l.trim().is_empty())?.trim();
    let unquoted = first_line
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '“' | '”'))
        .trim();
    let collapsed = unquoted.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let truncated: String = collapsed.chars().take(max_chars).collect();
    Some(truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_quotes_and_multiline_output() {
        assert_eq!(
            sanitize_generated_title("\n  \"Fix   SQLite  lock\"\nExtra line", 40).as_deref(),
            Some("Fix SQLite lock")
        );
        assert!(sanitize_generated_title("   ", 40).is_none());
    }
}
