//! Typed adapters onto the canonical fixed-density heuristic token pricing.

use dsh_llm_llm::units::u085a::{ContentBlock, Message, ToolSchema};
use serde::Serialize;
use serde_json::Value;

use super::event::EpochHeader;

pub use crate::estimate::{BLOCK_OVERHEAD, CHARS_PER_TOKEN, ROLE_OVERHEAD};

fn json_value<T: Serialize + ?Sized>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// JavaScript's `.length`: UTF-16 code units, not Rust bytes or scalar values.
pub fn js_string_len(text: &str) -> u64 {
    crate::estimate::js_len(text)
}

/// Structural JSON price of one block outside the typed pricing arms.
pub fn estimate_structural_block(block: &ContentBlock) -> u64 {
    crate::estimate::estimate_structural_block(&json_value(block))
}

/// Price content blocks recursively under the fixed density heuristic.
pub fn estimate_content(blocks: &[ContentBlock]) -> u64 {
    blocks
        .iter()
        .map(|block| crate::estimate::estimate_block(&json_value(block)))
        .sum()
}

/// Price the rendered system prompt surface node without per-block overhead.
pub fn estimate_system_message(message: &Message) -> u64 {
    crate::estimate::estimate_system_message(&json_value(message))
}

/// Heuristically price one model-visible message.
pub fn estimate_message(message: &Message) -> u64 {
    crate::estimate::estimate_message(&json_value(message))
}

/// Price the tool-schema part of a canonical request envelope.
pub fn estimate_tools_tokens(header: Option<&EpochHeader>) -> u64 {
    let Some(header) = header else {
        return 0;
    };
    crate::estimate::estimate_tools_tokens(Some(&json_value(header)))
}

/// Price one tool-schema array directly.
pub fn estimate_tools_schema_tokens(tools: &[ToolSchema]) -> u64 {
    crate::estimate::estimate_tools_schema_value(&json_value(tools))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{MessageSource, create_system_message};

    #[test]
    fn prices_fixed_shapes() {
        assert_eq!(
            estimate_content(&[ContentBlock::Text {
                text: "abcd".into()
            }]),
            5
        );
        assert_eq!(
            estimate_content(&[ContentBlock::Reasoning {
                text: "abcdefgh".into()
            }]),
            6
        );
        assert_eq!(
            estimate_content(&[ContentBlock::ToolCall {
                id: "c".into(),
                name: "bash".into(),
                arguments: "{\"a\":1}".into(),
            }]),
            7
        );
    }

    #[test]
    fn system_prompt_has_no_block_overhead() {
        assert_eq!(estimate_system_message(&create_system_message("")), 0);
        assert_eq!(
            estimate_system_message(&create_system_message("abcdefgh")),
            6
        );
        let message = Message::System {
            id: "s".into(),
            content: vec![
                ContentBlock::Text {
                    text: " abcd ".into(),
                },
                ContentBlock::Text {
                    text: "efgh".into(),
                },
            ],
            source: MessageSource::SystemPrompt {
                complete: None,
                reset: None,
                sections: None,
            },
        };
        assert_eq!(
            estimate_system_message(&message),
            estimate_system_message(&create_system_message("abcd\n\nefgh"))
        );
    }

    #[test]
    fn uses_utf16_length_like_javascript() {
        assert_eq!(
            estimate_content(&[ContentBlock::Text {
                text: "😀".into()
            }]),
            5
        );
        assert_eq!(
            estimate_content(&[ContentBlock::Text {
                text: "é😀".into()
            }]),
            5
        );
    }
}
