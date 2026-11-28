//! Notice Definition for a turn ended at the provider output-token cap.

use crate::units::u115a::model::{AssistantStatus, ChatGroupTree, TurnMaxTokensNode};

use super::chat_nodes::{ChatNode, ChatNodeData};
use super::common::{ChatNodeOptions, chat_node, chat_synthetic_seq_offsets};
use super::framework::{
    ConversationMatch, ConversationMatchResult, ConversationNodeContext, SessionEventLike,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnMaxTokensState {
    pub turn: u32,
    pub seq: u64,
    pub time: u64,
}

fn last_step<State>(context: &ConversationNodeContext<State>) -> u32 {
    context.location().turn().map_or(0, |turn| turn.last_step())
}

/// Anchor the notice between the closing Assistant and turn-tail when a
/// text-bearing closing Assistant exists; otherwise keep the turn/end seq.
pub fn notice_anchor<State>(context: &ConversationNodeContext<State>, seq: u64) -> f64 {
    let location = context.location();
    let Some(turn) = location.turn() else {
        return seq as f64;
    };
    let closing = turn.data.get("turn-tail").and_then(|v| v.get("closing"));
    if closing.is_none_or(|v| v.is_null()) {
        return seq as f64;
    }
    let final_seq = closing
        .and_then(|v| v.get("finalNode"))
        .and_then(|v| v.get("seq"))
        .and_then(serde_json::Value::as_f64);
    final_seq.map_or(seq as f64, |final_seq| {
        final_seq + chat_synthetic_seq_offsets::MAX_TOKENS_NOTICE
    })
}

pub fn state_from(match_: &ConversationMatch) -> Option<TurnMaxTokensState> {
    if match_.event.event_type != "turn/end"
        || match_
            .event
            .data
            .get("reason")
            .and_then(|r| r.get("kind"))
            .and_then(serde_json::Value::as_str)
            != Some("max-tokens")
    {
        return None;
    }
    Some(TurnMaxTokensState {
        turn: match_.event.data_u64("turn")? as u32,
        seq: match_.event.seq,
        time: match_.event.time,
    })
}

pub fn turn_max_tokens_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    if event.event_type == "turn/end"
        && event
            .data
            .get("reason")
            .and_then(|r| r.get("kind"))
            .and_then(serde_json::Value::as_str)
            == Some("max-tokens")
    {
        event
            .data_u64("turn")
            .map(|turn| ConversationMatchResult::start(turn.to_string()))
    } else {
        None
    }
}

pub fn turn_max_tokens_start(match_: &ConversationMatch) -> Result<TurnMaxTokensState, String> {
    state_from(match_)
        .ok_or_else(|| "turn-max-tokens start requires a max-tokens turn/end".to_owned())
}

pub fn turn_max_tokens_build_view_node(
    context: &ConversationNodeContext<TurnMaxTokensState>,
) -> Option<ChatNode> {
    let state = context.state?;
    let node = TurnMaxTokensNode {
        seq: state.seq,
        time: state.time,
        turn: state.turn,
        step: last_step(context),
    };
    let anchor = notice_anchor(context, state.seq);
    Some(chat_node(
        context,
        anchor,
        ChatNodeData::TurnMaxTokens(node),
        ChatNodeOptions::new().group_tree(ChatGroupTree::Turn),
    ))
}
