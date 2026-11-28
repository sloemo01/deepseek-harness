//! Session statistics projection: turns, steps, tool calls/errors, token usage,
//! compactions, and activity timestamps.
//!
//! Ported from `packages/session/session-stats/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionStats {
    pub event_count: u64,
    pub turn_count: u64,
    pub step_count: u64,
    pub tool_call_count: u64,
    pub tool_error_count: u64,
    pub compaction_count: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub last_event_time_ms: Option<i64>,
}

impl SessionStats {
    pub fn apply_event(&mut self, kind: &str, time_ms: i64, data: &Value) {
        self.event_count += 1;
        self.last_event_time_ms = Some(time_ms);
        match kind {
            "turn/start" => self.turn_count += 1,
            "step/start" => self.step_count += 1,
            "tool/call" => self.tool_call_count += 1,
            "tool/result" => {
                if data
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || data.get("error").is_some()
                {
                    self.tool_error_count += 1;
                }
            }
            "compaction/commit" | "compaction/summary" => self.compaction_count += 1,
            "message/assistant" | "step/end" => {
                if let Some(usage) = data.get("usage") {
                    self.input_tokens += usage
                        .get("inputTokens")
                        .or_else(|| usage.get("prompt_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.output_tokens += usage
                        .get("outputTokens")
                        .or_else(|| usage.get("completion_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.cache_read_tokens += usage
                        .get("cacheReadTokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn accumulates_turns_tools_and_token_usage() {
        let mut s = SessionStats::default();
        s.apply_event("turn/start", 10, &json!({}));
        s.apply_event("step/start", 11, &json!({}));
        s.apply_event("tool/call", 12, &json!({ "name": "bash" }));
        s.apply_event("tool/result", 13, &json!({ "isError": true }));
        s.apply_event(
            "message/assistant",
            14,
            &json!({ "usage": { "inputTokens": 120, "outputTokens": 45, "cacheReadTokens": 80 } }),
        );
        assert_eq!(s.turn_count, 1);
        assert_eq!(s.tool_call_count, 1);
        assert_eq!(s.tool_error_count, 1);
        assert_eq!(s.input_tokens, 120);
        assert_eq!(s.output_tokens, 45);
        assert_eq!(s.cache_read_tokens, 80);
    }
}
