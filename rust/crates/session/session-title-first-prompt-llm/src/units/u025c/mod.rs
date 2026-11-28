//! First-prompt LLM title generation trigger policy and prompt builder.
//!
//! Ported from `packages/session/session-title-first-prompt-llm/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FirstPromptTitleConfig {
    pub enabled: bool,
    pub max_title_chars: usize,
    pub max_prompt_chars: usize,
}

impl Default for FirstPromptTitleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_title_chars: 60,
            max_prompt_chars: 1000,
        }
    }
}

pub fn should_generate_first_prompt_title(
    config: &FirstPromptTitleConfig,
    has_explicit_title: bool,
    prompt: &str,
) -> bool {
    config.enabled && !has_explicit_title && !prompt.trim().is_empty()
}

pub fn build_first_prompt_title_request(prompt: &str, config: &FirstPromptTitleConfig) -> String {
    let snippet: String = prompt
        .trim()
        .chars()
        .take(config.max_prompt_chars)
        .collect();
    format!(
        "Generate a concise session title (at most {} characters, no quotes, no trailing punctuation) for the following user request:\n\n{}",
        config.max_title_chars, snippet
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_on_explicit_title_and_builds_prompt() {
        let cfg = FirstPromptTitleConfig::default();
        assert!(should_generate_first_prompt_title(
            &cfg,
            false,
            "Refactor parser"
        ));
        assert!(!should_generate_first_prompt_title(
            &cfg,
            true,
            "Refactor parser"
        ));
        let req = build_first_prompt_title_request("Refactor parser", &cfg);
        assert!(req.contains("Refactor parser"));
    }
}
