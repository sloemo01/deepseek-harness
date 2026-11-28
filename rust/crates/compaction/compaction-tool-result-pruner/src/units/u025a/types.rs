//! Public value types for deterministic tool-result pruning.

use serde::{Deserialize, Serialize};

/// Character-budget policy for deterministic tool-result pruning.
///
/// Mirrors `ToolResultPruneConfig` in the TypeScript oracle. Fields are `f64`
/// because the wire config is numeric JSON and validation must reject
/// non-integer and negative scalars with the oracle's exact error text rather
/// than at deserialization time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolResultPruneConfig {
    /// Prune when total text exceeds this many Unicode code points. Defaults to `8192`.
    pub threshold_chars: Option<f64>,
    /// Maximum leading Unicode code points retained. Defaults to `4096`.
    pub head_chars: Option<f64>,
    /// Maximum trailing Unicode code points retained. Defaults to `1024`.
    pub tail_chars: Option<f64>,
}

/// Validated, detached, deeply immutable pruning configuration.
///
/// Rust value semantics make every copy detached and immutable, matching the
/// oracle's `deepFreeze(structuredClone(resolved))`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedConfig {
    pub threshold_chars: u64,
    pub head_chars: u64,
    pub tail_chars: u64,
}

/// Cited source event and size accounting for one landed surface replacement.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrunedEntry {
    /// Full-fidelity tool-result event shadowed by the replacement.
    pub original_seq: u64,
    /// Newly appended pruned tool-result event.
    pub replacement_seq: u64,
    /// Tool call shared by the original and replacement.
    pub call_id: String,
    /// Original text size in Unicode code points.
    pub chars_before: u64,
    /// Replacement text size in Unicode code points.
    pub chars_after: u64,
}

/// Aggregate outcome of one stable-surface pruning pass.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PruneResult {
    /// Replacements in the snapshotted surface order.
    pub pruned: Vec<PrunedEntry>,
    /// Total Unicode code points removed across replacements.
    pub chars_removed: u64,
}
