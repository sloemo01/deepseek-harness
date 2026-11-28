//! Basic compaction strategy: token estimation, tail preservation, summary assembly,
//! and durable `surfaceOp: { op: "replace" }` event construction.
//!
//! Ported from `packages/compaction/compaction-basic/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct BasicCompactionConfig {
    pub trigger_tokens: usize,
    pub target_tokens: usize,
    pub keep_recent_messages: usize,
}

impl Default for BasicCompactionConfig {
    fn default() -> Self {
        Self {
            trigger_tokens: 96_000,
            target_tokens: 48_000,
            keep_recent_messages: 6,
        }
    }
}

/// Fast conservative token estimator (~4 UTF-8 bytes per token).
pub fn estimate_message_tokens(message: &Value) -> usize {
    let serialized = message.to_string();
    serialized.len().div_ceil(4)
}

pub fn estimate_total_tokens(messages: &[Value]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

/// Partition messages into `(older_to_summarize, preserved_tail)`.
pub fn split_for_compaction(messages: &[Value], keep_recent: usize) -> (&[Value], &[Value]) {
    if messages.len() <= keep_recent {
        return (&[], messages);
    }
    let split = messages.len() - keep_recent;
    (&messages[..split], &messages[split..])
}

/// Build the durable `compaction/commit` replacement payload with `surfaceOp: { op: "replace" }`.
pub fn build_compaction_replace_payload(summary: &str, preserved_tail: &[Value]) -> Value {
    let mut messages = Vec::with_capacity(preserved_tail.len() + 1);
    messages.push(json!({
        "role": "system",
        "content": format!("<compaction-summary>\n{}\n</compaction-summary>", summary.trim()),
    }));
    messages.extend(preserved_tail.iter().cloned());
    json!({
        "type": "compaction/commit",
        "surfaceOp": { "op": "replace" },
        "data": {
            "summary": summary,
            "messages": messages,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_tail_and_builds_replace_payload() {
        let msgs: Vec<Value> = (0..8)
            .map(|i| json!({ "role": "user", "content": format!("msg-{i}") }))
            .collect();
        let (older, tail) = split_for_compaction(&msgs, 3);
        assert_eq!(older.len(), 5);
        assert_eq!(tail.len(), 3);
        let ev = build_compaction_replace_payload("condensed", tail);
        assert_eq!(ev["surfaceOp"]["op"], "replace");
        assert_eq!(ev["data"]["messages"].as_array().unwrap().len(), 4);
    }
}
