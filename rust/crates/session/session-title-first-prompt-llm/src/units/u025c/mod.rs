//! First-human-message model provider for the session-title service.
//!
//! Rust port of `packages/session/session-title-first-prompt-llm/src/index.ts`.
//! Provider registration against the service is the integration layer's
//! composition; this unit owns the provider's exact prompt construction,
//! config validation, output interpretation, and generation logic.

use dsh_prelude::async_trait;

/// Cordis plugin identity.
pub const NAME: &str = "session-title-first-prompt-llm";

/// Required execution controls plus this provider's title-length targets; no
/// defaults.
#[derive(Debug, Clone)]
pub struct FirstPromptConfig {
    /// Target word count for non-CJK titles.
    pub target_words: u32,
    /// Target character count for Chinese, Japanese, or Korean titles.
    pub target_cjk_characters: u32,
    /// Maximum UTF-8 bytes in the provider-prepared user input.
    pub max_input_bytes: usize,
    /// Output-token cap for the title request.
    pub max_output_tokens: u32,
    /// End-to-end auxiliary request deadline in milliseconds.
    pub timeout_ms: u64,
    /// Optional explicit provider route; must be paired with `model`.
    pub provider: Option<String>,
    /// Optional explicit model id; must be paired with `provider`.
    pub model: Option<String>,
}

/// Validation failure.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{0}")]
pub struct FirstPromptError(pub String);

/// Validate the shared execution controls and this provider's title-length
/// targets.
pub fn resolve_config(config: &FirstPromptConfig) -> Result<FirstPromptConfig, FirstPromptError> {
    for (name, value) in [
        ("targetWords", u64::from(config.target_words)),
        (
            "targetCjkCharacters",
            u64::from(config.target_cjk_characters),
        ),
        ("maxInputBytes", config.max_input_bytes as u64),
        ("maxOutputTokens", u64::from(config.max_output_tokens)),
        ("timeoutMs", config.timeout_ms),
    ] {
        if value == 0 {
            return Err(FirstPromptError(format!(
                "session-title-first-prompt-llm: {name} must be a positive integer"
            )));
        }
    }
    match (&config.provider, &config.model) {
        (Some(_), None) | (None, Some(_)) => {
            return Err(FirstPromptError(
                "session-title-llm: provider and model must be supplied together".to_string(),
            ));
        }
        (Some(provider), Some(model)) if provider.is_empty() || model.is_empty() => {
            return Err(FirstPromptError(
                "session-title-llm: provider and model overrides must be non-empty strings"
                    .to_string(),
            ));
        }
        _ => {}
    }
    Ok(config.clone())
}

/// Language-aware system instruction for a title derived from one message.
pub fn system_prompt(config: &FirstPromptConfig) -> String {
    [
        "Create a concise title for an AI coding-assistant session from the supplied human messages.".to_string(),
        "Return only the title on one line, **in plain text of natural language**, with no quotes, prefix, explanation, Markdown, XML, or terminal control codes. No code is allowed.".to_string(),
        "Use the language of the messages.".to_string(),
        format!(
            "Aim for about {} words in non-CJK languages or {} CJK characters.",
            config.target_words, config.target_cjk_characters
        ),
        "If the messages give little to name, still return a short best-effort title, such as Greeting, instead of explaining.".to_string(),
    ]
    .join("\n")
}

/// Frame the selected messages as JSON so user text cannot break structural
/// delimiters.
pub fn frame_messages(messages: &[FirstPromptUserMessage]) -> String {
    let array: Vec<dsh_prelude::serde_json::Value> = messages
        .iter()
        .map(|message| {
            dsh_prelude::serde_json::json!({
                "seq": message.seq,
                "text": message.text,
            })
        })
        .collect();
    format!(
        "Generate the session title from this JSON array of human messages:\n{}",
        dsh_prelude::serde_json::to_string(&array).expect("message framing serialization is total")
    )
}

/// One eligible human text message exposed to the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstPromptUserMessage {
    pub seq: u64,
    pub text: String,
}

/// Strip asterisk emphasis wrapping a whole line, such as `**Title**`.
/// Mirrors `EMPHASIS_WRAPPER`: a line that is entirely `*` emphasis loses the
/// marker pair even when the model meant it literally; the inner-marker check
/// keeps emphasis inside a longer line.
fn strip_emphasis_wrapper(line: &str) -> &str {
    for marker_len in 1..=3usize {
        let marker = &"*".repeat(marker_len);
        if line.len() > marker_len * 2
            && line.starts_with(marker.as_str())
            && line.ends_with(marker.as_str())
        {
            let inner = &line[marker_len..line.len() - marker_len];
            // Inner must start and end non-whitespace (`\S(?:.*\S)?`) and
            // must not contain the marker (`\k<marker>` guard semantics).
            if !inner.is_empty()
                && !inner.chars().next().is_some_and(char::is_whitespace)
                && !inner.chars().next_back().is_some_and(char::is_whitespace)
                && !inner.contains(marker.as_str())
            {
                return inner;
            }
        }
    }
    line
}

/// Take the title from model output: the first non-empty line, without
/// asterisk emphasis that wraps that whole line. Models that disregard the
/// one-line instruction put the title first and commentary after it.
pub fn title_from_output(text: &str) -> String {
    let line = text
        .split('\n')
        .map(|item| item.trim_matches(['\r', ' ', '\t']))
        .map(str::trim)
        .find(|item| !item.is_empty())
        .unwrap_or("");
    strip_emphasis_wrapper(line).to_string()
}

/// Finish kinds forwarded by the execution module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstPromptFinish {
    Stop,
    ToolCalls,
    MaxTokens,
}

/// Block kinds the provider inspects.
#[derive(Debug, Clone, PartialEq)]
pub enum FirstPromptBlock {
    Text(String),
    ToolCall,
    Other,
}

/// Assembled response the provider interprets.
pub struct FirstPromptResponse {
    pub blocks: Vec<FirstPromptBlock>,
    pub finish: FirstPromptFinish,
    pub model: FirstPromptRoute,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstPromptRoute {
    pub provider: String,
    pub model: String,
}

/// Reject terminal tool-call or max-token outcomes and derive one non-empty
/// title from the text blocks.
pub fn title_from_response(
    response: &FirstPromptResponse,
    normalize: impl Fn(&str) -> String,
) -> Result<String, FirstPromptError> {
    match response.finish {
        FirstPromptFinish::Stop => {}
        FirstPromptFinish::ToolCalls => {
            return Err(FirstPromptError(
                "session-title-llm: title output must contain text only".to_string(),
            ));
        }
        FirstPromptFinish::MaxTokens => {
            return Err(FirstPromptError(
                "session-title-llm: title output reached maxOutputTokens".to_string(),
            ));
        }
    }
    if response
        .blocks
        .iter()
        .any(|block| matches!(block, FirstPromptBlock::ToolCall))
    {
        return Err(FirstPromptError(
            "session-title-llm: title output must contain text only".to_string(),
        ));
    }
    let text = response
        .blocks
        .iter()
        .filter_map(|block| match block {
            FirstPromptBlock::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    let title = normalize(&title_from_output(&text));
    if title.is_empty() {
        return Err(FirstPromptError(
            "session-title-llm: title model produced no text".to_string(),
        ));
    }
    Ok(title)
}

/// Select the route's least supported reasoning effort for a title call.
pub fn select_reasoning_effort(efforts: &[String]) -> Option<String> {
    efforts.first().cloned()
}

/// Narrow facade the integration layer satisfies with the session-title
/// service registration surface.
#[async_trait]
pub trait FirstPromptGenerate: Send + Sync {
    /// Produce one title revision from the first human message. Mirrors the
    /// TypeScript provider's `generate`: requires one human message, frames
    /// it as JSON, and interprets the assembled response.
    async fn generate(
        &self,
        messages: &[FirstPromptUserMessage],
    ) -> Result<(String, Vec<u64>), FirstPromptError>;
}

/// Validate the provider request shape shared by both cadences: the
/// first-prompt provider requires at least one human message.
pub fn first_message(
    messages: &[FirstPromptUserMessage],
) -> Result<&FirstPromptUserMessage, FirstPromptError> {
    messages.first().ok_or_else(|| {
        FirstPromptError("first-prompt title provider requires one human message".to_string())
    })
}

/// Shared factory for the message seqs result fragment.
pub fn message_seqs_of(first: &FirstPromptUserMessage) -> Vec<u64> {
    vec![first.seq]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> FirstPromptConfig {
        FirstPromptConfig {
            target_words: 6,
            target_cjk_characters: 16,
            max_input_bytes: 4096,
            max_output_tokens: 64,
            timeout_ms: 10_000,
            provider: None,
            model: None,
        }
    }

    #[test]
    fn system_prompt_embeds_targets() {
        let prompt = system_prompt(&test_config());
        assert!(
            prompt.contains("Aim for about 6 words in non-CJK languages or 16 CJK characters.")
        );
        assert!(prompt.contains("Use the language of the messages."));
    }

    #[test]
    fn title_output_first_line_and_emphasis() {
        assert_eq!(title_from_output("\n  My Title  \ncommentary"), "My Title");
        assert_eq!(title_from_output("**Wrapped**"), "Wrapped");
        assert_eq!(title_from_output("**not*inner*"), "**not*inner*");
        assert_eq!(title_from_output(""), "");
    }

    #[test]
    fn response_interpretation() {
        let normalize = |text: &str| text.trim().to_string();
        let response = FirstPromptResponse {
            blocks: vec![FirstPromptBlock::Text("Hello World".to_string())],
            finish: FirstPromptFinish::Stop,
            model: FirstPromptRoute {
                provider: "deepseek".to_string(),
                model: "chat".to_string(),
            },
        };
        assert_eq!(
            title_from_response(&response, normalize).expect("title"),
            "Hello World"
        );
        let tool_response = FirstPromptResponse {
            blocks: vec![FirstPromptBlock::ToolCall],
            finish: FirstPromptFinish::Stop,
            model: response.model.clone(),
        };
        assert!(title_from_response(&tool_response, normalize).is_err());
        let max_tokens = FirstPromptResponse {
            blocks: vec![],
            finish: FirstPromptFinish::MaxTokens,
            model: response.model.clone(),
        };
        assert!(title_from_response(&max_tokens, normalize).is_err());
    }

    #[test]
    fn config_requires_positive_targets() {
        let mut config = test_config();
        config.target_words = 0;
        assert!(resolve_config(&config).is_err());
        assert!(resolve_config(&test_config()).is_ok());
    }
}
