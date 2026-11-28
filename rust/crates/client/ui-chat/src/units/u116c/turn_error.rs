//! Terminal turn failure Definition.

use serde_json::Value;

use crate::units::u115a::model::{ChatGroupTree, TurnErrorNode};

use super::chat_nodes::{ChatNode, ChatNodeData};
use super::common::{ChatNodeOptions, chat_node};
use super::framework::{
    ConversationMatch, ConversationMatchResult, ConversationNodeContext, SessionEventLike,
};

#[derive(Clone, Debug, PartialEq)]
pub struct TurnErrorFailure {
    pub seq: u64,
    pub time: u64,
    pub message: String,
    pub code: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnErrorState {
    pub turn: u32,
    pub failure: Option<TurnErrorFailure>,
}

fn last_step<State>(context: &ConversationNodeContext<State>) -> u32 {
    context.location().turn().map_or(0, |turn| turn.last_step())
}

/// Convert a durable failure to locale-independent fields safe for Chat.
pub fn display_failure(failure: &Value) -> (Option<String>, String) {
    let Some(record) = failure.as_object() else {
        return (None, failure.to_string());
    };
    let code = record
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_owned);
    // Provider AUTH messages may echo a masked or partially preserved credential.
    if code.as_deref() == Some("AUTH") {
        return (code, String::new());
    }
    let message = record
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| failure.to_string());
    (code, message)
}

/// Failure shown for a turn ending: a recorded error, sign-out cancellation,
/// or restart recovery after the DSH process exited mid-turn.
pub fn end_failure(reason: &Value) -> Option<Value> {
    match reason.get("kind").and_then(Value::as_str) {
        Some("error") => reason.get("error").cloned(),
        Some("aborted") => {
            let inner = reason.get("reason")?;
            if inner.get("kind").and_then(Value::as_str) == Some("hook")
                && inner.get("reason").and_then(Value::as_str)
                    == Some("deepseek-account/signed-out")
            {
                Some(serde_json::json!({
                    "message": "Stopped because you signed out of DeepSeek.",
                    "code": "ACCOUNT_SIGNED_OUT",
                }))
            } else {
                None
            }
        }
        Some("interrupted") => Some(serde_json::json!({
            "message": "The DSH process exited before this turn finished.",
            "code": "INTERRUPTED",
        })),
        _ => None,
    }
}

pub fn failure_from(match_: &ConversationMatch) -> Option<TurnErrorFailure> {
    if match_.event.event_type != "turn/end" {
        return None;
    }
    let failure = end_failure(match_.event.data.get("reason")?)?;
    let (code, message) = display_failure(&failure);
    Some(TurnErrorFailure {
        seq: match_.event.seq,
        time: match_.event.time,
        message,
        code,
    })
}

pub fn fallback_state<State>(context: &ConversationNodeContext<State>) -> Option<TurnErrorState> {
    let end = context.matches.iter().find(|m| failure_from(m).is_some())?;
    let failure = failure_from(end)?;
    Some(TurnErrorState {
        turn: end.event.data_u64("turn")? as u32,
        failure: Some(failure),
    })
}

pub fn turn_error_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    if event.event_type == "turn/start" {
        return event
            .data_u64("turn")
            .map(|turn| ConversationMatchResult::start(turn.to_string()));
    }
    if event.event_type == "turn/end" && event.data.get("reason").and_then(end_failure).is_some() {
        return event
            .data_u64("turn")
            .map(|turn| ConversationMatchResult::update(turn.to_string()));
    }
    None
}

pub fn turn_error_start(match_: &ConversationMatch) -> Result<TurnErrorState, String> {
    if match_.event.event_type != "turn/start" {
        return Err("turn-error start requires turn/start".into());
    }
    let turn = match_
        .event
        .data_u64("turn")
        .ok_or_else(|| "turn-error start requires a numeric turn".to_owned())?
        as u32;
    Ok(TurnErrorState {
        turn,
        failure: None,
    })
}

pub fn turn_error_update(state: &TurnErrorState, match_: &ConversationMatch) -> TurnErrorState {
    match failure_from(match_) {
        Some(failure) => TurnErrorState {
            failure: Some(failure),
            ..state.clone()
        },
        None => state.clone(),
    }
}

pub fn turn_error_build_view_node(
    context: &ConversationNodeContext<TurnErrorState>,
) -> Option<ChatNode> {
    let state = context.state.clone().or_else(|| fallback_state(context))?;
    let failure = state.failure?;
    let node = TurnErrorNode {
        seq: failure.seq,
        time: failure.time,
        turn: state.turn,
        step: last_step(context),
        message: failure.message,
        code: failure.code,
    };
    Some(chat_node(
        context,
        node.seq as f64,
        ChatNodeData::TurnError(node),
        ChatNodeOptions::new().group_tree(ChatGroupTree::Turn),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn auth_message_is_never_retained() {
        let (code, message) = display_failure(&json!({"code":"AUTH","message":"sk-secret"}));
        assert_eq!(code.as_deref(), Some("AUTH"));
        assert_eq!(message, "");
    }

    #[test]
    fn ordinary_user_abort_has_no_failure_row() {
        assert_eq!(
            end_failure(&json!({"kind":"aborted","reason":{"kind":"user"}})),
            None
        );
        assert!(end_failure(&json!({"kind":"interrupted"})).is_some());
    }
}
