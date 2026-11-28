//! Keyless LLM replay: exact request capture matching and deterministic chunks.

use std::collections::VecDeque;

use dsh_prelude::serde_json::Value as JsonValue;

/// One model exposed by a replay-only provider catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayModelConfig {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub context_window: Option<u32>,
    pub input_modalities: Vec<String>,
    pub default_max_tokens: Option<u32>,
    pub image_token_cost: Option<u32>,
}

/// Recorded response belonging to one canonicalized request.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayTurn {
    pub request: JsonValue,
    pub chunks: Vec<JsonValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReplayMismatch {
    pub message: String,
}

impl std::fmt::Display for ReplayMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ReplayMismatch {}

fn canonicalize(value: &JsonValue) -> String {
    match value {
        JsonValue::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            let inner = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        dsh_prelude::serde_json::to_string(key).unwrap(),
                        canonicalize(&map[key])
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{inner}}}")
        }
        JsonValue::Array(items) => format!(
            "[{}]",
            items.iter().map(canonicalize).collect::<Vec<_>>().join(",")
        ),
        other => dsh_prelude::serde_json::to_string(other).unwrap(),
    }
}

/// Canonical JSON form used to compare replay requests independently of object key order.
pub fn canonical_replay_json(value: &JsonValue) -> String {
    canonicalize(value)
}

/// Ordered keyless replay script. Every request must consume the next turn exactly.
pub struct LlmReplay {
    turns: VecDeque<ReplayTurn>,
    pub consumed: usize,
}

impl LlmReplay {
    pub fn new(turns: Vec<ReplayTurn>) -> Self {
        Self {
            turns: turns.into(),
            consumed: 0,
        }
    }
    pub fn replay(&mut self, request: &JsonValue) -> Result<Vec<JsonValue>, ReplayMismatch> {
        let Some(turn) = self.turns.front().cloned() else {
            return Err(ReplayMismatch {
                message: "replay script is exhausted".into(),
            });
        };
        if canonicalize(&turn.request) != canonicalize(request) {
            return Err(ReplayMismatch {
                message: format!(
                    "replay request mismatch: expected {}, got {}",
                    canonicalize(&turn.request),
                    canonicalize(request)
                ),
            });
        }
        self.turns.pop_front();
        self.consumed += 1;
        Ok(turn.chunks)
    }
    pub fn finish(self) -> Result<(), ReplayMismatch> {
        if self.turns.is_empty() {
            Ok(())
        } else {
            Err(ReplayMismatch {
                message: format!("replay script has {} unused turns", self.turns.len()),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn canonical_json_sorts_object_keys() {
        assert_eq!(
            canonical_replay_json(&json!({"b":1,"a":{"d":2,"c":3}})),
            "{\"a\":{\"c\":3,\"d\":2},\"b\":1}"
        );
    }
    #[test]
    fn replay_requires_exact_order() {
        let mut replay = LlmReplay::new(vec![ReplayTurn {
            request: json!({"a":1}),
            chunks: vec![json!("x")],
        }]);
        assert!(replay.replay(&json!({"a":2})).is_err());
        assert_eq!(replay.replay(&json!({"a":1})).unwrap(), vec![json!("x")]);
        assert!(replay.finish().is_ok());
    }
}
