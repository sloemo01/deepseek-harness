//! Turn-tail lifecycle, availability, and exact token accounting.

use serde_json::Value;

use crate::units::u115a::model::{
    AssistantBlock, AssistantChatData, ChatGroupTree, TurnTailChatData, TurnTokenUsage,
    TurnTokenUsageRoute,
};

use super::chat_nodes::{ChatLocationNodeIndex, ChatNode, ChatNodeData, ChatNodeStore};
use super::common::{ChatNodeOptions, chat_node, chat_synthetic_seq_offsets};
use super::framework::{
    ConversationMatch, ConversationMatchResult, ConversationNodeContext, SessionEventFacts,
    SessionEventLike,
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

/// Extract the final usage sample embedded in one compact assistant stream.
///
/// Durable attempt events store the lossless `AssistantStreamRecord` packing:
/// delta chunks collapse into `text-chunks`/`reasoning-chunks`/`tool-call-chunks`
/// runs, while every non-delta chunk — including `usage` — survives only as a
/// raw `{ type: 'chunk', time, chunk }` record. Packed run members therefore
/// never carry usage, and the reader scans raw records in reverse, mirroring
/// `lastAssistantStreamChunk(stream, 'usage')`.
fn last_stream_usage(stream: &Value) -> Option<Value> {
    let records = stream.as_array()?;
    records.iter().rev().find_map(|record| {
        if record.get("type").and_then(Value::as_str) != Some("chunk") {
            return None;
        }
        let chunk = record.get("chunk")?;
        if chunk.get("type").and_then(Value::as_str) != Some("usage") {
            return None;
        }
        chunk.get("usage").cloned()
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
pub fn derive_turn_token_usage<'a, E, I>(events: I) -> Option<TurnTokenUsage>
where
    E: SessionEventFacts + 'a,
    I: IntoIterator<Item = &'a E>,
{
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
        if event.event_type() == "turn/start" {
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
        if event.event_type() == "turn/end" {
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
        if event.event_type() == "step/start" {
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
        if event.event_type() == "llm/retry-started" {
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
            event.event_type(),
            "assistant/attempt" | "assistant/message"
        ) {
            let valid = matches!(state, AttemptState::Open { turn: t, step: s, .. }
                if t == current_turn && same_attempt(t, s, event_turn, event.data_u64("step")));
            if !valid {
                invalid = true;
                continue;
            }
            let stream_usage = event.data().get("stream").and_then(last_stream_usage);
            let route = if event.event_type() == "assistant/message" {
                event.data().get("message").and_then(message_route)
            } else {
                None
            };
            if let AttemptState::Open {
                turn: t,
                step: s,
                sample,
            } = &state
            {
                let usage = if event.event_type() == "assistant/message" {
                    event
                        .data()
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
                state = if event.event_type() == "assistant/attempt" {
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
        if event.event_type() == "llm/retry" {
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
            if matches!(state, AttemptState::Settled { .. })
                || (matches!(state, AttemptState::Open { .. })
                    && !close_open(&state, None, &mut attempts))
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
        if event.event_type() == "step/end" {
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

/// Adapter bridge from raw session events to transcript footer rows.
///
/// The GPUI shell consumes a flat durable event log rather than the composed
/// conversation-node engine. This bridge applies the same fold the rich
/// pipeline uses — turn-local event grouping, exact token accounting, closing
/// assistant selection, and branch availability — and emits the transcript
/// row surface the shell renders. Events are filtered per Turn by their
/// `turn` coordinate, mirroring `turnTailDefinition.match`.
pub fn transcript_tail_rows<E: SessionEventFacts>(
    events: &[E],
) -> Vec<crate::units::u115a::transcript::Row> {
    use crate::units::u115a::model::{AssistantMessageNode, AssistantStatus};
    use crate::units::u115a::transcript::Row;

    fn message_blocks(message: &Value) -> Vec<AssistantBlock> {
        message
            .get("content")
            .and_then(Value::as_array)
            .map(|content| {
                content
                    .iter()
                    .map(|block| match block.get("type").and_then(Value::as_str) {
                        Some("text") => AssistantBlock::Text {
                            text: block
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                        },
                        Some("reasoning") => AssistantBlock::Reasoning {
                            text: block
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                        },
                        _ => AssistantBlock::Other {
                            block: block.clone(),
                        },
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    // Group events by their turn coordinate in durable order.
    let mut order: Vec<u64> = Vec::new();
    let mut turns: std::collections::BTreeMap<u64, Vec<&E>> = std::collections::BTreeMap::new();
    for event in events {
        let Some(turn) = event.data_u64("turn") else {
            continue;
        };
        let bucket = turns.entry(turn).or_insert_with(|| {
            order.push(turn);
            Vec::new()
        });
        bucket.push(event);
    }

    let mut rows = Vec::new();
    for turn in order {
        let Some(bucket) = turns.get(&turn) else {
            continue;
        };
        if bucket
            .iter()
            .all(|event| event.event_type() != "turn/start")
            || bucket.iter().all(|event| event.event_type() != "turn/end")
        {
            continue;
        }
        let durable: Vec<&E> = bucket
            .iter()
            .filter(|event| event.event_type() != "assistant/live-chunk")
            .copied()
            .collect();
        let token_usage = derive_turn_token_usage(durable.iter().copied());
        let end = bucket
            .iter()
            .find(|event| event.event_type() == "turn/end")
            .expect("turn bucket checked for turn/end");

        // Finalized assistants in publication order; the closing one is the
        // last whose durable message bears visible text.
        let messages: Vec<&E> = bucket
            .iter()
            .filter(|event| event.event_type() == "assistant/message")
            .copied()
            .collect();
        let mut closing = None;
        for event in messages.iter().rev() {
            let Some(message) = event.data().get("message") else {
                continue;
            };
            let blocks = message_blocks(message);
            let has_text = blocks.iter().any(
                |block| matches!(block, AssistantBlock::Text { text } if !text.trim().is_empty()),
            );
            if !has_text {
                continue;
            }
            let step = event.data_u64("step").unwrap_or(0) as u32;
            let final_node = AssistantMessageNode {
                seq: event.seq(),
                message_id: message.get("id").and_then(Value::as_str).map(str::to_owned),
                time: event.time(),
                turn: turn as u32,
                step,
                blocks: blocks.clone(),
                usage: event.data().get("usage").cloned(),
                provider_metadata: None,
                request_config: None,
                timing: None,
                interrupted: false,
            };
            closing = Some(crate::units::u115a::model::AssistantChatData {
                status: AssistantStatus::Settled,
                turn: turn as u32,
                step,
                blocks,
                time: event.time(),
                usage: event.data().get("usage").cloned(),
                final_node: Some(final_node),
            });
            break;
        }

        // Branch availability follows the finalized-assistant boundary unless
        // later transcript evidence (tool work, retries, error ends) moved past it.
        let mut latest_transcript_seq = messages.last().map(|event| event.seq());
        for event in bucket {
            let candidate = if event.event_type() == "tool/call"
                || (event.event_type() == "tool/result"
                    && event.surface_op() == Some(super::framework::SurfaceOp::Append))
                || (event.event_type() == "turn/end"
                    && event
                        .data()
                        .get("reason")
                        .and_then(|reason| reason.get("kind"))
                        .and_then(Value::as_str)
                        == Some("error"))
                || event.event_type() == "llm/retry"
            {
                Some(event.seq())
            } else {
                None
            };
            if let Some(candidate) = candidate
                && latest_transcript_seq.is_none_or(|latest| candidate > latest)
            {
                latest_transcript_seq = Some(candidate);
            }
        }
        let branch_unavailable = closing
            .as_ref()
            .and_then(|closing| closing.final_node.as_ref())
            .is_none_or(|final_node| latest_transcript_seq != Some(final_node.seq));

        // Visible later content in the same Turn makes the closing final node
        // non-tail even when the retry/tool evidence above did not move.
        let closing_seq = closing
            .as_ref()
            .and_then(|closing| closing.final_node.as_ref())
            .map(|final_node| final_node.seq);
        let has_later_chat_node = closing_seq.is_some_and(|boundary| {
            bucket.iter().any(|event| {
                event.seq() > boundary
                    && matches!(
                        event.event_type(),
                        "assistant/message"
                            | "user/message"
                            | "system/message"
                            | "developer/message"
                            | "tool/call"
                    )
            })
        });

        rows.push(Row::TurnTail {
            seq: end.seq(),
            data: std::rc::Rc::new(TurnTailChatData {
                turn: end.data_u64("turn").unwrap_or(turn) as u32,
                seq: end.seq(),
                time: end.time(),
                closing,
                branch_unavailable,
                token_usage,
            }),
            has_later_chat_node,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(seq: u64, event_type: &str, data: Value) -> SessionEventLike {
        SessionEventLike::new(event_type, seq, seq, data)
    }

    fn usage(input: u64, output: u64, total: u64, cache_read: u64) -> Value {
        json!({
            "inputTokens": input,
            "outputTokens": output,
            "totalTokens": total,
            "cacheReadTokens": cache_read,
        })
    }

    /// Compact stream mixing packed delta runs with raw usage/finish records,
    /// mirroring the durable AssistantStreamRecord shape.
    fn packed_stream(seq: u64, sample: Value) -> Value {
        json!([
            {"type":"text-chunks","time0":seq,"index":0,"dt":[0,4],"texts":["hel","lo"]},
            {"type":"reasoning-chunks","time0":seq,"index":0,"dt":[0],"texts":["think"]},
            {"type":"chunk","time":seq,"chunk":{"type":"usage","usage":sample}},
            {"type":"chunk","time":seq+1,"chunk":{"type":"finish","reason":{"kind":"error","failure":{"code":"HTTP","message":"failed"}}}}
        ])
    }

    fn attempt(seq: u64, sample: Value) -> SessionEventLike {
        event(
            seq,
            "assistant/attempt",
            json!({"turn":1,"step":1,"stream":packed_stream(seq, sample)}),
        )
    }

    fn message(seq: u64, sample: Value) -> SessionEventLike {
        event(
            seq,
            "assistant/message",
            json!({
                "turn": 1,
                "step": 1,
                "stream": packed_stream(seq, sample.clone()),
                "usage": sample,
                "message": {
                    "id": "m",
                    "role": "assistant",
                    "content": [{"type":"text","text":"done"}],
                    "source": {"kind":"model","provider":"deepseek","model":"deepseek-chat"}
                }
            }),
        )
    }

    fn complete_turn(events: Vec<SessionEventLike>) -> Vec<SessionEventLike> {
        let mut all = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
        ];
        all.extend(events);
        all.push(event(90, "step/end", json!({"turn":1,"step":1})));
        all.push(event(
            91,
            "turn/end",
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));
        all
    }

    #[test]
    fn decodes_usage_from_raw_chunk_records_inside_packed_streams() {
        let sample = usage(100, 20, 170, 50);
        let events = complete_turn(vec![message(3, sample)]);
        let result = derive_turn_token_usage(&events).expect("exact usage");
        assert_eq!(result.uncached_input_tokens, 100);
        assert_eq!(result.output_tokens, 20);
        assert_eq!(result.total_tokens, 170);
        assert_eq!(result.cache_read_tokens, Some(50));
        assert_eq!(result.routes.as_ref().map(|routes| routes.len()), Some(1));
    }

    #[test]
    fn attempt_stream_usage_without_explicit_message_usage_is_not_dropped() {
        // The regression fixture: usage arrives only inside packed stream
        // records. A reader keyed on a nonexistent member drops every attempt.
        let first = usage(100, 20, 170, 50);
        let second = usage(40, 10, 70, 20);
        let mut retry_message = message(6, second.clone());
        retry_message.data.as_object_mut().unwrap().remove("usage");
        let events = complete_turn(vec![
            attempt(3, first),
            event(4, "llm/retry", json!({"turn":1,"step":1})),
            event(5, "llm/retry-started", json!({"turn":1,"step":1,"retry":1})),
            retry_message,
        ]);
        let result = derive_turn_token_usage(&events).expect("retry aggregate");
        assert_eq!(result.uncached_input_tokens, 140);
        assert_eq!(result.output_tokens, 30);
        assert_eq!(result.total_tokens, 240);
        assert_eq!(result.cache_read_tokens, Some(70));
    }

    #[test]
    fn settled_attempt_rejects_a_second_retry() {
        let first = usage(100, 20, 170, 50);
        let events = complete_turn(vec![
            attempt(3, first.clone()),
            event(4, "llm/retry", json!({"turn":1,"step":1})),
            event(5, "llm/retry", json!({"turn":1,"step":1})),
            event(6, "llm/retry-started", json!({"turn":1,"step":1,"retry":1})),
            message(7, usage(40, 10, 70, 20)),
        ]);
        assert_eq!(derive_turn_token_usage(&events), None);
    }

    #[test]
    fn missing_usage_anywhere_fails_closed() {
        let mut bare = message(3, usage(100, 20, 170, 50));
        let object = bare.data.as_object_mut().unwrap();
        object.remove("usage");
        object.insert("stream".into(), json!([]));
        let events = complete_turn(vec![bare]);
        assert_eq!(derive_turn_token_usage(&events), None);
    }

    #[test]
    fn bridge_emits_tail_rows_with_usage_closing_and_branch_facts() {
        let sample = usage(100, 20, 170, 50);
        let events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            message(3, sample),
            event(90, "step/end", json!({"turn":1,"step":1})),
            event(
                91,
                "turn/end",
                json!({"turn":1,"reason":{"kind":"completed"}}),
            ),
        ];
        let rows = transcript_tail_rows(&events);
        assert_eq!(rows.len(), 1);
        let crate::units::u115a::transcript::Row::TurnTail {
            seq,
            data,
            has_later_chat_node,
        } = &rows[0]
        else {
            panic!("expected a turn-tail row");
        };
        assert_eq!(*seq, 91);
        assert_eq!(data.turn, 1);
        assert!(!data.branch_unavailable);
        assert!(!has_later_chat_node);
        let closing = data.closing.as_ref().expect("closing assistant");
        assert_eq!(closing.time, 3);
        let usage = data.token_usage.as_ref().expect("exact usage");
        assert_eq!(usage.uncached_input_tokens, 100);
        assert_eq!(usage.total_tokens, 170);
    }

    #[test]
    fn bridge_drops_incomplete_turns_and_marks_post_answer_work() {
        let sample = usage(100, 20, 170, 50);
        let mut events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            message(3, sample),
            event(90, "step/end", json!({"turn":1,"step":1})),
        ];
        // No turn/end yet: the open turn publishes no footer.
        assert_eq!(transcript_tail_rows(&events).len(), 0);
        events.push(event(
            91,
            "tool/call",
            json!({"turn":1,"step":2,"callId":"c"}),
        ));
        events.push(event(
            92,
            "turn/end",
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));
        let rows = transcript_tail_rows(&events);
        assert_eq!(rows.len(), 1);
        let crate::units::u115a::transcript::Row::TurnTail { data, .. } = &rows[0] else {
            panic!("expected a turn-tail row");
        };
        assert!(data.branch_unavailable);
    }

    #[test]
    fn packed_run_members_never_count_as_usage() {
        // A stream holding only packed delta runs carries no usage evidence.
        let mut bare = message(3, usage(100, 20, 170, 50));
        let object = bare.data.as_object_mut().unwrap();
        object.remove("usage");
        object.insert(
            "stream".into(),
            json!([
                {"type":"text-chunks","time0":3,"index":0,"dt":[0],"texts":["hi"]},
                {"type":"tool-call-chunks","time0":3,"index":0,"dt":[0],"id":"c1","args":["{}"]}
            ]),
        );
        let events = complete_turn(vec![bare]);
        assert_eq!(derive_turn_token_usage(&events), None);
    }
}
