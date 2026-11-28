//! Incremental compatibility projection for the composer stats pills and the
//! legacy top-level snapshot fields (`LegacySliceBuilder`).
//!
//! Exact port from `chat-snapshot-builder.ts`. Node payloads stay
//! `serde_json::Value` in this port (see `model.rs`); contribution identity
//! comparisons therefore compare structured values, which notifies exactly
//! when the published content changes.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

use super::model::{ChatConversationViewNode, ChatTimelineSnapshot, data_f64};

/// `PartialAssistant` facts the slice compares (`turn`/`step`/`blocks`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyPartial {
    pub turn: f64,
    pub step: f64,
    pub blocks: Value,
}

/// One node's contribution to the legacy streams (`LegacyContribution`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyContribution {
    pub anchor_seq: f64,
    pub nodes: Vec<Value>,
    pub partial: Option<LegacyPartial>,
    /// The running tool root payload, when the node contributes one.
    pub running: Option<Value>,
}

fn empty_contribution() -> LegacyContribution {
    LegacyContribution::default()
}

fn is_running_tool(block: &Value) -> bool {
    // `isSettledTool`: the settled root carries a `kind` discriminator.
    block
        .as_object()
        .is_some_and(|object| !object.contains_key("kind"))
}

/// Classify one Chat Node's legacy contribution (`legacyContribution`).
pub fn legacy_contribution(raw: &ChatConversationViewNode) -> LegacyContribution {
    // Content-free settled Assistants remain in the finalized compatibility
    // stream so the composer stats pills keep their pre-assembly step counts;
    // hidden running attempts have no final Node to contribute.
    if !raw.visibility.is_visible() && raw.kind != "assistant-step" {
        return empty_contribution();
    }
    let single = |value: &Value| LegacyContribution {
        anchor_seq: raw.anchor_seq,
        nodes: vec![value.clone()],
        partial: None,
        running: None,
    };
    match raw.kind.as_str() {
        "user" | "steering" | "context" | "command" | "turn-error" | "turn-max-tokens"
        | "unknown" => single(&raw.data),
        "compaction" => {
            if raw.data.get("kind").and_then(Value::as_str) == Some("compaction-progress") {
                empty_contribution()
            } else {
                single(&raw.data)
            }
        }
        "assistant-step" => {
            let data = &raw.data;
            if data.get("status").and_then(Value::as_str) == Some("running") {
                if !raw.visibility.is_visible() {
                    return empty_contribution();
                }
                return LegacyContribution {
                    anchor_seq: raw.anchor_seq,
                    nodes: Vec::new(),
                    partial: Some(LegacyPartial {
                        turn: data_f64(data, "turn").unwrap_or(0.0),
                        step: data_f64(data, "step").unwrap_or(0.0),
                        blocks: data.get("blocks").cloned().unwrap_or(Value::Null),
                    }),
                    running: None,
                };
            }
            let nodes = match data.get("finalNode") {
                None => Vec::new(),
                Some(final_node) => vec![final_node.clone()],
            };
            LegacyContribution {
                anchor_seq: raw.anchor_seq,
                nodes,
                partial: None,
                running: None,
            }
        }
        "tool-call" => {
            let root = raw.data.get("root").cloned().unwrap_or(Value::Null);
            if is_running_tool(&root) {
                LegacyContribution {
                    anchor_seq: raw.anchor_seq,
                    nodes: Vec::new(),
                    partial: None,
                    running: Some(root),
                }
            } else {
                LegacyContribution {
                    anchor_seq: raw.anchor_seq,
                    nodes: vec![root],
                    partial: None,
                    running: None,
                }
            }
        }
        "manual-compaction" => {
            let data = &raw.data;
            let mut nodes = vec![data.get("command").cloned().unwrap_or(Value::Null)];
            if let Some(compaction) = data.get("compaction") {
                if !compaction.is_null() {
                    nodes.push(compaction.clone());
                }
            }
            LegacyContribution {
                anchor_seq: raw.anchor_seq,
                nodes,
                partial: None,
                running: None,
            }
        }
        "model-retry" => LegacyContribution {
            anchor_seq: raw.anchor_seq,
            nodes: raw
                .data
                .get("attempts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            partial: None,
            running: None,
        },
        // `turn-tail` and `system-prompt` intentionally make no legacy
        // timeline contribution; every later merge-registered kind too.
        _ => empty_contribution(),
    }
}

fn same_contribution(left: Option<&LegacyContribution>, right: &LegacyContribution) -> bool {
    let Some(left) = left else { return false };
    left.anchor_seq == right.anchor_seq
        && left.partial == right.partial
        && left.running == right.running
        && left.nodes == right.nodes
}

fn update_contribution_index(
    index: &mut BTreeMap<String, LegacyContribution>,
    key: &str,
    contribution: &LegacyContribution,
    present: bool,
) {
    if present {
        index.insert(key.to_string(), contribution.clone());
    } else {
        index.remove(key);
    }
}

fn finalized_contribution_changed(
    previous: Option<&LegacyContribution>,
    next: &LegacyContribution,
) -> bool {
    let previous_nodes: &[Value] = previous.map(|c| c.nodes.as_slice()).unwrap_or(&[]);
    previous_nodes != next.nodes.as_slice()
        || ((!previous_nodes.is_empty() || !next.nodes.is_empty())
            && previous.map(|c| c.anchor_seq) != Some(next.anchor_seq))
}

fn running_contribution_changed(
    previous: Option<&LegacyContribution>,
    next: &LegacyContribution,
) -> bool {
    previous.and_then(|c| c.running.as_ref()) != next.running.as_ref()
        || ((previous.and_then(|c| c.running.as_ref()).is_some() || next.running.is_some())
            && previous.map(|c| c.anchor_seq) != Some(next.anchor_seq))
}

fn partial_contribution_changed(
    previous: Option<&LegacyContribution>,
    next: &LegacyContribution,
) -> bool {
    previous.and_then(|c| c.partial.as_ref()) != next.partial.as_ref()
        || ((previous.and_then(|c| c.partial.as_ref()).is_some() || next.partial.is_some())
            && previous.map(|c| c.anchor_seq) != Some(next.anchor_seq))
}

/// Turn timing facts projected into the legacy slice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegacyTurnTiming {
    pub start_time: f64,
    pub end_time: Option<f64>,
}

/// Compatibility projection backing the composer stats pills and the legacy
/// top-level snapshot fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyConversationSlice {
    pub nodes: Vec<Value>,
    pub turn_timings: BTreeMap<u32, LegacyTurnTiming>,
    pub turn_ends: BTreeMap<u32, f64>,
    pub partial: Option<LegacyPartial>,
    pub running_calls: Vec<Value>,
}

/// Incremental compatibility projection (`LegacySliceBuilder`).
#[derive(Default)]
pub struct LegacySliceBuilder {
    contributions: BTreeMap<String, LegacyContribution>,
    finalized_contributions: BTreeMap<String, LegacyContribution>,
    running_contributions: BTreeMap<String, LegacyContribution>,
    partial_contributions: BTreeMap<String, LegacyContribution>,
    finalized: Vec<Value>,
    running_calls: Vec<Value>,
    partial: Option<LegacyPartial>,
    timeline_signature: Option<ChatTimelineSnapshot>,
    turn_timings: BTreeMap<u32, LegacyTurnTiming>,
    turn_ends: BTreeMap<u32, f64>,
}

impl LegacySliceBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whole-window replacement (`replace`).
    pub fn replace(
        &mut self,
        nodes: &[ChatConversationViewNode],
        timeline: &ChatTimelineSnapshot,
    ) -> LegacyConversationSlice {
        self.contributions.clear();
        self.finalized_contributions.clear();
        self.running_contributions.clear();
        self.partial_contributions.clear();
        for node in nodes {
            let contribution = legacy_contribution(node);
            self.contributions
                .insert(node.key.clone(), contribution.clone());
            self.index_contribution(&node.key, &contribution);
        }
        self.rebuild_finalized();
        self.rebuild_running();
        self.rebuild_partial();
        self.update_timeline(timeline);
        self.snapshot()
    }

    /// Incremental upsert fold (`apply`).
    pub fn apply(
        &mut self,
        upserts: &[ChatConversationViewNode],
        timeline: &ChatTimelineSnapshot,
    ) -> LegacyConversationSlice {
        let mut finalized_changed = false;
        let mut running_changed = false;
        let mut partial_changed = false;
        for node in upserts {
            let contribution = legacy_contribution(node);
            let previous = self.contributions.get(&node.key).cloned();
            if same_contribution(previous.as_ref(), &contribution) {
                continue;
            }
            finalized_changed |= finalized_contribution_changed(previous.as_ref(), &contribution);
            running_changed |= running_contribution_changed(previous.as_ref(), &contribution);
            partial_changed |= partial_contribution_changed(previous.as_ref(), &contribution);
            self.contributions
                .insert(node.key.clone(), contribution.clone());
            self.index_contribution(&node.key, &contribution);
        }
        if finalized_changed {
            self.rebuild_finalized();
        }
        if running_changed {
            self.rebuild_running();
        }
        if partial_changed {
            self.rebuild_partial();
        }
        self.update_timeline(timeline);
        self.snapshot()
    }

    fn index_contribution(&mut self, key: &str, contribution: &LegacyContribution) {
        update_contribution_index(
            &mut self.finalized_contributions,
            key,
            contribution,
            !contribution.nodes.is_empty(),
        );
        update_contribution_index(
            &mut self.running_contributions,
            key,
            contribution,
            contribution.running.is_some(),
        );
        update_contribution_index(
            &mut self.partial_contributions,
            key,
            contribution,
            contribution.partial.is_some(),
        );
    }

    fn rebuild_finalized(&mut self) {
        let mut finalized: Vec<Value> = self
            .finalized_contributions
            .values()
            .flat_map(|value| value.nodes.clone())
            .collect();
        finalized.sort_by(|left, right| {
            node_seq(left)
                .partial_cmp(&node_seq(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if self.finalized != finalized {
            self.finalized = finalized;
        }
    }

    fn rebuild_running(&mut self) {
        let mut contributions: Vec<&LegacyContribution> =
            self.running_contributions.values().collect();
        contributions.sort_by(|left, right| {
            left.anchor_seq
                .partial_cmp(&right.anchor_seq)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let running_calls: Vec<Value> = contributions
            .into_iter()
            .filter_map(|value| value.running.clone())
            .collect();
        if self.running_calls != running_calls {
            self.running_calls = running_calls;
        }
    }

    fn rebuild_partial(&mut self) {
        let mut contributions: Vec<&LegacyContribution> =
            self.partial_contributions.values().collect();
        contributions.sort_by(|left, right| {
            left.anchor_seq
                .partial_cmp(&right.anchor_seq)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let partial = contributions
            .into_iter()
            .rev()
            .find_map(|value| value.partial.clone());
        if self.partial != partial {
            self.partial = partial;
        }
    }

    fn update_timeline(&mut self, timeline: &ChatTimelineSnapshot) {
        if self.timeline_signature.as_ref() == Some(timeline) {
            return;
        }
        self.timeline_signature = Some(timeline.clone());
        let mut turn_timings = BTreeMap::new();
        let mut turn_ends = BTreeMap::new();
        for (turn, boundary) in &timeline.turns {
            if let Some(start) = boundary.start {
                turn_timings.insert(
                    *turn,
                    LegacyTurnTiming {
                        start_time: start.time,
                        end_time: boundary.end.map(|end| end.time),
                    },
                );
            }
            if let Some(end) = boundary.end {
                turn_ends.insert(*turn, end.seq);
            }
        }
        self.turn_timings = turn_timings;
        self.turn_ends = turn_ends;
    }

    fn snapshot(&self) -> LegacyConversationSlice {
        LegacyConversationSlice {
            nodes: self.finalized.clone(),
            turn_timings: self.turn_timings.clone(),
            turn_ends: self.turn_ends.clone(),
            partial: self.partial.clone(),
            running_calls: self.running_calls.clone(),
        }
    }
}

/// The durable `seq` of a finalized node payload.
fn node_seq(node: &Value) -> f64 {
    data_f64(node, "seq").unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u122c::model::{ChatLocation, ChatVisibility};
    use dsh_prelude::serde_json::json;

    fn node(kind: &str, anchor: f64, data: Value) -> ChatConversationViewNode {
        ChatConversationViewNode {
            key: format!("k{anchor}"),
            kind: kind.into(),
            id: "i".into(),
            anchor_seq: anchor,
            location: ChatLocation::Unresolved,
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data,
        }
    }

    #[test]
    fn contributions_by_kind() {
        let user = node("user", 1.0, json!({"seq": 1}));
        let contribution = legacy_contribution(&user);
        assert_eq!(contribution.nodes.len(), 1);

        let running = node(
            "assistant-step",
            2.0,
            json!({"status": "running", "turn": 1, "step": 1, "blocks": []}),
        );
        let contribution = legacy_contribution(&running);
        assert!(contribution.partial.is_some());
        assert!(contribution.nodes.is_empty());

        let settled = node(
            "assistant-step",
            3.0,
            json!({"status": "settled", "turn": 1, "step": 1, "blocks": [], "finalNode": {"seq": 7}}),
        );
        let contribution = legacy_contribution(&settled);
        assert_eq!(contribution.nodes, vec![json!({"seq": 7})]);

        // Running tool root: no `kind` member means still running.
        let tool = node("tool-call", 4.0, json!({"root": {"callId": "c"}}));
        assert!(legacy_contribution(&tool).running.is_some());
        let settled_tool = node("tool-call", 5.0, json!({"root": {"kind": "tool-result"}}));
        let contribution = legacy_contribution(&settled_tool);
        assert!(contribution.running.is_none());
        assert_eq!(contribution.nodes.len(), 1);

        let tail = node("turn-tail", 6.0, json!({}));
        assert!(legacy_contribution(&tail).nodes.is_empty());
    }
}
