//! Presentation ordering of visible Chat Nodes.
//!
//! Exact port of `turnProcessPresentations`, `presentationPosition`, and
//! `orderedVisibleChatNodes` from `chat-snapshot-builder.ts`: opening input
//! precedes process candidates, while each synthetic process control sits
//! between them, without changing the relative order of everything else.

use std::collections::BTreeMap;

use super::model::{ChatConversationViewNode, ChatGroupTree, data_f64, is_at_or_outside};

/// Per-turn ordering facts (`TurnProcessPresentation` in the oracle; distinct
/// from the cross-Node presentation projected for renderers).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnOrderingPresentation {
    /// Key of the turn's synthetic `turn-process` control node.
    pub control_key: Option<String>,
    /// The control payload's `controlAnchorSeq`, including currently
    /// ineligible evidence.
    pub control_anchor_seq: Option<f64>,
    pub opening_input_anchor: Option<f64>,
    pub earliest_process_anchor: Option<f64>,
}

/// Gather the ordering presentations of every Turn (`turnProcessPresentations`).
pub fn turn_ordering_presentations(
    nodes: &[ChatConversationViewNode],
) -> BTreeMap<u32, TurnOrderingPresentation> {
    let mut presentations: BTreeMap<u32, TurnOrderingPresentation> = BTreeMap::new();
    for node in nodes {
        if node.kind == "turn-process" {
            let turn = data_f64(&node.data, "turn").unwrap_or(0.0) as u32;
            let entry = presentations.entry(turn).or_default();
            entry.control_key = Some(node.key.clone());
            entry.control_anchor_seq = data_f64(&node.data, "controlAnchorSeq");
        }
    }
    for node in nodes {
        let Some(turn_boundary) = node.location.turn_boundary() else {
            continue;
        };
        let turn = turn_boundary.turn;
        let current = presentations.entry(turn).or_default().clone();
        let Some(control_anchor) = current.control_anchor_seq else {
            if is_at_or_outside(node.group_tree, ChatGroupTree::Turn) {
                continue;
            }
            // No control: the earliest-process anchor is tracked but never
            // consumed, exactly as in the oracle.
            let entry = presentations.entry(turn).or_default();
            entry.earliest_process_anchor = Some(match entry.earliest_process_anchor {
                Some(existing) => existing.min(node.anchor_seq),
                None => node.anchor_seq,
            });
            continue;
        };
        let turn_start_seq = turn_boundary.start.map(|start| start.seq);
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && (Some(control_anchor) == turn_start_seq || node.anchor_seq < control_anchor)
        {
            let entry = presentations.entry(turn).or_default();
            entry.opening_input_anchor = Some(match entry.opening_input_anchor {
                Some(existing) => existing.max(node.anchor_seq),
                None => node.anchor_seq,
            });
            continue;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Turn) {
            continue;
        }
        let entry = presentations.entry(turn).or_default();
        entry.earliest_process_anchor = Some(match entry.earliest_process_anchor {
            Some(existing) => existing.min(node.anchor_seq),
            None => node.anchor_seq,
        });
    }
    presentations
}

/// Resolved sort position of one node (`PresentationPosition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentationPosition {
    pub anchor: f64,
    pub rank: i32,
    pub original_anchor: f64,
}

/// Compute the presentation position of one node (`presentationPosition`).
pub fn presentation_position(
    node: &ChatConversationViewNode,
    presentations: &BTreeMap<u32, TurnOrderingPresentation>,
) -> PresentationPosition {
    let plain = PresentationPosition {
        anchor: node.anchor_seq,
        rank: 0,
        original_anchor: node.anchor_seq,
    };
    let Some(turn_boundary) = node.location.turn_boundary() else {
        return plain;
    };
    let Some(presentation) = presentations.get(&turn_boundary.turn) else {
        return plain;
    };
    if let Some(opening_input_anchor) = presentation.opening_input_anchor {
        if node.anchor_seq < opening_input_anchor
            && !is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
        {
            return PresentationPosition {
                anchor: opening_input_anchor,
                rank: 2,
                original_anchor: node.anchor_seq,
            };
        }
    }
    if presentation.control_key.as_deref() == Some(node.key.as_str()) {
        return match presentation.opening_input_anchor {
            None => PresentationPosition {
                anchor: presentation
                    .earliest_process_anchor
                    .unwrap_or(node.anchor_seq),
                rank: -1,
                original_anchor: node.anchor_seq,
            },
            Some(opening) => PresentationPosition {
                anchor: opening,
                rank: 1,
                original_anchor: node.anchor_seq,
            },
        };
    }
    plain
}

/// Order visible Chat Nodes without changing existing relative order as
/// process eligibility changes (`orderedVisibleChatNodes`).
pub fn ordered_visible_chat_nodes(
    nodes: &[ChatConversationViewNode],
) -> Vec<ChatConversationViewNode> {
    let mut visible: Vec<ChatConversationViewNode> = nodes
        .iter()
        .filter(|node| node.is_visible_chat_node())
        .cloned()
        .collect();
    let presentations = turn_ordering_presentations(&visible);
    // `slice.sort` in JavaScript is stable, and so is Rust's `sort_by`.
    visible.sort_by(|left, right| {
        let left_position = presentation_position(left, &presentations);
        let right_position = presentation_position(right, &presentations);
        left_position
            .anchor
            .partial_cmp(&right_position.anchor)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left_position.rank.cmp(&right_position.rank))
            .then(
                left_position
                    .original_anchor
                    .partial_cmp(&right_position.original_anchor)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then_with(|| left.key.cmp(&right.key))
    });
    visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u122c::model::{
        ChatBoundaryEvent, ChatLocation, ChatLocationStatus, ChatTurnLocation, ChatVisibility,
    };
    use dsh_prelude::serde_json::json;

    fn turn_location(turn: u32, start_seq: Option<f64>) -> ChatLocation {
        ChatLocation::Turn(ChatTurnLocation {
            turn,
            start: start_seq.map(|seq| ChatBoundaryEvent { seq, time: 0.0 }),
            end: None,
            status: ChatLocationStatus::Closed,
        })
    }

    fn node(
        key: &str,
        kind: &str,
        anchor: f64,
        turn: u32,
        tree: Option<ChatGroupTree>,
        data: dsh_prelude::serde_json::Value,
    ) -> ChatConversationViewNode {
        ChatConversationViewNode {
            key: key.into(),
            kind: kind.into(),
            id: key.into(),
            anchor_seq: anchor,
            location: turn_location(turn, Some(1.0)),
            visibility: ChatVisibility::Visible,
            group_tree: tree,
            data,
        }
    }

    #[test]
    fn opening_input_precedes_process_candidates() {
        // Turn 1 starts at seq 1; the control anchor is the start seq, so the
        // user input at seq 2 is opening input and process nodes before it
        // sort right after it, with the control between input and candidates.
        let input = node(
            "input",
            "user",
            2.0,
            1,
            Some(ChatGroupTree::Input),
            json!({"seq": 2}),
        );
        let tool = node("tool", "tool-call", 3.0, 1, None, json!({}));
        let control = node(
            "control",
            "turn-process",
            1.5,
            1,
            None,
            json!({"turn": 1, "controlAnchorSeq": 1.0, "processStartSeq": 3.0}),
        );
        let ordered = ordered_visible_chat_nodes(&[tool.clone(), control.clone(), input.clone()]);
        let keys: Vec<&str> = ordered.iter().map(|node| node.key.as_str()).collect();
        assert_eq!(keys, vec!["input", "control", "tool"]);
    }

    #[test]
    fn control_without_opening_input_anchors_at_earliest_process() {
        let control = node(
            "control",
            "turn-process",
            10.0,
            1,
            None,
            json!({"turn": 1, "controlAnchorSeq": 99.0, "processStartSeq": 3.0}),
        );
        let tool = node("tool", "tool-call", 3.0, 1, None, json!({}));
        let ordered = ordered_visible_chat_nodes(&[control.clone(), tool.clone()]);
        let keys: Vec<&str> = ordered.iter().map(|node| node.key.as_str()).collect();
        // Control anchors at the earliest process candidate (3.0) with rank -1,
        // so it precedes the tool itself.
        assert_eq!(keys, vec!["control", "tool"]);
    }
}
