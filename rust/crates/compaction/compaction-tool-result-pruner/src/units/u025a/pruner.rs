//! Deterministic head/middle/tail pruning for current tool-result surface nodes.

use dsh_llm_llm::units::u085a::{ContentBlock, Message, MessageSource};

use super::config::{PRUNE_MARKER, code_point_length, resolve_config};
use super::facade::{ShadowPriceData, ShadowedRange, ToolResultPruneSession};
use super::types::{PruneResult, PrunedEntry, ResolvedConfig, ToolResultPruneConfig};

/// Deterministic head/middle/tail pruning for current tool-result surface nodes.
///
/// Ports `ToolResultPruner` from the TypeScript oracle. The oracle is a cordis
/// service injecting `tokenMeter`; in native Rust the configuration is resolved
/// at construction and the token-meter pricing is bound per call as a closure
/// (see [`super::facade`]).
pub struct ToolResultPruner {
    /// Resolved and immutable character budgets.
    pub config: ResolvedConfig,
}

impl ToolResultPruner {
    /// Construct a pruner, resolving and validating the raw configuration.
    pub fn new(config: ToolResultPruneConfig) -> Result<Self, String> {
        Ok(Self {
            config: resolve_config(config)?,
        })
    }

    /// Measure text content in Unicode code points; non-text blocks cost zero.
    pub fn measure_content(&self, blocks: &[ContentBlock]) -> usize {
        let mut chars = 0;
        for block in blocks {
            if let ContentBlock::Text { text } = block {
                chars += code_point_length(text);
            }
        }
        chars
    }

    /// Replace an over-budget text middle while retaining rich-block order.
    ///
    /// Text slicing is by Unicode code point, not UTF-16 code unit, so a
    /// retained boundary cannot split a surrogate pair. Grapheme clusters may
    /// still split. Returns `None` when the text is within budget.
    pub fn prune_content(
        &self,
        blocks: &[ContentBlock],
    ) -> Result<Option<Vec<ContentBlock>>, String> {
        let total_chars = self.measure_content(blocks);
        if total_chars <= self.config.threshold_chars as usize {
            return Ok(None);
        }

        let removed_start = self.config.head_chars as usize;
        let removed_end = total_chars - self.config.tail_chars as usize;
        let mut pruned: Vec<ContentBlock> = Vec::new();
        let mut consumed = 0usize;
        let mut marker_inserted = false;

        for block in blocks {
            let ContentBlock::Text { text } = block else {
                pruned.push(block.clone());
                continue;
            };

            let points: Vec<char> = text.chars().collect();
            let block_start = consumed;
            let block_end = block_start + points.len();
            let head_end = points.len().min(removed_start.saturating_sub(block_start));
            let tail_start = points.len().min(removed_end.saturating_sub(block_start));
            let intersects_removed = block_start < removed_end && block_end > removed_start;
            let marker = if intersects_removed && !marker_inserted {
                PRUNE_MARKER
            } else {
                ""
            };
            if !marker.is_empty() {
                marker_inserted = true;
            }
            let mut new_text: String = points[..head_end].iter().collect();
            new_text.push_str(marker);
            new_text.extend(points[tail_start..].iter());
            if !new_text.is_empty() {
                pruned.push(ContentBlock::Text { text: new_text });
            }
            consumed = block_end;
        }

        // totalChars > threshold and valid budgets guarantee a removed text span.
        if !marker_inserted {
            return Err("tool-result prune: failed to locate the removed text span".to_owned());
        }
        let chars_after = self.measure_content(&pruned);
        // Config validation fixes the emitted head + marker + tail budget.
        if chars_after > self.config.threshold_chars as usize || chars_after >= total_chars {
            return Err(
                "tool-result prune: replacement must be smaller and within threshold".to_owned(),
            );
        }
        Ok(Some(pruned))
    }

    /// Prune every over-budget tool result from one stable current-surface snapshot.
    ///
    /// Each replacement preserves the complete event data except for `content`,
    /// cites the shadowed node so replay can recover the replacement input, and
    /// is immediately preceded by a `compaction/prune` shadow-price event
    /// pricing the shadowed node through the `estimate_message` pricing
    /// capability, so pure consumers can subtract it without per-node state.
    ///
    /// When the session rejects a replacement the error propagates;
    /// replacements committed earlier in the pass remain durable.
    pub fn prune_session(
        &self,
        session: &mut dyn ToolResultPruneSession,
        estimate_message: impl Fn(&Message) -> u64,
    ) -> Result<PruneResult, String> {
        let mut candidates = Vec::new();
        for seq in session.surface_nodes() {
            if let Some(event) = session.tool_result_event_at(seq) {
                candidates.push(event);
            }
        }

        let mut pruned: Vec<PrunedEntry> = Vec::new();
        let mut chars_removed = 0u64;
        for candidate in candidates {
            let original = &candidate.message;
            let Some(content) = self.prune_content(original.content())? else {
                continue;
            };
            let chars_before = self.measure_content(original.content()) as u64;
            let chars_after = self.measure_content(&content) as u64;
            // `freezeMessage({...original, content})` in the oracle: the message
            // identity, source, and tool metadata are preserved; only content
            // is substituted. Rust values are immutable by construction.
            let message = original.with_content(content);

            // The replacement respreads the complete event data with only
            // `message` substituted, preserving future fields verbatim.
            let mut data = candidate.data.clone();
            if let serde_json::Value::Object(map) = &mut data {
                map.insert(
                    "message".to_owned(),
                    serde_json::to_value(&message)
                        .map_err(|error| format!("tool-result prune: {error}"))?,
                );
            }

            // Shadow-price protocol: the metering event and its replacement are
            // appended synchronously adjacent, so pure consumers subtract the
            // shadowed node's heuristic price without retaining per-node state.
            session.append_shadow_price(ShadowPriceData {
                shadowed_range: ShadowedRange {
                    start: candidate.seq,
                    end: candidate.seq,
                },
                shadowed_seqs: vec![candidate.seq],
                shadowed_token_count: estimate_message(original),
            });
            let replacement_seq = session.append_tool_result_replacement(candidate.seq, data)?;

            let call_id = match original.source() {
                MessageSource::Tool { call_id } => call_id.clone(),
                // The oracle reads `event.data.message.source.callId`; a
                // non-tool source yields `undefined`, which cannot round-trip
                // the durable log — the empty string is the lossless stand-in.
                _ => String::new(),
            };
            pruned.push(PrunedEntry {
                original_seq: candidate.seq,
                replacement_seq,
                call_id,
                chars_before,
                chars_after,
            });
            chars_removed += chars_before - chars_after;
        }
        Ok(PruneResult {
            pruned,
            chars_removed,
        })
    }
}
