//! Session turn outline projection: summarizes each turn's boundaries, prompt excerpt,
//! tools invoked, and terminal status.
//!
//! Ported from `packages/session/session-turn-outline/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TurnOutlineEntry {
    pub turn: u64,
    pub start_seq: u64,
    pub end_seq: Option<u64>,
    pub user_excerpt: String,
    pub tool_names: Vec<String>,
    pub aborted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionTurnOutline {
    pub turns: Vec<TurnOutlineEntry>,
}

impl SessionTurnOutline {
    pub fn apply_event(&mut self, kind: &str, seq: u64, data: &Value) {
        match kind {
            "turn/start" => {
                let turn = data
                    .get("turn")
                    .and_then(Value::as_u64)
                    .unwrap_or(self.turns.len() as u64 + 1);
                self.turns.push(TurnOutlineEntry {
                    turn,
                    start_seq: seq,
                    end_seq: None,
                    user_excerpt: String::new(),
                    tool_names: Vec::new(),
                    aborted: false,
                });
            }
            "message/user" => {
                if let Some(cur) = self.turns.last_mut()
                    && cur.user_excerpt.is_empty()
                    && let Some(text) = data.get("content").and_then(Value::as_str)
                {
                    cur.user_excerpt = text.trim().chars().take(120).collect();
                }
            }
            "tool/call" => {
                if let Some(cur) = self.turns.last_mut()
                    && let Some(name) = data.get("name").and_then(Value::as_str)
                    && !cur.tool_names.iter().any(|n| n == name)
                {
                    cur.tool_names.push(name.to_owned());
                }
            }
            "turn/end" => {
                if let Some(cur) = self.turns.last_mut() {
                    cur.end_seq = Some(seq);
                    cur.aborted = data
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|r| r == "aborted" || r == "cancelled");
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
    fn folds_turn_outline_with_deduped_tools() {
        let mut outline = SessionTurnOutline::default();
        outline.apply_event("turn/start", 0, &json!({ "turn": 1 }));
        outline.apply_event("message/user", 1, &json!({ "content": "Run checks" }));
        outline.apply_event("tool/call", 2, &json!({ "name": "bash" }));
        outline.apply_event("tool/call", 3, &json!({ "name": "bash" }));
        outline.apply_event("turn/end", 4, &json!({ "reason": "completed" }));
        assert_eq!(outline.turns.len(), 1);
        assert_eq!(outline.turns[0].tool_names, vec!["bash"]);
        assert_eq!(outline.turns[0].end_seq, Some(4));
        assert!(!outline.turns[0].aborted);
    }
}
