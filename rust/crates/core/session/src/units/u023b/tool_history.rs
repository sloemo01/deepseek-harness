//! Stateful reconstruction of historical tool definitions for request projection.
//!
//! Ported from `packages/core/session/src/tool-history.ts`. Tool schemas stay
//! lossless JSON because their wire shape is owned by `dsh-llm` and extended by
//! providers; this projection only depends on `name`, stable serialized
//! identity, header membership, and immutable snapshots.

use std::collections::{HashMap, HashSet};

use dsh_core::ids::SessionSeq;
use dsh_llm_llm::units::u085b::ToolSchema;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use super::types::{SessionEvent, canonical_json_string};

/// One resolved historical tool-update record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolHistoryUpdate {
    pub message_id: String,
    pub additions: Vec<ToolSchema>,
}

/// Immutable request snapshot of the current baseline and resolved updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolHistory {
    pub tools: Vec<ToolSchema>,
    pub updates: Vec<ToolHistoryUpdate>,
}

impl Default for ToolHistory {
    fn default() -> Self {
        Self {
            tools: Vec::new(),
            updates: Vec::new(),
        }
    }
}

fn decode_tool(value: &Value) -> Result<ToolSchema, String> {
    dsh_prelude::serde_json::from_value(value.clone()).map_err(|error| error.to_string())
}

fn json_u64(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return Some(integer);
    }
    let number = value.as_f64()?;
    (number.is_finite() && number.fract() == 0.0 && number >= 0.0).then_some(number as u64)
}

fn serialized(tool: &ToolSchema) -> String {
    canonical_json_string(
        &dsh_prelude::serde_json::to_value(tool).expect("ToolSchema is JSON-serializable"),
    )
}

/// Folds committed headers and developer messages independently of model capability.
#[derive(Debug, Default)]
pub struct ToolHistoryProjection {
    /// Historical declarations indexed by the header sequence referenced by additions.
    headers: HashMap<SessionSeq, Vec<ToolSchema>>,
    /// Definitions retained in the current declaration series, including removed tools.
    declared: HashMap<String, ToolSchema>,
    /// Active definitions from the latest request header.
    active: Vec<ToolSchema>,
    /// Active names reconstructed from the baseline and recorded updates.
    available: HashSet<String>,
    /// Header that starts the current declaration series.
    baseline_seq: Option<SessionSeq>,
    /// Snapshot of the current baseline and resolved updates.
    history: ToolHistory,
}

impl ToolHistoryProjection {
    /// Create an empty projection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume the next committed event in log order.
    pub fn apply(&mut self, event: &SessionEvent) -> Result<(), String> {
        if event.kind == "request/header" {
            let raw_tools = event
                .data
                .get("header")
                .and_then(|header| header.get("tools"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let tools = raw_tools
                .iter()
                .map(decode_tool)
                .collect::<Result<Vec<_>, _>>()?;
            self.headers.insert(event.seq, tools.clone());
            let redeclared = tools.iter().any(|tool| {
                self.declared
                    .get(&tool.name)
                    .is_some_and(|before| serialized(before) != serialized(tool))
            });
            let starts_series =
                event.data.get("startsSeries").and_then(Value::as_bool) == Some(true);
            let series_reason = event.data.get("reason").and_then(Value::as_str) == Some("series");
            if self.baseline_seq.is_none() || series_reason || starts_series || redeclared {
                self.baseline_seq = Some(event.seq);
                self.declared = tools
                    .iter()
                    .map(|tool| (tool.name.clone(), tool.clone()))
                    .collect();
                self.history = ToolHistory {
                    tools: tools.clone(),
                    updates: Vec::new(),
                };
                self.available = tools.iter().map(|tool| tool.name.clone()).collect();
            }
            self.active = tools;
            return Ok(());
        }

        if event.kind != "developer/message" {
            return Ok(());
        }
        let message = event.data.get("message").cloned().unwrap_or(Value::Null);
        let header_seq = event
            .data
            .get("headerSeq")
            .and_then(json_u64)
            .and_then(|seq| SessionSeq::try_from(seq).ok());
        let empty = Vec::new();
        let definitions = header_seq
            .and_then(|seq| self.headers.get(&seq))
            .unwrap_or(&empty);
        let content = message
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut additions = Vec::new();
        for block in &content {
            if block.get("type").and_then(Value::as_str) != Some("tool-addition") {
                continue;
            }
            let name = block.get("toolName").and_then(Value::as_str).unwrap_or("");
            let Some(tool) = definitions.iter().find(|tool| tool.name == name) else {
                return Err(format!("tool history: missing definition for {name}"));
            };
            additions.push(tool.clone());
        }
        for tool in &additions {
            self.declared.insert(tool.name.clone(), tool.clone());
        }
        for block in &content {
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
    pub fn snapshot(&self) -> ToolHistory {
        let active_matches_available = self.active.len() == self.available.len()
            && self
                .active
                .iter()
                .all(|tool| self.available.contains(&tool.name));
        if !active_matches_available {
            return ToolHistory {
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
    use dsh_prelude::serde_json::json;

    fn event(kind: &str, seq: u64, data: Value) -> SessionEvent {
        SessionEvent {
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
    fn folds_series_updates_and_falls_back_without_matching_update() {
        let search = json!({"name":"search","description":"Search","parameters":{}});
        let fetch = json!({"name":"fetch","description":"Fetch","parameters":{}});
        let mut projection = ToolHistoryProjection::new();
        projection
            .apply(&event(
                "request/header",
                0,
                json!({"reason":"initial","header":{"config":{"provider":"test","model":"test"},"tools":[search.clone()]}}),
            ))
            .unwrap();
        assert_eq!(
            projection.snapshot().tools,
            vec![decode_tool(&search).unwrap()]
        );
        projection
            .apply(&event(
                "request/header",
                1,
                json!({"reason":"change","header":{"config":{"provider":"test","model":"test"},"tools":[search.clone(),fetch.clone()]}}),
            ))
            .unwrap();
        assert_eq!(
            projection.snapshot(),
            ToolHistory {
                tools: vec![decode_tool(&search).unwrap(), decode_tool(&fetch).unwrap()],
                updates: vec![]
            }
        );
        projection
            .apply(&event(
                "developer/message",
                2,
                json!({"turn":1,"step":1,"headerSeq":1,"message":{"id":"m","role":"developer","source":{"kind":"test"},"content":[{"type":"tool-addition","toolName":"fetch"}]}}),
            ))
            .unwrap();
        let history = projection.snapshot();
        assert_eq!(history.tools, vec![decode_tool(&search).unwrap()]);
        assert_eq!(history.updates[0].message_id, "m");
        assert_eq!(
            history.updates[0].additions,
            vec![decode_tool(&fetch).unwrap()]
        );
    }

    #[test]
    fn numeric_json_spellings_do_not_redeclare_tools() {
        let integer = json!({"name":"search","description":"Search","parameters":{"x":1}});
        let float = json!({"name":"search","description":"Search","parameters":{"x":1.0}});
        let mut projection = ToolHistoryProjection::new();
        projection
            .apply(&event(
                "request/header",
                0,
                json!({"reason":"initial","header":{"tools":[integer.clone()]}}),
            ))
            .unwrap();
        projection
            .apply(&event(
                "request/header",
                1,
                json!({"reason":"change","header":{"tools":[float]}}),
            ))
            .unwrap();
        assert_eq!(
            projection.snapshot().tools,
            vec![decode_tool(&integer).unwrap()]
        );
    }

    #[test]
    fn rejects_missing_referenced_definition() {
        let search = json!({"name":"search","description":"Search","parameters":{}});
        let mut projection = ToolHistoryProjection::new();
        projection
            .apply(&event(
                "request/header",
                0,
                json!({"reason":"initial","header":{"tools":[search]}}),
            ))
            .unwrap();
        let err = projection
            .apply(&event(
                "developer/message",
                1,
                json!({"headerSeq":0,"message":{"id":"m","content":[{"type":"tool-addition","toolName":"fetch"}]}}),
            ))
            .unwrap_err();
        assert_eq!(err, "tool history: missing definition for fetch");
    }
}
