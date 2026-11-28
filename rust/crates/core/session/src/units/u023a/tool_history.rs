//! Stateful reconstruction of historical tool definitions for request projection.
//!
//! Mirrors `packages/core/session/src/tool-history.ts`, including series
//! baselines, redeclaration resets, developer-message updates, and fallback
//! behavior for logs written before tool-update emission.

use std::collections::{HashMap, HashSet};

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolHistoryUpdate {
    pub message_id: String,
    pub additions: Vec<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolHistorySnapshot {
    pub tools: Vec<Value>,
    pub updates: Vec<ToolHistoryUpdate>,
}

/// Folds committed headers and developer messages independently of model capability.
#[derive(Debug, Clone, Default)]
pub struct ToolHistoryProjection {
    headers: HashMap<u64, Vec<Value>>,
    declared: HashMap<String, Value>,
    active: Vec<Value>,
    available: HashSet<String>,
    baseline_seq: Option<u64>,
    history: ToolHistorySnapshot,
}

impl ToolHistoryProjection {
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume the next committed event in log order.
    pub fn apply(&mut self, event: &EventEnvelope) -> Result<(), String> {
        if event.kind == "request/header" {
            let tools = event
                .data
                .get("header")
                .and_then(|h| h.get("tools"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            self.headers.insert(event.seq.get(), tools.clone());
            let redeclared = tools.iter().any(|tool| {
                let Some(name) = tool.get("name").and_then(Value::as_str) else {
                    return false;
                };
                self.declared.get(name).is_some_and(|before| before != tool)
            });
            let starts_series = event.data.get("reason").and_then(Value::as_str) == Some("series")
                || event.data.get("startsSeries").and_then(Value::as_bool) == Some(true);
            if self.baseline_seq.is_none() || starts_series || redeclared {
                self.baseline_seq = Some(event.seq.get());
                self.declared = tools
                    .iter()
                    .filter_map(|tool| {
                        tool.get("name")
                            .and_then(Value::as_str)
                            .map(|name| (name.to_owned(), tool.clone()))
                    })
                    .collect();
                self.history = ToolHistorySnapshot {
                    tools: tools.clone(),
                    updates: Vec::new(),
                };
                self.available = tools
                    .iter()
                    .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect();
            }
            self.active = tools;
            return Ok(());
        }

        if event.kind != "developer/message" {
            return Ok(());
        }
        let Some(message) = event.data.get("message") else {
            return Ok(());
        };
        let definitions = event
            .data
            .get("headerSeq")
            .and_then(Value::as_u64)
            .and_then(|seq| self.headers.get(&seq));
        let mut additions = Vec::new();
        if let Some(blocks) = message.get("content").and_then(Value::as_array) {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) != Some("tool-addition") {
                    continue;
                }
                let name = block.get("toolName").and_then(Value::as_str).unwrap_or("");
                let tool = definitions.and_then(|tools| {
                    tools
                        .iter()
                        .find(|tool| tool.get("name").and_then(Value::as_str) == Some(name))
                });
                let Some(tool) = tool else {
                    return Err(format!("tool history: missing definition for {name}"));
                };
                additions.push(tool.clone());
            }
        }
        for tool in &additions {
            if let Some(name) = tool.get("name").and_then(Value::as_str) {
                self.declared.insert(name.to_owned(), tool.clone());
            }
        }
        if let Some(blocks) = message.get("content").and_then(Value::as_array) {
            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("tool-addition") => {
                        if let Some(name) = block.get("toolName").and_then(Value::as_str) {
                            self.available.insert(name.to_owned());
                        }
                    }
                    Some("tool-removal") => {
                        if let Some(name) = block.get("toolName").and_then(Value::as_str) {
                            self.available.remove(name);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.history.updates.push(ToolHistoryUpdate {
            message_id: message
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            additions,
        });
        Ok(())
    }

    /// Read an immutable snapshot; subsequent events do not mutate it.
    pub fn snapshot(&self) -> ToolHistorySnapshot {
        let active_names: HashSet<&str> = self
            .active
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .collect();
        let current_matches = self.active.len() == self.available.len()
            && active_names
                .iter()
                .all(|name| self.available.contains(*name));
        if !current_matches {
            return ToolHistorySnapshot {
                tools: self.active.clone(),
                updates: Vec::new(),
            };
        }
        self.history.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use dsh_prelude::serde_json::json;

    fn ev(kind: &str, seq: u64, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 0,
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }
    }

    #[test]
    fn folds_header_additions_and_removals() {
        let tool = json!({ "name": "read", "description": "Read", "parameters": {} });
        let mut projection = ToolHistoryProjection::new();
        projection
            .apply(&ev(
                "request/header",
                0,
                json!({ "header": { "tools": [tool.clone()] }, "reason": "initial" }),
            ))
            .unwrap();
        projection
            .apply(&ev(
                "developer/message",
                1,
                json!({
                    "headerSeq": 0,
                    "message": { "id": "m1", "role": "developer", "content": [
                        { "type": "tool-addition", "toolName": "read" }
                    ] }
                }),
            ))
            .unwrap();
        let snap = projection.snapshot();
        assert_eq!(snap.tools, vec![tool]);
        assert_eq!(snap.updates.len(), 1);
        assert_eq!(snap.updates[0].message_id, "m1");
    }
}
