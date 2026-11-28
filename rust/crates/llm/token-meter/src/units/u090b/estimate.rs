//! Fixed-density heuristic token pricing shared by measurement and projections.

use dsh_llm_llm::units::u085a::{ContentBlock, Message, ToolSchema};
use serde_json::Value;

use super::event::EpochHeader;

/// Fixed text-density estimate used until exact tokenization is needed.
pub const CHARS_PER_TOKEN: u64 = 4;
/// Per-block structural overhead for JSON framing and type tags.
pub const BLOCK_OVERHEAD: u64 = 4;
/// Role-field framing overhead added to every priced message.
pub const ROLE_OVERHEAD: u64 = 4;

/// JavaScript's `.length`: UTF-16 code units, not Rust bytes or scalar values.
pub fn js_string_len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}

fn text_tokens(text: &str) -> u64 {
    ceil_div(js_string_len(text), CHARS_PER_TOKEN)
}

fn serialized_len(value: &Value) -> u64 {
    serde_json::to_string(value).map_or(0, |json| js_string_len(&json))
}

fn serialized_block_len(block: &ContentBlock) -> u64 {
    serde_json::to_string(block).map_or(0, |json| js_string_len(&json))
}

/// Structural JSON price of one block outside the typed pricing arms.
///
/// Image offload marks are request-projection metadata and are excluded from
/// the durable reference heuristic, exactly like the TypeScript implementation.
pub fn estimate_structural_block(block: &ContentBlock) -> u64 {
    if let ContentBlock::Image { attachment, .. } = block {
        let reference = serde_json::json!({
            "type": "image",
            "attachment": attachment,
        });
        return BLOCK_OVERHEAD + ceil_div(serialized_len(&reference), CHARS_PER_TOKEN);
    }
    if let ContentBlock::Other(value) = block
        && value.get("type").and_then(Value::as_str) == Some("image")
    {
        let mut reference = value.clone();
        if let Some(object) = reference.as_object_mut() {
            object.remove("offloaded");
        }
        return BLOCK_OVERHEAD + ceil_div(serialized_len(&reference), CHARS_PER_TOKEN);
    }
    BLOCK_OVERHEAD + ceil_div(serialized_block_len(block), CHARS_PER_TOKEN)
}

/// Price content blocks recursively under the fixed density heuristic.
pub fn estimate_content(blocks: &[ContentBlock]) -> u64 {
    let mut tokens = 0_u64;
    for block in blocks {
        match block {
            ContentBlock::Text { text } | ContentBlock::Reasoning { text } => {
                tokens = tokens.saturating_add(text_tokens(text).saturating_add(BLOCK_OVERHEAD));
            }
            ContentBlock::ToolCall {
                name, arguments, ..
            } => {
                tokens = tokens.saturating_add(
                    text_tokens(name)
                        .saturating_add(text_tokens(arguments))
                        .saturating_add(BLOCK_OVERHEAD),
                );
            }
            _ => tokens = tokens.saturating_add(estimate_structural_block(block)),
        }
    }
    tokens
}

/// Price the rendered system prompt surface node without per-block overhead.
pub fn estimate_system_message(message: &Message) -> u64 {
    let mut characters = 0_u64;
    for block in message.content() {
        let text = match block {
            ContentBlock::Text { text } => text.trim().to_owned(),
            _ => serde_json::to_string(block).unwrap_or_default(),
        };
        if text.is_empty() {
            continue;
        }
        if characters > 0 {
            characters += 2;
        }
        characters += js_string_len(&text);
    }
    if characters == 0 {
        0
    } else {
        ceil_div(characters, CHARS_PER_TOKEN) + ROLE_OVERHEAD
    }
}

/// Heuristically price one model-visible message.
pub fn estimate_message(message: &Message) -> u64 {
    if message.role() == "system" {
        estimate_system_message(message)
    } else {
        estimate_content(message.content()) + ROLE_OVERHEAD
    }
}

/// Price the tool-schema part of a canonical request envelope.
pub fn estimate_tools_tokens(header: Option<&EpochHeader>) -> u64 {
    let Some(tools) = header.and_then(|header| header.tools.as_deref()) else {
        return 0;
    };
    estimate_tools_schema_tokens(tools)
}

/// Price one tool-schema array directly.
pub fn estimate_tools_schema_tokens(tools: &[ToolSchema]) -> u64 {
    if tools.is_empty() {
        return 0;
    }
    serde_json::to_string(tools).map_or(BLOCK_OVERHEAD, |json| {
        ceil_div(js_string_len(&json), CHARS_PER_TOKEN) + BLOCK_OVERHEAD
    })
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
