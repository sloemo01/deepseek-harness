//! Narrow integration facades for contracts owned by other migration units.
//!
//! The TypeScript oracle's `pruneSession` drives the `Session` API
//! (`session.surface.nodes`, `session.eventAt`, `session.deriveEventMessage`,
//! `session.append`) and the injected `tokenMeter` service. Neither the
//! session crate nor a service container exists in this workspace yet, so
//! this module defines the narrowest local seams this unit needs; the
//! integration pass binds them to the real implementations.
//!
//! INTEGRATION POINT (`dsh-session`, `dsh-llm-token-meter`): implement
//! [`ToolResultPruneSession`] over the real `Session` and pass
//! `tokenMeter.estimateMessage` as the estimator closure of
//! [`super::ToolResultPruner::prune_session`]. The facade contract, mirroring
//! the TypeScript operations:
//!
//! - `surface_nodes`: snapshot of `[...session.surface.nodes]` in order.
//! - `tool_result_event_at`: `session.eventAt(seq)`, retained only when its
//!   type is `tool/result`; the view carries the complete event `data`
//!   payload (including unknown future fields) plus the message recovered by
//!   `session.deriveEventMessage(event)`.
//! - `append_shadow_price`: `session.append('compaction/prune', data)` with no
//!   surface operation; it must land synchronously adjacent before the
//!   replacement append so pure consumers can subtract the shadowed node's
//!   heuristic price without per-node state.
//! - `append_tool_result_replacement`: `session.append('tool/result', data,
//!   { surfaceOp: { op: 'replace', startSeq: seq, endSeq: seq },
//!     sourceEventSeqs: [seq] })`. Failures propagate as `Err`; replacements
//!   committed earlier in the pass remain durable.

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::Message;

/// Exact wire payload of the `compaction/prune` shadow-price event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShadowPriceData {
    pub shadowed_range: ShadowedRange,
    pub shadowed_seqs: Vec<u64>,
    pub shadowed_token_count: u64,
}

/// Inclusive sequence range shadowed by one replacement.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShadowedRange {
    pub start: u64,
    pub end: u64,
}

/// One `tool/result` surface event as seen by the pruning pass.
pub struct ToolResultSurfaceEvent {
    /// Sequence of the surface node.
    pub seq: u64,
    /// Complete event `data` payload, including unknown future fields; the
    /// replacement respreads it verbatim with only `message` substituted.
    pub data: serde_json::Value,
    /// Tool-result message recovered by `Session.deriveEventMessage`.
    pub message: Message,
}

/// The `Session` surface narrowed to the operations `pruneSession` performs.
pub trait ToolResultPruneSession {
    /// Snapshot of the current stable surface node sequences, in order.
    fn surface_nodes(&self) -> Vec<u64>;
    /// The `tool/result` event at `seq`, or `None` when the sequence does not
    /// resolve to a `tool/result` event.
    fn tool_result_event_at(&self, seq: u64) -> Option<ToolResultSurfaceEvent>;
    /// Append the shadow-price event and return its sequence. Must be
    /// synchronously adjacent to the replacement append that follows it.
    fn append_shadow_price(&mut self, data: ShadowPriceData) -> u64;
    /// Append the replacement `tool/result` event with a single-node `replace`
    /// surface operation citing `original_seq`, returning the new sequence.
    fn append_tool_result_replacement(
        &mut self,
        original_seq: u64,
        data: serde_json::Value,
    ) -> Result<u64, String>;
}
