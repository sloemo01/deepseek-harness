//! Exact port of `conversation-nodes/turn-process-presentation.ts`.
//!
//! Cross-Node presentation facts derived for one Turn process; the projector
//! retains per-Turn presentations and re-derives only affected Turns.

use std::collections::{BTreeMap, BTreeSet};

use super::model::{ChatConversationViewNode, ChatGroupTree, is_at_or_outside};
use super::store::{MutableChatLocationIndex, NodeLookup};

/// Cross-Node presentation facts derived for one Turn process.
///
/// `spec` is the immutable `turn-process` payload (`TurnProcessSpec` in
/// `contract/turn-process.ts`), retained as the node's own data value.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurnProcessPresentation {
    pub turn: u32,
    pub spec: dsh_prelude::serde_json::Value,
    /// Whether the loaded window contains this Turn's `turn/start`.
    pub turn_started: bool,
    pub turn_closed: bool,
    pub has_external_process: bool,
    /// Like `has_external_process`, but a reply from another Step counts only
    /// through its reasoning.
    pub has_non_reply_process: bool,
    /// A visible input after process output prevents one disclosure from
    /// hiding its surrounding groups.
    pub has_interleaved_input: bool,
}

fn node_turn(node: Option<&ChatConversationViewNode>) -> Option<u32> {
    node?.location.coordinates().0
}

fn same_presentation(
    left: Option<&ChatTurnProcessPresentation>,
    right: Option<&ChatTurnProcessPresentation>,
) -> bool {
    left == right
}

fn spec_f64(spec: &dsh_prelude::serde_json::Value, key: &str) -> Option<f64> {
    spec.get(key)
        .and_then(dsh_prelude::serde_json::Value::as_f64)
}

/// Derive one Turn's process presentation (`derivePresentation`).
pub fn derive_presentation(
    turn: u32,
    locations: &MutableChatLocationIndex,
    nodes: &impl NodeLookup,
) -> Option<ChatTurnProcessPresentation> {
    let keys = locations.get_turn(turn);
    let control = keys
        .iter()
        .filter_map(|key| nodes.get(key))
        .find(|node| node.kind == "turn-process")?;
    let spec = control.data.clone();
    let location = control.location.clone();
    let turn_boundary = location.turn_boundary()?.clone();
    let control_anchor_seq = spec_f64(&spec, "controlAnchorSeq").unwrap_or(0.0);
    let process_start_seq = spec_f64(&spec, "processStartSeq").unwrap_or(0.0);
    let answer_anchor_seq = spec.get("answerAnchorSeq").and_then(|value| {
        if value.is_null() {
            None
        } else {
            value.as_f64()
        }
    });
    // `answerAnchorSeq !== null` in the oracle distinguishes present-but-null
    // from a number; preserve the exact three-state reading.
    let answer_anchor_present = !spec
        .get("answerAnchorSeq")
        .map(|value| value.is_null())
        .unwrap_or(true);
    let answer_anchor_seq = if answer_anchor_present {
        answer_anchor_seq
    } else {
        None
    };
    let answer_step = spec.get("answerStep").and_then(|value| {
        if value.is_null() {
            None
        } else {
            value.as_f64()
        }
    });

    let turn_start_seq = turn_boundary.start.map(|start| start.seq);
    let mut opening_human_anchor: Option<f64> = None;
    for key in keys {
        let Some(node) = nodes.get(key) else { continue };
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && (Some(control_anchor_seq) == turn_start_seq || node.anchor_seq < control_anchor_seq)
        {
            opening_human_anchor = Some(match opening_human_anchor {
                Some(current) => current.max(node.anchor_seq),
                None => node.anchor_seq,
            });
        }
    }

    let mut has_external_process = false;
    let mut has_non_reply_process = false;
    let mut has_interleaved_input = false;
    for key in keys {
        let Some(node) = nodes.get(key) else { continue };
        if !node.is_visible_chat_node() || node.kind == "turn-process" {
            continue;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && opening_human_anchor.is_none_or(|anchor| node.anchor_seq > anchor)
        {
            has_interleaved_input = true;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
            || node.anchor_seq < process_start_seq
            || (answer_anchor_seq.is_some_and(|anchor| node.anchor_seq >= anchor))
        {
            continue;
        }
        let node_step = super::model::data_f64(&node.data, "step");
        let is_answer_step =
            node.kind == "assistant-step" && answer_step.is_some() && node_step == answer_step;
        if node.kind != "assistant-step" || answer_step.is_none() || !is_answer_step {
            has_external_process = true;
            // When every reply stays visible, another Step's reply folds only
            // its reasoning.
            let has_reasoning = node.kind == "assistant-step"
                && node
                    .data
                    .get("blocks")
                    .and_then(dsh_prelude::serde_json::Value::as_array)
                    .is_some_and(|blocks| {
                        blocks.iter().any(|block| {
                            block
                                .get("kind")
                                .and_then(dsh_prelude::serde_json::Value::as_str)
                                == Some("reasoning")
                                && block
                                    .get("text")
                                    .and_then(dsh_prelude::serde_json::Value::as_str)
                                    .is_some_and(|text| !text.trim().is_empty())
                        })
                    });
            if node.kind != "assistant-step" || has_reasoning {
                has_non_reply_process = true;
            }
        }
    }
    Some(ChatTurnProcessPresentation {
        turn,
        spec,
        turn_started: turn_boundary.start.is_some(),
        turn_closed: turn_boundary.status == super::model::ChatLocationStatus::Closed,
        has_external_process,
        has_non_reply_process,
        has_interleaved_input,
    })
}

/// Mutable projection of cross-Node process layout facts by Turn.
#[derive(Debug, Default)]
pub struct ChatTurnProcessProjector {
    presentations: BTreeMap<u32, ChatTurnProcessPresentation>,
}

impl ChatTurnProcessProjector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read the retained process presentation for a Node's Turn.
    pub fn get(
        &self,
        node: Option<&ChatConversationViewNode>,
    ) -> Option<&ChatTurnProcessPresentation> {
        let turn = node_turn(node)?;
        self.presentations.get(&turn)
    }

    /// Replace every projected Turn; returns Turns whose presentation changed.
    pub fn replace(
        &mut self,
        order: &[String],
        locations: &MutableChatLocationIndex,
        nodes: &impl NodeLookup,
    ) -> BTreeSet<u32> {
        let mut turns = BTreeSet::new();
        for key in order {
            if let Some(turn) = node_turn(nodes.get(key)) {
                turns.insert(turn);
            }
        }
        let mut changed = BTreeSet::new();
        let all: BTreeSet<u32> = self
            .presentations
            .keys()
            .copied()
            .chain(turns.iter().copied())
            .collect();
        for turn in all {
            let next = if turns.contains(&turn) {
                derive_presentation(turn, locations, nodes)
            } else {
                None
            };
            if self.set(turn, next) {
                changed.insert(turn);
            }
        }
        changed
    }

    /// Recompute selected Turns after incremental Node changes.
    pub fn update(
        &mut self,
        turns: &BTreeSet<u32>,
        locations: &MutableChatLocationIndex,
        nodes: &impl NodeLookup,
    ) -> BTreeSet<u32> {
        let mut changed = BTreeSet::new();
        for turn in turns {
            if self.set(*turn, derive_presentation(*turn, locations, nodes)) {
                changed.insert(*turn);
            }
        }
        changed
    }

    fn set(&mut self, turn: u32, next: Option<ChatTurnProcessPresentation>) -> bool {
        let current = self.presentations.get(&turn);
        if same_presentation(current, next.as_ref()) {
            return false;
        }
        match next {
            Some(presentation) => {
                self.presentations.insert(turn, presentation);
            }
            None => {
                self.presentations.remove(&turn);
            }
        }
        true
    }
}
