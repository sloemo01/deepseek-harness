//! Tool-result pruner compaction pass: truncates bulky historical `tool` messages while
//! keeping recent tool outputs intact and preserving tool-call/result pairing.
//!
//! Ported from `packages/compaction/compaction-tool-result-pruner/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolResultPrunerConfig {
    pub keep_recent_tool_results: usize,
    pub min_prune_bytes: usize,
    pub placeholder: String,
}

impl Default for ToolResultPrunerConfig {
    fn default() -> Self {
        Self {
            keep_recent_tool_results: 4,
            min_prune_bytes: 2048,
            placeholder: "[pruned historical tool output]".into(),
        }
    }
}

/// Prune oversized historical `role == "tool"` messages, returning `(pruned_messages, pruned_count)`.
pub fn prune_historical_tool_results(
    messages: &[Value],
    cfg: &ToolResultPrunerConfig,
) -> (Vec<Value>, usize) {
    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.get("role").and_then(Value::as_str) == Some("tool"))
        .map(|(i, _)| i)
        .collect();

    let protected_start = tool_indices
        .len()
        .saturating_sub(cfg.keep_recent_tool_results);
    let pruneable: std::collections::HashSet<usize> =
        tool_indices[..protected_start].iter().copied().collect();

    let mut out = messages.to_vec();
    let mut pruned = 0usize;
    for (idx, msg) in out.iter_mut().enumerate() {
        if !pruneable.contains(&idx) {
            continue;
        }
        if let Some(content) = msg.get("content").and_then(Value::as_str)
            && content.len() >= cfg.min_prune_bytes
            && let Some(obj) = msg.as_object_mut()
        {
            obj.insert("content".into(), Value::String(cfg.placeholder.clone()));
            pruned += 1;
        }
    }
    (out, pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn prunes_old_large_tool_outputs_but_keeps_recent() {
        let big = "x".repeat(4000);
        let msgs = vec![
            json!({ "role": "tool", "content": big }),
            json!({ "role": "tool", "content": big }),
        ];
        let cfg = ToolResultPrunerConfig {
            keep_recent_tool_results: 1,
            min_prune_bytes: 100,
            ..Default::default()
        };
        let (res, count) = prune_historical_tool_results(&msgs, &cfg);
        assert_eq!(count, 1);
        assert_eq!(res[0]["content"], cfg.placeholder);
        assert_eq!(res[1]["content"].as_str().unwrap().len(), 4000);
    }
}
