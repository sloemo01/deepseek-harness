//! Cross-Node process layout facts by Turn.

use std::collections::{BTreeMap, BTreeSet};

use crate::units::u115a::model::{AssistantBlock, ChatGroupTree, is_at_or_outside};

use super::chat_nodes::{
    ChatLocationNodeIndex, ChatNode, ChatNodeData, ChatNodeStore, ChatTurnProcessPresentation,
};
use super::framework::LocationStatus;

pub fn node_turn(node: Option<&ChatNode>) -> Option<u32> {
    node.and_then(|node| node.location.coordinates().0)
}

pub fn same_presentation(
    left: Option<&ChatTurnProcessPresentation>,
    right: Option<&ChatTurnProcessPresentation>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.spec == right.spec
                && left.turn == right.turn
                && left.turn_started == right.turn_started
                && left.turn_closed == right.turn_closed
                && left.has_external_process == right.has_external_process
                && left.has_non_reply_process == right.has_non_reply_process
                && left.has_interleaved_input == right.has_interleaved_input
        }
        _ => false,
    }
}

pub fn derive_presentation(
    turn: u32,
    locations: &ChatLocationNodeIndex,
    nodes: &ChatNodeStore,
) -> Option<ChatTurnProcessPresentation> {
    let keys = locations.get_turn(turn);
    let control = keys
        .iter()
        .filter_map(|key| nodes.get(key))
        .find(|node| node.kind == "turn-process")?;
    let ChatNodeData::TurnProcess(spec) = &control.data else {
        return None;
    };
    let turn_location = control.location.turn()?;

    let mut opening_human_anchor = None::<f64>;
    for key in keys {
        let Some(node) = nodes.get(key) else { continue };
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && (turn_location
                .start
                .as_ref()
                .is_some_and(|start| start.seq == spec.control_anchor_seq)
                || node.anchor_seq < spec.control_anchor_seq as f64)
        {
            opening_human_anchor = Some(
                opening_human_anchor
                    .map_or(node.anchor_seq, |current| current.max(node.anchor_seq)),
            );
        }
    }

    let mut has_external_process = false;
    let mut has_non_reply_process = false;
    let mut has_interleaved_input = false;
    for key in keys {
        let Some(node) = nodes.get(key) else { continue };
        if !node.is_visible() || node.kind == "turn-process" {
            continue;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && opening_human_anchor.is_none_or(|anchor| node.anchor_seq > anchor)
        {
            has_interleaved_input = true;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
            || node.anchor_seq < spec.process_start_seq as f64
            || spec
                .answer_anchor_seq
                .is_some_and(|anchor| node.anchor_seq >= anchor as f64)
        {
            continue;
        }
        let answer_step_block = match &node.data {
            ChatNodeData::AssistantStep(data) => Some(data),
            _ => None,
        };
        if answer_step_block.is_none()
            || spec.answer_step.is_none()
            || answer_step_block.is_some_and(|data| Some(data.step) != spec.answer_step)
        {
            has_external_process = true;
            let non_reply = match &node.data {
                ChatNodeData::AssistantStep(data) => data.blocks.iter().any(|block| {
                    matches!(block, AssistantBlock::Reasoning { text } if !text.trim().is_empty())
                }),
                _ => true,
            };
            if non_reply {
                has_non_reply_process = true;
            }
        }
    }

    Some(ChatTurnProcessPresentation {
        turn,
        spec: spec.clone(),
        turn_started: turn_location.start.is_some(),
        turn_closed: turn_location.status == LocationStatus::Closed,
        has_external_process,
        has_non_reply_process,
        has_interleaved_input,
    })
}

/// Mutable projection of cross-Node process layout facts by Turn.
#[derive(Clone, Debug, Default)]
pub struct ChatTurnProcessProjector {
    presentations: BTreeMap<u32, ChatTurnProcessPresentation>,
}

impl ChatTurnProcessProjector {
    /// Read the retained process presentation for a Node's Turn.
    pub fn get(&self, node: Option<&ChatNode>) -> Option<&ChatTurnProcessPresentation> {
        self.presentations.get(&node_turn(node)?)
    }

    /// Replace every projected Turn. Returns Turns whose presentation changed.
    pub fn replace(
        &mut self,
        order: &[String],
        locations: &ChatLocationNodeIndex,
        nodes: &ChatNodeStore,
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
        locations: &ChatLocationNodeIndex,
        nodes: &ChatNodeStore,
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
            Some(next) => {
                self.presentations.insert(turn, next);
            }
            None => {
                self.presentations.remove(&turn);
            }
        }
        true
    }
}
