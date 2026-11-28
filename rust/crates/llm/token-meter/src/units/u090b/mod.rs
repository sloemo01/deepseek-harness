//! Migration unit `u090b`: token estimates, positional surface folds, route pricing, and usage projections.

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::{
    ContentBlock, LlmImageRequestPrice, Message, RequestMessage, TokenUsage, ToolSchema,
};

pub const CHARS_PER_TOKEN: u64 = 4;
pub const BLOCK_OVERHEAD: u64 = 4;
pub const ROLE_OVERHEAD: u64 = 4;

fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}
fn text_tokens(text: &str) -> u64 {
    ceil_div(text.len() as u64, CHARS_PER_TOKEN)
}

/// Fixed heuristic price for one content block.
pub fn estimate_content(block: &ContentBlock) -> u64 {
    match block {
        ContentBlock::Text { text } | ContentBlock::Reasoning { text } => {
            text_tokens(text) + BLOCK_OVERHEAD
        }
        ContentBlock::ToolCall {
            name, arguments, ..
        } => text_tokens(name) + text_tokens(arguments) + BLOCK_OVERHEAD,
        other => serde_json::to_string(other)
            .map(|json| text_tokens(&json) + BLOCK_OVERHEAD)
            .unwrap_or(BLOCK_OVERHEAD),
    }
}

pub fn estimate_message(message: &RequestMessage) -> u64 {
    if message.role() == "system" {
        let text = message
            .content()
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.trim()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        return text_tokens(&text) + ROLE_OVERHEAD;
    }
    message.content().iter().map(estimate_content).sum::<u64>() + ROLE_OVERHEAD
}

pub fn estimate_tools(tools: &[ToolSchema]) -> u64 {
    serde_json::to_string(tools)
        .map(|json| text_tokens(&json) + BLOCK_OVERHEAD)
        .unwrap_or(BLOCK_OVERHEAD)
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

/// Fixed-size usage projection state.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UsageProjection {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl UsageProjection {
    pub fn apply(&mut self, usage: &TokenUsage) {
        self.uncached_input_tokens += usage.input_tokens;
        self.output_tokens += usage.output_tokens;
        self.cache_read_tokens += usage.cache_read_tokens.unwrap_or(0);
        self.cache_write_tokens += usage.cache_write_tokens.unwrap_or(0);
    }
    pub fn prompt_side_tokens(&self) -> u64 {
        self.uncached_input_tokens + self.cache_read_tokens + self.cache_write_tokens
    }
    pub fn total_tokens(&self) -> u64 {
        self.prompt_side_tokens() + self.output_tokens
    }
}

/// Context pressure combines committed prompt usage and projected surface movement.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextPressureProjection {
    pub usage: UsageProjection,
    pub surface_tokens: u64,
}

impl ContextPressureProjection {
    pub fn projected_tokens(&self) -> u64 {
        self.usage.prompt_side_tokens() + self.surface_tokens
    }
    pub fn ratio(&self, context_window: u64) -> f64 {
        if context_window == 0 {
            return 0.0;
        }
        self.projected_tokens() as f64 / context_window as f64
    }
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
