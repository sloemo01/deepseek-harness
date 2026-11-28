//! Migration unit `u090b`: token estimates, positional surface folds, and route pricing.
//!
//! The estimator helpers are thin typed wrappers over [`crate::estimate`], the
//! oracle-exact JSON-value port of `packages/llm/token-meter/src/estimate.ts`;
//! the projection folds (`tokenUsage`, `contextPressure`, `contextBreakdown`)
//! live in the crate-root modules beside it. The sketch-level usage/pressure
//! accumulator types that predated those units were removed: their blind
//! additive semantics contradict the oracle's replacement and sampling folds,
//! and nothing outside this crate consumed them.

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::{
    ContentBlock, LlmImageRequestPrice, Message, RequestMessage, ToolSchema,
};

pub use crate::estimate::{BLOCK_OVERHEAD, CHARS_PER_TOKEN, ROLE_OVERHEAD, js_len};

fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}
fn text_tokens(text: &str) -> u64 {
    ceil_div(js_len(text), CHARS_PER_TOKEN)
}

/// Fixed heuristic price for one content block.
///
/// Oracle-exact through [`crate::estimate::estimate_block`]: text and
/// reasoning blocks price their UTF-16 length; tool calls price name plus
/// arguments; image references price their structural JSON with the
/// `offloaded` mark stripped; every other (merge-extended) block prices its
/// structural JSON.
pub fn estimate_content(block: &ContentBlock) -> u64 {
    let value = serde_json::to_value(block).unwrap_or(serde_json::Value::Null);
    crate::estimate::estimate_block(&value)
}

/// Heuristically price one model-visible message.
///
/// Oracle-exact through [`crate::estimate::estimate_message`]: a system-role
/// message prices trimmed text blocks joined by blank-line separators with no
/// per-block overhead (0 for empty content), non-text blocks in it keep their
/// conservative JSON price, and every other role prices its content blocks
/// plus role framing.
pub fn estimate_message(message: &RequestMessage) -> u64 {
    let content: Vec<serde_json::Value> = message
        .content()
        .iter()
        .map(|block| serde_json::to_value(block).unwrap_or(serde_json::Value::Null))
        .collect();
    let value = serde_json::json!({
        "role": message.role(),
        "content": content,
    });
    crate::estimate::estimate_message(&value)
}

/// Price the tool-schema part of a request envelope.
///
/// Oracle-exact edge case: an empty tool list prices to 0, matching
/// `estimateToolsTokens` for an absent or empty envelope field.
pub fn estimate_tools(tools: &[ToolSchema]) -> u64 {
    if tools.is_empty() {
        return 0;
    }
    let value = serde_json::to_value(tools).unwrap_or(serde_json::Value::Null);
    ceil_div(
        crate::estimate::js_len(&serde_json::to_string(&value).unwrap_or_default()),
        CHARS_PER_TOKEN,
    ) + BLOCK_OVERHEAD
}

/// Public positional token surface node.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceTokenNode {
    pub seq: u64,
    pub tokens: u64,
    pub heuristic_tokens: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum SurfaceOp {
    #[serde(rename = "append")]
    Append,
    #[serde(rename = "replace")]
    Replace { start_seq: u64, end_seq: u64 },
}

/// Minimal session-event projection input for one message-bearing surface event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceTokenEvent {
    pub seq: u64,
    pub surface_op: SurfaceOp,
    pub message: RequestMessage,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceTarget {
    Append,
    Replace { start_idx: usize, end_idx: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceTokenPlan {
    pub tokens: u64,
    pub delta_tokens: i64,
    pub node: SurfaceTokenNode,
    pub target: SurfaceTarget,
}

/// Validate and plan positional replacement before any commit.
pub fn plan_surface_tokens(
    nodes: &[SurfaceTokenNode],
    event: &SurfaceTokenEvent,
) -> Result<SurfaceTokenPlan, String> {
    let heuristic = estimate_message(&event.message);
    let node = SurfaceTokenNode {
        seq: event.seq,
        tokens: heuristic,
        heuristic_tokens: heuristic,
    };
    match &event.surface_op {
        SurfaceOp::Append => Ok(SurfaceTokenPlan {
            tokens: heuristic,
            delta_tokens: heuristic as i64,
            node,
            target: SurfaceTarget::Append,
        }),
        SurfaceOp::Replace { start_seq, end_seq } => {
            let start_idx = nodes
                .iter()
                .position(|candidate| candidate.seq == *start_seq);
            let end_idx = nodes.iter().position(|candidate| candidate.seq == *end_seq);
            let (Some(start_idx), Some(end_idx)) = (start_idx, end_idx) else {
                return Err(format!(
                    "token surface: replace at seq {} has invalid current range {start_seq}-{end_seq}",
                    event.seq
                ));
            };
            if start_idx > end_idx {
                return Err(format!(
                    "token surface: replace at seq {} has invalid current range {start_seq}-{end_seq}",
                    event.seq
                ));
            }
            let removed: u64 = nodes[start_idx..=end_idx]
                .iter()
                .map(|candidate| candidate.heuristic_tokens)
                .sum();
            Ok(SurfaceTokenPlan {
                tokens: heuristic,
                delta_tokens: heuristic as i64 - removed as i64,
                node,
                target: SurfaceTarget::Replace { start_idx, end_idx },
            })
        }
    }
}

/// Infallibly commit an already validated surface plan.
pub fn commit_surface_tokens(nodes: &mut Vec<SurfaceTokenNode>, plan: SurfaceTokenPlan) {
    match plan.target {
        SurfaceTarget::Append => nodes.push(plan.node),
        SurfaceTarget::Replace { start_idx, end_idx } => {
            drop(nodes.splice(start_idx..=end_idx, [plan.node]));
        }
    }
}

pub fn surface_total(nodes: &[SurfaceTokenNode]) -> u64 {
    nodes.iter().map(|node| node.tokens).sum()
}

/// Route-priced image occurrence used by exact pricing corrections.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RouteImageOccurrence {
    pub structural_tokens: u64,
    pub estimated_text_tokens: u64,
    pub price: Option<LlmImageRequestPrice>,
}

/// Exact route-priced replacement of structural+heuristic image costs.
pub fn route_price_images(
    structural: &[u64],
    images: &[RouteImageOccurrence],
    prices: &[LlmImageRequestPrice],
) -> Result<u64, String> {
    if prices.len() != images.len() {
        return Err(format!(
            "token meter: route image pricing answered {} prices for {} occurrences",
            prices.len(),
            images.len()
        ));
    }
    let mut total = structural.iter().sum::<u64>();
    for (occurrence, price) in images.iter().zip(prices) {
        total = total
            .saturating_sub(occurrence.structural_tokens)
            .saturating_sub(occurrence.estimated_text_tokens);
        total += price.visual_tokens + text_tokens(&price.text);
    }
    Ok(total)
}

/// Fixed-size measurement fold. Invalid input is retained so measurement replays validation exactly.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementProjection {
    pub header_seq: Option<u64>,
    pub step_start: Option<u64>,
    pub anchor: Option<u64>,
    pub invalid_seq: Option<u64>,
}

impl MeasurementProjection {
    pub fn reset(&mut self, seq: u64) {
        self.header_seq = Some(seq);
        self.step_start = None;
        self.anchor = None;
        self.invalid_seq = None;
    }
    pub fn invalidate(&mut self, seq: u64) {
        self.invalid_seq = Some(seq)
    }
}

/// Derive a message for surface estimation. In native Rust callers provide the already
/// model-visible message; this helper is the narrow projection facade used by integrations.
pub fn derive_event_message(message: &Message) -> RequestMessage {
    RequestMessage::Message(message.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{Message, MessageSource, ToolSchema};

    fn system_message(text: &str) -> RequestMessage {
        RequestMessage::Message(Message::System {
            id: "m1".to_owned(),
            content: vec![ContentBlock::Text {
                text: text.to_owned(),
            }],
            source: MessageSource::SystemPrompt {
                complete: None,
                reset: None,
                sections: None,
            },
        })
    }

    fn user_message(blocks: Vec<ContentBlock>) -> RequestMessage {
        RequestMessage::Message(Message::User {
            id: "m2".to_owned(),
            content: blocks,
            source: MessageSource::User,
        })
    }

    #[test]
    fn typed_estimator_matches_oracle_edge_cases() {
        // Text and reasoning price UTF-16 length plus block overhead.
        assert_eq!(
            estimate_content(&ContentBlock::Text {
                text: "abcd".to_owned()
            }),
            5
        );
        assert_eq!(
            estimate_content(&ContentBlock::Reasoning {
                text: "abcdefgh".to_owned()
            }),
            6
        );
        // Tool calls price name plus arguments.
        assert_eq!(
            estimate_content(&ContentBlock::ToolCall {
                id: "c".to_owned(),
                name: "bash".to_owned(),
                arguments: "{\"a\":1}".to_owned(),
            }),
            7
        );
        // A user message adds role framing: 1 text + 4 block + 4 role.
        assert_eq!(
            estimate_message(&user_message(vec![ContentBlock::Text {
                text: "abcd".to_owned()
            }])),
            9
        );
    }

    #[test]
    fn system_messages_price_oracle_edge_cases() {
        // An empty or whitespace-only prompt prices to zero, not role overhead.
        assert_eq!(estimate_message(&system_message("")), 0);
        assert_eq!(estimate_message(&system_message(" \n ")), 0);
        // Nonempty prompts price text density plus role framing, no block overhead.
        assert_eq!(estimate_message(&system_message("abcdefgh")), 6);
    }

    #[test]
    fn utf16_density_matches_the_oracle_for_non_ascii() {
        // 'é' is one UTF-16 code unit but two UTF-8 bytes: 4 units price to 1+4.
        assert_eq!(
            estimate_content(&ContentBlock::Text {
                text: "éééé".to_owned()
            }),
            5
        );
    }

    #[test]
    fn image_blocks_strip_the_offloaded_mark() {
        let attachment = dsh_llm_llm::units::u085a::ImageAttachmentRef {
            attachment_id: "a".to_owned(),
            width: 1,
            height: 1,
            bytes: 1,
            media_type: "image/png".to_owned(),
            name: None,
        };
        let plain = estimate_content(&ContentBlock::Image {
            attachment: attachment.clone(),
            offloaded: None,
        });
        let offloaded = estimate_content(&ContentBlock::Image {
            attachment,
            offloaded: Some(true),
        });
        assert_eq!(plain, offloaded);
    }

    #[test]
    fn empty_tool_lists_price_to_zero() {
        assert_eq!(estimate_tools(&[]), 0);
        let tools = vec![ToolSchema {
            defer_loading: None,
            name: "bash".to_owned(),
            description: "run a command".to_owned(),
            parameters: serde_json::Map::new(),
        }];
        assert!(estimate_tools(&tools) > 0);
    }
}
