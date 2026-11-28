//! Turn-tail lifecycle, availability, and exact token accounting.

use serde_json::Value;

use crate::units::u115a::model::{
    AssistantBlock, AssistantChatData, ChatGroupTree, TurnTailChatData, TurnTokenUsage,
    TurnTokenUsageRoute,
};

use super::chat_nodes::{ChatLocationNodeIndex, ChatNode, ChatNodeData, ChatNodeStore};
use super::common::{ChatNodeOptions, chat_node, chat_synthetic_seq_offsets};
use super::framework::{
    ConversationMatch, ConversationMatchResult, ConversationNodeContext, SessionEventLike,
};

#[derive(Clone, Debug, PartialEq)]
pub struct TurnTailState {
    pub turn: u32,
    pub end: Option<ConversationMatch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Route {
    provider: String,
    model: String,
}

#[derive(Clone, Debug, PartialEq)]
struct NormalizedAttempt {
    input: u64,
    output: u64,
    total: u64,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    reasoning: Option<u64>,
    route: Option<Route>,
}

#[derive(Clone, Debug, PartialEq)]
enum AttemptState {
    Idle,
    Open {
        turn: u32,
        step: u32,
        sample: Option<Value>,
    },
    FinishClosed {
        turn: u32,
        step: u32,
    },
    Settled {
        turn: u32,
        step: u32,
        by: &'static str,
    },
}

fn u64v(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

fn numeric_field(record: &Value, key: &str) -> Option<Option<u64>> {
    if !record.as_object()?.contains_key(key) {
        return Some(None);
    }
    record.get(key).and_then(Value::as_u64).map(Some)
}

fn last_stream_usage(stream: &Value) -> Option<Value> {
    let chunks = stream.as_array()?;
    chunks.iter().rev().find_map(|chunk| {
        (chunk.get("kind").and_then(Value::as_str) == Some("usage"))
            .then(|| chunk.get("usage").cloned())?
    })
}

fn normalize_usage(usage: &Value, route: Option<Route>) -> Option<NormalizedAttempt> {
    let input = u64v(usage.get("inputTokens"))?;
    let output = u64v(usage.get("outputTokens"))?;
    let cache_read = numeric_field(usage, "cacheReadTokens")?;
    let cache_write = numeric_field(usage, "cacheWriteTokens")?;
    let reasoning = numeric_field(usage, "reasoningTokens")?;
    if reasoning.is_some_and(|value| value > output) {
        return None;
    }
    let known_prompt = input
        .checked_add(cache_read.unwrap_or(0))?
        .checked_add(cache_write.unwrap_or(0))?;
    let total = if let Some(exact) = u64v(usage.get("totalTokens")) {
        let exact_prompt = exact.checked_sub(output)?;
        if exact_prompt < known_prompt {
            return None;
        }
        if cache_read.is_some() && cache_write.is_some() && exact_prompt != known_prompt {
            return None;
        }
        exact
    } else {
        if cache_read.is_none() || cache_write.is_none() {
            return None;
        }
        known_prompt.checked_add(output)?
    };
    Some(NormalizedAttempt {
        input,
        output,
        total,
        cache_read,
        cache_write,
        reasoning,
        route,
    })
}

fn aggregate_attempts(attempts: &[NormalizedAttempt]) -> Option<TurnTokenUsage> {
    if attempts.is_empty() {
        return None;
    }
    let mut input = 0u64;
    let mut output = 0u64;
    let mut total = 0u64;
    for attempt in attempts {
        input = input.checked_add(attempt.input)?;
        output = output.checked_add(attempt.output)?;
        total = total.checked_add(attempt.total)?;
    }
    let optional_sum = |pick: fn(&NormalizedAttempt) -> Option<u64>| -> Option<u64> {
        if attempts.iter().all(|attempt| pick(attempt).is_some()) {
            let mut sum = 0u64;
            for attempt in attempts {
                sum = sum.checked_add(pick(attempt)?)?;
            }
            Some(sum)
        } else {
            None
        }
    };
    let mut routes = Vec::new();
    if attempts.iter().all(|attempt| attempt.route.is_some()) {
        for attempt in attempts {
            let route = attempt.route.clone()?;
            if !routes.iter().any(|seen: &Route| seen == &route) {
                routes.push(route);
            }
        }
    }
    Some(TurnTokenUsage {
        uncached_input_tokens: input,
        output_tokens: output,
        total_tokens: total,
        cache_read_tokens: optional_sum(|a| a.cache_read),
        cache_write_tokens: optional_sum(|a| a.cache_write),
        reasoning_tokens: optional_sum(|a| a.reasoning),
        routes: if attempts.iter().all(|a| a.route.is_some()) {
            Some(
                routes
                    .into_iter()
                    .map(|route| TurnTokenUsageRoute {
                        provider: route.provider,
                        model: route.model,
                    })
                    .collect(),
            )
        } else {
            None
        },
    })
}

fn message_route(message: &Value) -> Option<Route> {
    let source = message.get("source")?;
    let provider = source.get("provider").and_then(Value::as_str)?.to_owned();
    let model = source.get("model").and_then(Value::as_str)?.to_owned();
    (!provider.is_empty() && !model.is_empty()).then_some(Route { provider, model })
}

fn same_attempt(
    turn: u32,
    step: u32,
    candidate_turn: Option<u64>,
    candidate_step: Option<u64>,
) -> bool {
    candidate_turn == Some(turn as u64) && candidate_step == Some(step as u64)
}

/// Exact port of token-meter's complete-turn lifecycle fold.
pub fn derive_turn_token_usage(events: &[SessionEventLike]) -> Option<TurnTokenUsage> {
    let mut state = AttemptState::Idle;
    let mut attempts = Vec::new();
    let mut turn = None::<u32>;
    let mut saw_end = false;
    let mut invalid = false;
    fn close_open(
        state: &AttemptState,
        route: Option<Route>,
        attempts: &mut Vec<NormalizedAttempt>,
    ) -> bool {
        let AttemptState::Open {
            sample: Some(sample),
            ..
        } = state
        else {
            return false;
        };
        let Some(normalized) = normalize_usage(sample, route) else {
            return false;
        };
        attempts.push(normalized);
        true
    }
    for event in events {
        if invalid {
            break;
        }
        let event_turn = event.data_u64("turn");
        if event.event_type == "turn/start" {
            if turn.is_some() || state != AttemptState::Idle {
                invalid = true
            } else {
                turn = event_turn.map(|v| v as u32);
                if turn.is_none() {
                    invalid = true
                }
            }
            continue;
        }
        let Some(current_turn) = turn else {
            invalid = true;
            break;
        };
        if event.event_type == "turn/end" {
            if event_turn != Some(current_turn as u64) || state != AttemptState::Idle || saw_end {
                invalid = true
            } else {
                saw_end = true
            }
            continue;
        }
        if saw_end {
            invalid = true;
            break;
        }
        if event.event_type == "step/start" {
            if event_turn != Some(current_turn as u64) || state != AttemptState::Idle {
                invalid = true
            } else if let Some(step) = event.data_u64("step") {
                state = AttemptState::Open {
                    turn: current_turn,
                    step: step as u32,
                    sample: None,
                };
            } else {
                invalid = true
            }
            continue;
        }
        if event.event_type == "llm/retry-started" {
            let valid = matches!(state, AttemptState::Settled { turn: t, step: s, by: "retry" }
                if t == current_turn && same_attempt(t, s, event_turn, event.data_u64("step")));
            if valid {
                state = AttemptState::Open {
                    turn: current_turn,
                    step: event.data_u64("step")? as u32,
                    sample: None,
                };
            } else {
                invalid = true
            }
            continue;
        }
        if matches!(
            event.event_type.as_str(),
            "assistant/attempt" | "assistant/message"
        ) {
            let valid = matches!(state, AttemptState::Open { turn: t, step: s, .. }
                if t == current_turn && same_attempt(t, s, event_turn, event.data_u64("step")));
            if !valid {
                invalid = true;
                continue;
            }
            let stream = event.data.get("stream").cloned().unwrap_or(Value::Null);
            let stream_usage = last_stream_usage(&stream);
            let route = if event.event_type == "assistant/message" {
                event.data.get("message").and_then(message_route)
            } else {
                None
            };
            if let AttemptState::Open {
                turn: t,
                step: s,
                sample,
            } = &state
            {
                let usage = if event.event_type == "assistant/message" {
                    event
                        .data
                        .get("usage")
                        .cloned()
                        .or(stream_usage)
                        .or_else(|| sample.clone())
                } else {
                    stream_usage.or_else(|| sample.clone())
                };
                state = AttemptState::Open {
                    turn: *t,
                    step: *s,
                    sample: usage,
                };
            }
            if close_open(&state, route, &mut attempts) {
                let (t, s) = match state {
                    AttemptState::Open {
                        turn: t, step: s, ..
                    } => (t, s),
                    _ => unreachable!(),
                };
                state = if event.event_type == "assistant/attempt" {
                    AttemptState::FinishClosed { turn: t, step: s }
                } else {
                    AttemptState::Settled {
                        turn: t,
                        step: s,
                        by: "message",
                    }
                };
            } else {
                invalid = true
            }
            continue;
        }
        if event.event_type == "llm/retry" {
            let valid = !matches!(state, AttemptState::Idle)
                && match &state {
                    AttemptState::Open {
                        turn: t, step: s, ..
                    }
                    | AttemptState::FinishClosed { turn: t, step: s }
                    | AttemptState::Settled {
                        turn: t, step: s, ..
                    } => {
                        *t == current_turn
                            && same_attempt(*t, *s, event_turn, event.data_u64("step"))
                    }
                    AttemptState::Idle => false,
                };
            if !valid {
                invalid = true;
                continue;
            }
            if matches!(state, AttemptState::Open { .. })
                && !close_open(&state, None, &mut attempts)
            {
                invalid = true;
                continue;
            }
            let step = event.data_u64("step")? as u32;
            state = AttemptState::Settled {
                turn: current_turn,
                step,
                by: "retry",
            };
            continue;
        }
        if event.event_type == "step/end" {
            let valid = match &state {
                AttemptState::Open {
                    turn: t, step: s, ..
                }
                | AttemptState::FinishClosed { turn: t, step: s }
                | AttemptState::Settled {
                    turn: t, step: s, ..
                } => *t == current_turn && same_attempt(*t, *s, event_turn, event.data_u64("step")),
                AttemptState::Idle => false,
            };
            if !valid {
                invalid = true;
                continue;
            }
            if matches!(state, AttemptState::Open { .. })
                && !close_open(&state, None, &mut attempts)
            {
                invalid = true;
                continue;
            }
            state = AttemptState::Idle;
        }
    }
    (!invalid && saw_end && state == AttemptState::Idle).then(|| aggregate_attempts(&attempts))?
}

fn has_text(data: &AssistantChatData) -> bool {
    data.final_node.is_some()
        && data
            .blocks
            .iter()
            .any(|block| matches!(block, AssistantBlock::Text { text } if !text.trim().is_empty()))
}

pub fn turn_tail_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    let id = match event.event_type.as_str() {
        "turn/start" | "turn/end" | "tool/call" | "tool/result" => event.data_u64("turn"),
        "assistant/message"
        | "assistant/attempt"
        | "assistant/live-chunk"
        | "step/start"
        | "step/end"
        | "llm/retry"
        | "llm/retry-started" => event.data_u64("turn"),
        _ => None,
    }?;
    let role = if event.event_type == "turn/start" {
        "start"
    } else {
        "update"
    };
    Some(if role == "start" {
        ConversationMatchResult::start(id.to_string())
    } else {
        ConversationMatchResult::update(id.to_string())
    })
}

pub fn turn_tail_start(match_: &ConversationMatch) -> Result<TurnTailState, String> {
    if match_.event.event_type != "turn/start" {
        return Err("turn-tail start requires turn/start".into());
    }
    let turn = match_
        .event
        .data_u64("turn")
        .ok_or_else(|| "turn-tail start requires turn".to_owned())? as u32;
    Ok(TurnTailState { turn, end: None })
}

pub fn turn_tail_update(state: &TurnTailState, match_: &ConversationMatch) -> TurnTailState {
    if match_.event.event_type == "turn/end" {
        TurnTailState {
            end: Some(match_.clone()),
            ..state.clone()
        }
    } else {
        state.clone()
    }
}

/// Tail facts shared between the turn location record and footer node.
pub fn tail_data(context: &ConversationNodeContext<TurnTailState>) -> Option<TurnTailChatData> {
    let end = if let Some(state) = context.state.as_ref() {
        state.end.clone()
    } else {
        context
            .matches
            .iter()
            .find(|match_| match_.event.event_type == "turn/end")
            .cloned()
    }?;
    if end.event.event_type != "turn/end" {
        return None;
    }
    let location = context
        .start
        .as_ref()
        .map(|m| &m.location)
        .or_else(|| context.matches.first().map(|m| &m.location));
    let turn = location.and_then(|location| location.turn().cloned())?;
    let assistants: Vec<AssistantChatData> = turn
        .steps
        .iter()
        .filter_map(|step| step.data.get("assistant-step"))
        .filter_map(|value| serde_json::from_value::<AssistantChatData>(value.clone()).ok())
        .collect();
    let finalized: Vec<&AssistantChatData> = assistants
        .iter()
        .filter(|candidate| candidate.final_node.is_some())
        .collect();
    let closing = finalized
        .iter()
        .copied()
        .rev()
        .find(|candidate| has_text(candidate))
        .cloned();
    let mut latest_transcript_seq = finalized
        .iter()
        .filter_map(|candidate| candidate.final_node.as_ref().map(|node| node.seq))
        .max();
    for match_ in &context.matches {
        let event = &match_.event;
        let candidate = if event.event_type == "tool/call"
            || (event.event_type == "tool/result"
                && event.surface_op == Some(crate::units::u116c::framework::SurfaceOp::Append))
            || (event.event_type == "turn/end"
                && event
                    .data
                    .get("reason")
                    .and_then(|r| r.get("kind"))
                    .and_then(Value::as_str)
                    == Some("error"))
            || event.event_type == "llm/retry"
        {
            Some(event.seq)
        } else {
            None
        };
        if let Some(candidate) = candidate
            && latest_transcript_seq.is_none_or(|latest| candidate > latest)
        {
            latest_transcript_seq = Some(candidate);
        }
    }
    let events: Vec<SessionEventLike> = context
        .matches
        .iter()
        .filter(|match_| match_.event.event_type != "assistant/live-chunk")
        .map(|match_| match_.event.clone())
        .collect();
    let token_usage = derive_turn_token_usage(&events);
    Some(TurnTailChatData {
        turn: end.event.data_u64("turn")? as u32,
        seq: end.event.seq,
        time: end.event.time,
        closing: closing.clone(),
        branch_unavailable: closing
            .as_ref()
            .and_then(|closing| closing.final_node.as_ref())
            .is_none_or(|final_node| latest_transcript_seq != Some(final_node.seq)),
        token_usage,
    })
}

/// Publish tail facts into the owning Turn location, matching
/// `buildLocationData(context, 'turn')` in the web Definition.
pub fn turn_tail_build_location_data(
    context: &ConversationNodeContext<TurnTailState>,
    scope: super::framework::ConversationLocationDataScope,
) -> Option<super::framework::ConversationLocationData> {
    if scope != super::framework::ConversationLocationDataScope::Turn {
        return None;
    }
    let value = tail_data(context)?;
    Some(super::framework::ConversationLocationData {
        kind: "turn",
        turn: value.turn,
        key: "turn-tail",
        value: serde_json::to_value(&value).ok()?,
    })
}

pub fn turn_tail_build_view_node(
    context: &ConversationNodeContext<TurnTailState>,
) -> Option<ChatNode> {
    let location = context
        .start
        .as_ref()
        .map(|m| &m.location)
        .or_else(|| context.matches.first().map(|m| &m.location));
    let turn = location.and_then(|location| location.turn())?;
    let data =
        serde_json::from_value::<TurnTailChatData>(turn.data.get("turn-tail")?.clone()).ok()?;
    Some(chat_node(
        context,
        data.seq as f64 + chat_synthetic_seq_offsets::FINALIZED_FOLLOWUP,
        ChatNodeData::TurnTail(data),
        ChatNodeOptions::new().group_tree(ChatGroupTree::Turn),
    ))
}

/// Publish only after turn/end, because pre-terminal folding cannot know the
/// final Assistant and complete exact token evidence.
pub fn turn_tail_publication(match_: &ConversationMatch) -> bool {
    match_.event.event_type == "turn/end"
}
