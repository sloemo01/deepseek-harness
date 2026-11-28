//! System-prompt surface and request-header prompt card Definitions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u115a::model::ChatVisibility;
use dsh_client_ui_conversation::units::u117a::request_inspection::{
    ConversationPromptSnapshot, RequestPromptChange, RequestPromptChangeKind, SystemPromptNode,
};

use super::chat_nodes::{ChatNode, ChatNodeData, SystemPromptChatData};
use super::common::{ChatNodeOptions, chat_node};
use super::framework::{
    ConversationLocation, ConversationMatch, ConversationMatchResult, ConversationNodeContext,
    SessionEventLike, SurfaceOp,
};

/// System prompt node at one surface position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionedSystem {
    pub position: u64,
    pub node: SystemPromptNode,
}

/// Immutable system-only interpretation of the loaded Session surface.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemPromptState {
    pub first_seq: u64,
    pub uncertain: bool,
    pub nodes: Vec<PositionedSystem>,
    /// Replacement event seq -> inherited surface position.
    pub replacements: BTreeMap<u64, u64>,
    pub effective: Option<SystemPromptNode>,
    pub introduced: Option<SystemPromptNode>,
}

fn extract_text(content: Option<&Value>) -> String {
    let mut parts = Vec::new();
    if let Some(blocks) = content.and_then(Value::as_array) {
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = block.get("text").and_then(Value::as_str)
            {
                parts.push(text);
            }
        }
    }
    parts.join("\n\n").trim().to_owned()
}

/// Apply a system event or positional replacement without retaining ordinary messages.
pub fn inspect_system_prompt(
    previous: Option<&SystemPromptState>,
    event: &SessionEventLike,
) -> SystemPromptState {
    let op = event.surface_op;
    let first_seq = previous.map_or(event.seq, |state| state.first_seq);
    let mut nodes = previous.map_or_else(Vec::new, |state| state.nodes.clone());
    let mut replacements = previous.map_or_else(BTreeMap::new, |state| state.replacements.clone());
    let unknown_endpoint = |seq: u64| seq < first_seq && !replacements.contains_key(&seq);
    let uncertain = previous.is_some_and(|state| state.uncertain)
        || matches!(op, Some(SurfaceOp::Replace { start_seq, end_seq }) if unknown_endpoint(start_seq) || unknown_endpoint(end_seq));
    if uncertain {
        return SystemPromptState {
            first_seq,
            uncertain,
            nodes: Vec::new(),
            replacements: BTreeMap::new(),
            effective: None,
            introduced: None,
        };
    }

    let mut position = event.seq;
    if let Some(SurfaceOp::Replace { start_seq, end_seq }) = op {
        position = replacements.get(&start_seq).copied().unwrap_or(start_seq);
        let end = replacements.get(&end_seq).copied().unwrap_or(end_seq);
        nodes.retain(|item| item.position < position || item.position > end);
        replacements.retain(|_, value| *value < position || *value > end);
        replacements.insert(event.seq, position);
    }

    let mut introduced = None;
    if event.event_type == "system/message" {
        let message = event.data.get("message");
        introduced = Some(SystemPromptNode {
            seq: event.seq,
            time: event.time,
            turn: event.data_u64("turn").unwrap_or(0) as u32,
            step: event.data_u64("step").unwrap_or(0) as u32,
            text: extract_text(message.and_then(|m| m.get("content"))),
            update: op == Some(SurfaceOp::Append)
                && previous
                    .is_some_and(|state| state.nodes.iter().any(|item| !item.node.text.is_empty())),
        });
    }
    if let Some(node) = introduced.clone() {
        nodes.push(PositionedSystem { position, node });
        nodes.sort_by_key(|item| item.position);
    }
    let non_empty: Vec<&PositionedSystem> = nodes
        .iter()
        .filter(|item| !item.node.text.is_empty())
        .collect();
    let surviving = non_empty.last().map(|item| &item.node);
    let text = non_empty
        .iter()
        .map(|item| item.node.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut effective = previous.and_then(|state| state.effective.clone());
    if effective
        .as_ref()
        .map_or(text.is_empty(), |node| node.text != text)
        && (effective.is_some() || !text.is_empty())
    {
        effective = Some(SystemPromptNode {
            seq: event.seq,
            time: event.time,
            turn: surviving.map_or(0, |node| node.turn),
            step: surviving.map_or(0, |node| node.step),
            text,
            update: introduced.as_ref().is_some_and(|node| node.update),
        });
    }
    SystemPromptState {
        first_seq,
        uncertain,
        nodes,
        replacements,
        effective,
        introduced,
    }
}

/// Prompt-card state produced by request/header inspection.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestPromptState {
    pub anchor_seq: f64,
    pub shows_prompt: bool,
    pub turn: Option<u32>,
    pub step: Option<u32>,
    pub prompt: ConversationPromptSnapshot,
    pub change: Option<RequestPromptChange>,
}

/// Place a request's system prompt at the start of its visible message series.
pub fn request_prompt_anchor(
    match_: &ConversationMatch,
    previous: Option<&RequestPromptState>,
    is_initial: bool,
) -> f64 {
    let ConversationLocation::Step { turn, step } = &match_.location else {
        return match_.event.seq as f64;
    };
    if previous.is_none() && !is_initial {
        return match_.event.seq as f64;
    }
    if previous.is_some_and(|state| state.turn == Some(turn.turn) && state.step == Some(step.step))
    {
        return match_.event.seq as f64;
    }
    if step.step == 1 {
        turn.start
            .as_ref()
            .or(step.start.as_ref())
            .map_or(match_.event.seq, |event| event.seq) as f64
    } else {
        step.start
            .as_ref()
            .map_or(match_.event.seq, |event| event.seq) as f64
    }
}

fn current_system_prompt_anchor<State>(context: &ConversationNodeContext<State>) -> Option<f64> {
    let current = context.current.get("chat")?;
    if current.get("kind").and_then(Value::as_str) != Some("system-prompt") {
        return None;
    }
    current.get("anchorSeq").and_then(Value::as_f64)
}

fn current_system_prompt_data<State>(
    context: &ConversationNodeContext<State>,
) -> Option<SystemPromptChatData> {
    let current = context.current.get("chat")?;
    if current.get("kind").and_then(Value::as_str) != Some("system-prompt") {
        return None;
    }
    let data = current.get("data")?;
    Some(SystemPromptChatData {
        text: data.get("text").and_then(Value::as_str)?.to_owned(),
        update: data.get("update").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Keep an already rendered prompt at its page-lifetime presentation anchor.
pub fn stable_request_prompt_anchor<State>(
    context: &ConversationNodeContext<State>,
    match_: &ConversationMatch,
    previous: Option<&RequestPromptState>,
    is_initial: bool,
) -> f64 {
    current_system_prompt_anchor(context)
        .unwrap_or_else(|| request_prompt_anchor(match_, previous, is_initial))
}

/// Match events owned by the system-message Definition.
pub fn system_message_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    if event.event_type == "system/message"
        || matches!(event.surface_op, Some(SurfaceOp::Replace { .. }))
    {
        Some(ConversationMatchResult::start(event.seq.to_string()))
    } else {
        None
    }
}

/// Start system surface interpretation from a durable event and predecessor state.
pub fn system_message_start(
    previous: Option<&SystemPromptState>,
    match_: &ConversationMatch,
) -> Result<SystemPromptState, String> {
    if match_.event.event_type == "assistant/live-chunk" {
        return Err("system-message requires a durable event".into());
    }
    Ok(inspect_system_prompt(previous, &match_.event))
}

/// Build the system-prompt surface node, preserving a hidden existing card when
/// a prepend leaves its prompt order unknown.
pub fn system_message_build_view_node(
    context: &ConversationNodeContext<SystemPromptState>,
) -> Option<ChatNode> {
    let introduced = context
        .state
        .as_ref()
        .and_then(|state| state.introduced.as_ref());
    let valid_initial = context.start.as_ref().is_some_and(|start| {
        start.event.event_type == "system/message"
            && start.event.surface_op == Some(SurfaceOp::Append)
    });
    if introduced.is_none_or(|state| state.text.is_empty()) || !valid_initial {
        let data = current_system_prompt_data(context)?;
        let anchor = current_system_prompt_anchor(context)?;
        return Some(chat_node(
            context,
            anchor,
            ChatNodeData::SystemPrompt(data),
            ChatNodeOptions::new().visibility(ChatVisibility::Hidden),
        ));
    }
    let state = introduced?;
    let anchor = if state.update {
        state.seq as f64
    } else {
        context.start.as_ref().map_or(state.seq as f64, |start| {
            request_prompt_anchor(start, None, true)
        })
    };
    Some(chat_node(
        context,
        anchor,
        ChatNodeData::SystemPrompt(SystemPromptChatData {
            text: state.text.clone(),
            update: state.update,
        }),
        ChatNodeOptions::new(),
    ))
}

/// Match durable request headers.
pub fn request_prompt_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    (event.event_type == "request/header")
        .then(|| ConversationMatchResult::start(event.seq.to_string()))
}

/// Start a request-prompt card using the target-neutral inspectors supplied by
/// uiConversation. The inspectors are closures so the service owner can carry
/// its canonical implementation without Chat importing that feature crate.
pub fn request_prompt_start<State, F>(
    context: &ConversationNodeContext<State>,
    match_: &ConversationMatch,
    previous: Option<&RequestPromptState>,
    system_context: Option<(&SystemPromptState, Option<&ConversationMatch>)>,
    inspect: F,
) -> Result<RequestPromptState, String>
where
    F: FnOnce(
        Option<&ConversationPromptSnapshot>,
        &SessionEventLike,
        Option<&SystemPromptNode>,
    ) -> (ConversationPromptSnapshot, Option<RequestPromptChange>),
{
    if match_.event.event_type != "request/header" {
        return Err("request-prompt start requires request/header".into());
    }
    let system_state = system_context.map(|(state, _)| state);
    let system = system_state.and_then(|state| state.effective.as_ref());
    let (turn, step) = match &match_.location {
        ConversationLocation::Step { turn, step } => (Some(turn.turn), Some(step.step)),
        _ => (None, None),
    };
    let (prompt, change) = inspect(previous.map(|state| &state.prompt), &match_.event, system);
    let system_event = system_context.and_then(|(_, matches)| matches);
    let shown_by_update = system.is_some()
        && system_event.is_some_and(|event| {
            event.event.event_type == "system/message"
                && event.event.surface_op == Some(SurfaceOp::Append)
        })
        && system.is_some_and(|system| system.update || previous.is_none())
        && system.is_some_and(|system| Some(system.turn) == turn && Some(system.step) == step);
    let reason = match_.event.data_str("reason");
    let starts_series = match_
        .event
        .data
        .get("startsSeries")
        .and_then(Value::as_bool)
        == Some(true);
    let change_kind = change.as_ref().map(|change| change.kind);
    Ok(RequestPromptState {
        anchor_seq: stable_request_prompt_anchor(
            context,
            match_,
            previous,
            reason == Some("initial"),
        ),
        shows_prompt: !shown_by_update
            && (previous.is_none()
                || reason != Some("change")
                || starts_series
                || matches!(
                    change_kind,
                    Some(RequestPromptChangeKind::System | RequestPromptChangeKind::SystemAndTools)
                )),
        turn,
        step,
        prompt,
        change,
    })
}

/// Materialize or hide the request-owned system prompt card.
pub fn request_prompt_build_view_node(
    context: &ConversationNodeContext<RequestPromptState>,
) -> Option<ChatNode> {
    let state = context.state.as_ref()?;
    let visible = state.shows_prompt && !state.prompt.system.is_empty();
    if !visible && current_system_prompt_data(context).is_none() {
        return None;
    }
    Some(chat_node(
        context,
        state.anchor_seq,
        ChatNodeData::SystemPrompt(SystemPromptChatData {
            text: state.prompt.system.clone(),
            update: false,
        }),
        ChatNodeOptions::new().visibility(if visible {
            ChatVisibility::Visible
        } else {
            ChatVisibility::Hidden
        }),
    ))
}
