//! Inspector-owned Chat coordinates, row matching, and reveal candidate ranking.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Inspector-owned coordinates read from native row metadata. These are not validated
/// registry IDs by themselves; lookup resolves them against current Session-owned objects.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InspectorChatTarget {
    pub anchor_seq: Option<u64>,
    pub call_id: Option<String>,
    pub root_call_id: Option<String>,
    pub node_key: Option<String>,
    pub node_kind: Option<String>,
    pub group_key: Option<String>,
    pub group_part: Option<String>,
    pub turn: Option<u64>,
    pub step: Option<u64>,
}

/// Chat identities enriched with loaded log coordinates before row lookup.
pub type InspectorPickTarget = InspectorChatTarget;

/// Prefer an exact Node part, then its Node, Group, Step, or Turn table row.
pub fn match_chat_node_row(
    target: &InspectorPickTarget,
    rows: &HashMap<String, InspectorChatTarget>,
) -> Option<String> {
    if let Some(node_key) = &target.node_key {
        let nodes: Vec<_> = rows
            .iter()
            .filter(|(_, row)| row.node_key.as_ref() == Some(node_key))
            .collect();
        if let Some((key, _)) = nodes
            .iter()
            .find(|(_, row)| row.group_part == target.group_part)
            .or_else(|| nodes.first())
        {
            return Some((*key).clone());
        }
    }
    if let Some(group_key) = &target.group_key {
        if let Some((key, _)) = rows
            .iter()
            .find(|(_, row)| row.group_key.as_ref() == Some(group_key) && row.node_key.is_none())
        {
            return Some(key.clone());
        }
    }
    let turn_number = target.turn?;
    let turn_rows: Vec<_> = rows
        .iter()
        .filter(|(_, row)| row.turn == Some(turn_number))
        .collect();
    if target.step.is_none() {
        return turn_rows.first().map(|(key, _)| (*key).clone());
    }
    turn_rows
        .iter()
        .find(|(_, row)| row.step == target.step)
        .or_else(|| turn_rows.first())
        .map(|(key, _)| (*key).clone())
}

/// Minimal node coordinates needed for reveal ranking; provider-specific node data stays JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorChatNode {
    pub key: String,
    pub anchor_seq: u64,
    pub kind: String,
    pub visible: bool,
    pub turn: Option<u64>,
    pub step: Option<u64>,
    pub root_call_id: Option<String>,
    pub data: Value,
}

fn nearest<'a>(nodes: &[&'a InspectorChatNode], seq: u64) -> Option<&'a InspectorChatNode> {
    let mut best: Option<&InspectorChatNode> = None;
    for node in nodes {
        if best.is_none_or(|best| node.anchor_seq.abs_diff(seq) < best.anchor_seq.abs_diff(seq)) {
            best = Some(node);
        }
    }
    best
}

fn node_target(node: &InspectorChatNode) -> InspectorChatTarget {
    InspectorChatTarget {
        node_key: Some(node.key.clone()),
        anchor_seq: Some(node.anchor_seq),
        turn: node.turn,
        step: node.step,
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

fn primary_target(
    target: &InspectorChatTarget,
    visible: &[&InspectorChatNode],
) -> InspectorChatTarget {
    if target.node_key.is_some() || target.anchor_seq.is_none() {
        return target.clone();
    }
    let anchor = target.anchor_seq.expect("checked above");
    let in_turn: Vec<_> = visible
        .iter()
        .copied()
        .filter(|node| target.turn.is_none() || node.turn == target.turn)
        .collect();
    let in_step: Vec<_> = in_turn
        .iter()
        .copied()
        .filter(|node| target.step.is_none() || node.step == target.step)
        .collect();
    let root_call_id = target.root_call_id.as_ref().or(target.call_id.as_ref());
    let tool = root_call_id.and_then(|root| {
        visible
            .iter()
            .copied()
            .find(|node| node.kind == "tool-call" && node.root_call_id.as_ref() == Some(root))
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
        resolved.turn = node.turn;
    }
    resolved
}

/// Preserve the primary identity or tool/exact/kind/nearest placement, then rank visible neighbors.
pub fn resolve_chat_reveal_targets(
    target: &InspectorChatTarget,
    nodes: &[InspectorChatNode],
) -> Vec<InspectorChatTarget> {
    let visible: Vec<_> = nodes.iter().filter(|node| node.visible).collect();
    let explicit = target
        .node_key
        .as_ref()
        .and_then(|key| nodes.iter().find(|node| node.key == *key));
    let position = explicit.map(node_target);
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
    let rank = |candidate: &InspectorChatTarget| {
        let same_turn = turn.is_none() || candidate.turn == turn;
        if same_turn && step.is_some() && candidate.step == step {
            0
        } else if same_turn && turn.is_some() {
            1
        } else {
            2
        }
    };
    let mut neighbors: Vec<_> = visible.iter().map(|node| node_target(node)).collect();
    neighbors.sort_by(|left, right| {
        rank(left).cmp(&rank(right)).then_with(|| {
            left.anchor_seq
                .unwrap_or(0)
                .abs_diff(reference_seq)
                .cmp(&right.anchor_seq.unwrap_or(0).abs_diff(reference_seq))
        })
    });
    let mut candidates = vec![primary.clone()];
    let mut seen: HashSet<String> = HashSet::from([target_key(&primary)]);
    for candidate in neighbors {
        let key = target_key(&candidate);
        if seen.insert(key) {
            candidates.push(candidate);
        }
    }
    candidates
}

/// Describe a raw log record without reading another view's model or DOM.
pub fn session_log_chat_target(
    event_type: &str,
    data: &Value,
    seq: u64,
    chunk: Option<&super::stream::StreamChunk>,
) -> InspectorChatTarget {
    let number = |key: &str| data.get(key).and_then(Value::as_u64);
    let string = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
    let mut call_id = match event_type {
        "tool/call" => string("callId"),
        "tool/result" => data
            .get("message")
            .and_then(|message| message.get("source"))
            .and_then(|source| source.get("callId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => string("subCallId"),
    };
    if call_id.is_none() {
        call_id = match chunk {
            Some(super::stream::StreamChunk::ToolCallDelta { id, .. }) => Some(id.clone()),
            Some(super::stream::StreamChunk::BlockEnd { block, .. }) => {
                block.get("id").and_then(Value::as_str).map(str::to_owned)
            }
            _ => None,
        };
    }
    let group_part = match chunk {
        Some(super::stream::StreamChunk::ReasoningDelta { .. }) => Some("reasoning"),
        Some(super::stream::StreamChunk::TextDelta { .. }) => Some("response"),
        Some(super::stream::StreamChunk::BlockStart { block_type, .. }) => {
            match block_type.as_str() {
                "reasoning" => Some("reasoning"),
                "text" => Some("response"),
                _ => None,
            }
        }
        Some(super::stream::StreamChunk::BlockEnd { block, .. }) => {
            match block.get("type").and_then(Value::as_str) {
                Some("reasoning") => Some("reasoning"),
                Some("text") => Some("response"),
                _ => None,
            }
        }
        _ => None,
    }
    .map(str::to_owned);
    InspectorChatTarget {
        anchor_seq: Some(seq),
        node_kind: matches!(
            event_type,
            "assistant/message" | "assistant/attempt" | "assistant/live-chunk"
        )
        .then(|| "assistant-step".to_owned()),
        turn: number("turn"),
        step: number("step"),
        root_call_id: string("rootCallId").filter(|root| Some(root) != call_id.as_ref()),
        call_id,
        group_part,
        ..InspectorChatTarget::default()
    }
}
