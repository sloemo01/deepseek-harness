//! Title extraction from model output. Exact port of `titleFromOutput` and
//! `titleFromResponse` from the oracle
//! `packages/experimental/session-title-all-prompts-llm/src/index.ts`.

use super::normalize::{MAX_SAFE_INTEGER_BYTES, normalize_session_title};
use super::types::{ContentBlock, SessionTitleLlmFinish, SessionTitleLlmResponse};

/// One interpretation failure with the exact oracle message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleOutputError(pub String);

impl std::fmt::Display for TitleOutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TitleOutputError {}

fn is_js_regex_space(c: char) -> bool {
    // `\S` in the oracle regex is the complement of JavaScript's unicode \s,
    // which follows the White_Space property like Rust char::is_whitespace.
    c.is_whitespace()
}

/// Match the oracle emphasis wrapper `/^(?<marker>\*{1,3})(?<inner>\S(?:.*\S)?)\k<marker>$/u`
/// against one line, returning `(marker, inner)` for the first successful
/// backtracking path. The regex engine tries the longest marker first; for
/// each marker length the greedy `.*` makes the inner as long as possible, so
/// the inner boundary is deterministic: the line minus the leading and
/// trailing marker.
fn emphasis_match(line: &str) -> Option<(String, String)> {
    let chars: Vec<char> = line.chars().collect();
    let leading = chars.iter().take_while(|&&c| c == '*').count();
    let longest = leading.min(3);
    for marker_len in (1..=longest).rev() {
        if chars.len() < marker_len * 2 {
            continue;
        }
        let body = &chars[marker_len..];
        // The trailing backreference must be exactly `marker` at end.
        let inner_len = body.len() - marker_len;
        if !body[inner_len..].iter().all(|&c| c == '*') {
            continue;
        }
        let inner = &body[..inner_len];
        // `\S(?:.*\S)?`: non-empty, first char non-whitespace, and (when more
        // than one char) last char non-whitespace. `.` excludes only newline,
        // which line splitting has already removed.
        let valid = match (inner.first(), inner.last()) {
            (Some(first), Some(last)) => {
                !is_js_regex_space(*first) && (inner.len() == 1 || !is_js_regex_space(*last))
            }
            _ => false,
        };
        if valid {
            return Some(("*".repeat(marker_len), inner.iter().collect::<String>()));
        }
    }
    None
}

/// Take the title from model output: the first non-empty line, without
/// asterisk emphasis that wraps that whole line. Exact port of the oracle's
/// `titleFromOutput`.
pub fn title_from_output(text: &str) -> String {
    let line = text
        .split(|c| c == '\n')
        .map(|item| item.strip_suffix('\r').unwrap_or(item))
        .map(str::trim)
        .find(|item| !item.is_empty())
        .unwrap_or("");
    match emphasis_match(line) {
        Some((marker, inner)) if !inner.contains(marker.as_str()) => inner,
        _ => line.to_string(),
    }
}

/// Exact port of the oracle's `extractTextContent(blocks, { separator: ' ' })`:
/// text blocks only, joined with the separator, no trimming.
fn extract_text_content(blocks: &[ContentBlock], separator: &str) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(separator)
}

/// Reject terminal tool-call or max-token outcomes and derive one non-empty
/// title from the text blocks. Exact port of the oracle's `titleFromResponse`,
/// including error messages.
pub fn title_from_response(response: &SessionTitleLlmResponse) -> Result<String, TitleOutputError> {
    match response.finish {
        SessionTitleLlmFinish::Stop => {}
        SessionTitleLlmFinish::ToolCalls => {
            return Err(TitleOutputError(
                "session-title-llm: title output must contain text only".to_string(),
            ));
        }
        SessionTitleLlmFinish::MaxTokens => {
            return Err(TitleOutputError(
                "session-title-llm: title output reached maxOutputTokens".to_string(),
            ));
        }
    }
    if response
        .blocks
        .iter()
        .any(|block| matches!(block, ContentBlock::ToolCall))
    {
        return Err(TitleOutputError(
            "session-title-llm: title output must contain text only".to_string(),
        ));
    }
    let text = extract_text_content(&response.blocks, " ");
    let title = normalize_session_title(&title_from_output(&text), MAX_SAFE_INTEGER_BYTES);
    if title.is_empty() {
        return Err(TitleOutputError(
            "session-title-llm: title model produced no text".to_string(),
        ));
    }
    Ok(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u081a::types::SessionTitleModelIdentity;

    #[test]
    fn takes_first_non_empty_line_trimmed() {
        assert_eq!(
            title_from_output("\n  \n  My Title  \ncommentary"),
            "My Title"
        );
    }

    #[test]
    fn strips_whole_line_emphasis() {
        assert_eq!(title_from_output("**My Title**"), "My Title");
        assert_eq!(title_from_output("*My Title*"), "My Title");
        assert_eq!(title_from_output("***My Title***"), "My Title");
    }

    #[test]
    fn keeps_emphasis_inside_longer_line() {
        // `inner.includes(marker)` guard: inner `**a` contains the marker.
        assert_eq!(title_from_output("***a*"), "***a*");
        assert_eq!(title_from_output("My **bold** Title"), "My **bold** Title");
    }

    #[test]
    fn does_not_strip_when_inner_is_empty_or_space_bounded() {
        assert_eq!(title_from_output("****"), "****");
        assert_eq!(title_from_output("*a *"), "*a *");
    }

    fn response(
        finish: SessionTitleLlmFinish,
        blocks: Vec<ContentBlock>,
    ) -> SessionTitleLlmResponse {
        SessionTitleLlmResponse {
            blocks,
            finish,
            model: SessionTitleModelIdentity {
                provider: "deepseek".to_string(),
                model: "deepseek-chat".to_string(),
            },
        }
    }

    #[test]
    fn rejects_tool_calls_finish() {
        let err =
            title_from_response(&response(SessionTitleLlmFinish::ToolCalls, vec![])).unwrap_err();
        assert_eq!(
            err.0,
            "session-title-llm: title output must contain text only"
        );
    }

    #[test]
    fn rejects_max_tokens_finish() {
        let err =
            title_from_response(&response(SessionTitleLlmFinish::MaxTokens, vec![])).unwrap_err();
        assert_eq!(
            err.0,
            "session-title-llm: title output reached maxOutputTokens"
        );
    }

    #[test]
    fn rejects_tool_call_blocks_even_on_stop() {
        let blocks = vec![
            ContentBlock::Text {
                text: "Title".to_string(),
            },
            ContentBlock::ToolCall,
        ];
        let err = title_from_response(&response(SessionTitleLlmFinish::Stop, blocks)).unwrap_err();
        assert_eq!(
            err.0,
            "session-title-llm: title output must contain text only"
        );
    }

    #[test]
    fn rejects_empty_output() {
        let err = title_from_response(&response(SessionTitleLlmFinish::Stop, vec![])).unwrap_err();
        assert_eq!(err.0, "session-title-llm: title model produced no text");
    }

    #[test]
    fn joins_text_blocks_with_space_separator() {
        let blocks = vec![
            ContentBlock::Text {
                text: "My".to_string(),
            },
            ContentBlock::Other,
            ContentBlock::Text {
                text: "Title".to_string(),
            },
        ];
        assert_eq!(
            title_from_response(&response(SessionTitleLlmFinish::Stop, blocks)).unwrap(),
            "My Title"
        );
    }

    #[test]
    fn normalizes_ansi_out_of_titles() {
        let blocks = vec![ContentBlock::Text {
            text: "\u{1B}[31mRed Title\u{1B}[0m".to_string(),
        }];
        assert_eq!(
            title_from_response(&response(SessionTitleLlmFinish::Stop, blocks)).unwrap(),
            "Red Title"
        );
    }
}
