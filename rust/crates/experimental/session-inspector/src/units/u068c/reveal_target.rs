//! Precise and nearby Chat reveal candidates from the Inspector's loaded Chat snapshot.

use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

use super::chat_types::{ChatNode, ConversationLocation};
pub use crate::units::u068b::targets::{InspectorChatTarget, InspectorPickTarget};

fn coordinates(location: &ConversationLocation) -> (Option<u64>, Option<u64>) {
    location.coordinates()
}

fn nearest<'a>(nodes: &[&'a Arc<ChatNode>], seq: u64) -> Option<&'a Arc<ChatNode>> {
    let mut best: Option<&Arc<ChatNode>> = None;
    for node in nodes {
        if best.is_none_or(|best| node.anchor_seq.abs_diff(seq) < best.anchor_seq.abs_diff(seq)) {
            best = Some(*node);
        }
    }
    best
}

fn tool_root_call_id(node: &ChatNode) -> Option<&str> {
    if node.kind != "tool-call" {
        return None;
    }
    node.data
        .value
        .get("root")
        .and_then(|root| root.get("callId"))
        .and_then(Value::as_str)
}

fn primary_target(target: &InspectorChatTarget, visible: &[&Arc<ChatNode>]) -> InspectorChatTarget {
    if target.node_key.is_some() || target.anchor_seq.is_none() {
        return target.clone();
    }
    let anchor = target.anchor_seq.expect("anchor checked above");
    let in_turn: Vec<_> = visible
        .iter()
        .copied()
        .filter(|node| target.turn.is_none() || coordinates(&node.location).0 == target.turn)
        .collect();
    let in_step: Vec<_> = in_turn
        .iter()
        .copied()
        .filter(|node| target.step.is_none() || coordinates(&node.location).1 == target.step)
        .collect();
    let root_call_id = target.root_call_id.as_ref().or(target.call_id.as_ref());
    let tool = root_call_id.and_then(|root| {
        visible
            .iter()
            .copied()
            .find(|node| tool_root_call_id(node) == Some(root.as_str()))
    });
    let exact = in_step
        .iter()
        .copied()
        .find(|node| node.anchor_seq == anchor);
    let kind = target
        .node_kind
        .as_ref()
        .and_then(|kind| in_step.iter().copied().find(|node| node.kind == *kind));
    let node = tool
        .or(exact)
        .or(kind)
        .or_else(|| nearest(&in_step, anchor))
        .or_else(|| nearest(&in_turn, anchor));
    let Some(node) = node else {
        return target.clone();
    };
    let mut resolved = target.clone();
    resolved.node_key = Some(node.key.clone());
    if resolved.turn.is_none() {
        resolved.turn = coordinates(&node.location).0;
    }
    resolved
}

fn node_target(node: &ChatNode) -> InspectorChatTarget {
    let (turn, step) = coordinates(&node.location);
    InspectorChatTarget {
        node_key: Some(node.key.clone()),
        anchor_seq: Some(node.anchor_seq),
        turn,
        step,
        ..InspectorChatTarget::default()
    }
}

fn target_key(target: &InspectorChatTarget) -> String {
    serde_json::json!([
        target.anchor_seq,
        target.call_id,
        target.root_call_id,
        target.node_key,
        target.node_kind,
        target.group_key,
        target.group_part,
        target.turn,
        target.step,
    ])
    .to_string()
}

fn rank(candidate: &InspectorChatTarget, turn: Option<u64>, step: Option<u64>) -> u8 {
    let same_turn = turn.is_none() || candidate.turn == turn;
    if same_turn && step.is_some() && candidate.step == step {
        0
    } else if same_turn && turn.is_some() {
        1
    } else {
        2
    }
}

/// Preserve the primary identity or tool/exact/kind/nearest placement, then rank visible neighbors.
/// Explicit-node primaries include missing model coordinates, even when the node is hidden.
/// Request coordinates take precedence over the node's position. Equal-distance candidates retain input order.
pub fn resolve_chat_reveal_targets(
    target: &InspectorChatTarget,
    nodes: &[Arc<ChatNode>],
) -> Vec<InspectorChatTarget> {
    let visible: Vec<_> = nodes.iter().filter(|node| node.visible()).collect();
    let explicit = target
        .node_key
        .as_ref()
        .and_then(|key| nodes.iter().find(|node| node.key == *key));
    let position = explicit.map(|node| node_target(node));
    let reference_seq = target
        .anchor_seq
        .or(position.as_ref().and_then(|target| target.anchor_seq));
    let turn = target
        .turn
        .or(position.as_ref().and_then(|target| target.turn));
    let step = target
        .step
        .or(position.as_ref().and_then(|target| target.step));
    let primary = match position {
        None => primary_target(target, &visible),
        Some(position) => {
            let mut primary = target.clone();
            if primary.anchor_seq.is_none() {
                primary.anchor_seq = position.anchor_seq;
            }
            primary.turn = turn;
            primary.step = step;
            primary
        }
    };
    let Some(reference_seq) = reference_seq else {
        return vec![primary];
    };
    let mut neighbors: Vec<_> = visible.iter().map(|node| node_target(node)).collect();
    neighbors.sort_by(|left, right| {
        rank(left, turn, step)
            .cmp(&rank(right, turn, step))
            .then_with(|| {
                left.anchor_seq
                    .unwrap_or(0)
                    .abs_diff(reference_seq)
                    .cmp(&right.anchor_seq.unwrap_or(0).abs_diff(reference_seq))
            })
    });
    let mut candidates = vec![primary.clone()];
    let mut seen = HashSet::from([target_key(&primary)]);
    for candidate in neighbors {
        let key = target_key(&candidate);
        if seen.insert(key) {
            candidates.push(candidate);
        }
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u068c::chat_types::{
        ChatVisibility, ConversationLocation, DataObject, ObjectHandle, StepLocation, TurnLocation,
    };

    fn location(turn: Option<u64>, step: Option<u64>) -> ConversationLocation {
        match (turn, step) {
            (Some(turn), Some(step)) => ConversationLocation::Step {
                turn: TurnLocation::new(turn),
                step: StepLocation::new(turn, step),
            },
            (Some(turn), None) => ConversationLocation::Turn(TurnLocation::new(turn)),
            _ => ConversationLocation::Session,
        }
    }

    fn node(key: &str, seq: u64) -> Arc<ChatNode> {
        node_at(key, seq, "test", Some(1), Some(1))
    }

    fn node_at(
        key: &str,
        seq: u64,
        kind: &str,
        turn: Option<u64>,
        step: Option<u64>,
    ) -> Arc<ChatNode> {
        Arc::new(ChatNode {
            object: ObjectHandle::new(),
            key: key.to_owned(),
            kind: kind.to_owned(),
            id: key.to_owned(),
            target: "chat".to_owned(),
            anchor_seq: seq,
            location: location(turn, step),
            visibility: ChatVisibility::Visible,
            data: DataObject::object(serde_json::json!({})),
        })
    }

    #[test]
    fn exact_anchor_wins_over_input_order() {
        let candidates = resolve_chat_reveal_targets(
            &InspectorChatTarget {
                anchor_seq: Some(10),
                ..Default::default()
            },
            &[node("later", 30), node("earlier", 10)],
        );
        assert_eq!(candidates[0].node_key.as_deref(), Some("earlier"));
    }

    #[test]
    fn tool_root_wins_before_exact_anchor() {
        let mut tool = node_at("tool", 30, "tool-call", Some(1), Some(1));
        Arc::get_mut(&mut tool).expect("unique tool").data.value = serde_json::json!({
            "root": { "callId": "root-call" }
        });
        let candidates = resolve_chat_reveal_targets(
            &InspectorChatTarget {
                anchor_seq: Some(10),
                call_id: Some("child-call".into()),
                root_call_id: Some("root-call".into()),
                turn: Some(1),
                step: Some(1),
                ..Default::default()
            },
            &[tool, node_at("later", 10, "test", Some(1), Some(1))],
        );
        assert_eq!(candidates[0].node_key.as_deref(), Some("tool"));
    }

    #[test]
    fn step_neighbors_rank_before_turn_then_session_neighbors() {
        let target = InspectorChatTarget {
            anchor_seq: Some(10),
            turn: Some(1),
            step: Some(1),
            ..Default::default()
        };
        let candidates = resolve_chat_reveal_targets(
            &target,
            &[
                node_at("other-turn", 10, "test", Some(2), Some(1)),
                node_at("same-turn", 10, "test", Some(1), Some(2)),
                node_at("same-step", 10, "test", Some(1), Some(1)),
            ],
        );
        let keys: Vec<_> = candidates
            .iter()
            .filter_map(|candidate| candidate.node_key.as_deref())
            .collect();
        assert_eq!(keys, vec!["same-step", "same-turn", "other-turn"]);
    }

    #[test]
    fn hidden_explicit_node_is_primary_but_not_a_neighbor() {
        let mut hidden = node_at("explicit", 10, "assistant-step", Some(1), Some(1));
        Arc::get_mut(&mut hidden).expect("unique hidden").visibility = ChatVisibility::Hidden;
        let target = InspectorChatTarget {
            node_key: Some("explicit".into()),
            ..Default::default()
        };
        let candidates = resolve_chat_reveal_targets(
            &target,
            &[hidden, node_at("neighbor", 11, "test", Some(1), Some(1))],
        );
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].node_key.as_deref(), Some("explicit"));
        assert_eq!(candidates[0].anchor_seq, Some(10));
        assert_eq!(candidates[1].node_key.as_deref(), Some("neighbor"));
    }

    #[test]
    fn no_anchor_returns_only_primary() {
        let target = InspectorChatTarget {
            group_key: Some("group".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_chat_reveal_targets(&target, &[node("n", 1)]),
            vec![target]
        );
    }
}
