//! Per-step Assistant lifecycle state machine (`conversation-nodes/assistant.ts`).

use dsh_prelude::serde_json::Value;

use super::events::{
    AssistantBlock, CHAT_SYNTHETIC_SEQ_OFFSETS, ChatNode, ChatNodeData, ChatVisibility,
    ConversationEvent, ConversationLocation, ConversationLocationData, ConversationMatch,
    ConversationMatchResult, ConversationNodeContext, ConversationNodeRegistration,
    ConversationNodeRegistry, ConversationPublication, LocationValue, StreamChunk, chat_node,
    empty_assistant_block, is_token_delta, to_assistant_blocks,
};

/// Recorded boundaries used to derive assistant latency and throughput.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssistantTiming {
    pub step_start_time: Option<f64>,
    pub first_token_time: Option<f64>,
    pub completed_time: f64,
}

/// A finalized assistant message or an interruption-frozen streaming prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantMessageNode {
    pub kind: &'static str,
    pub seq: f64,
    pub message_id: Option<String>,
    pub time: f64,
    pub turn: u32,
    pub step: u32,
    pub blocks: Vec<AssistantBlock>,
    pub usage: Option<Value>,
    pub timing: Option<AssistantTiming>,
    pub interrupted: bool,
}

/// Final Assistant row payload shared by streaming and settled states.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantChatData {
    pub status: AssistantStatus,
    pub turn: u32,
    pub step: u32,
    pub blocks: Vec<AssistantBlock>,
    pub time: f64,
    pub usage: Option<Value>,
    pub final_node: Option<AssistantMessageNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistantStatus {
    Running,
    Settled,
    Interrupted,
}

/// Streaming, settled, or interrupted Assistant step state.
#[derive(Clone, Debug)]
pub struct AssistantState {
    pub turn: u32,
    pub step: u32,
    /// Missing indices are invisible holes in the sparse wire block array.
    pub blocks: Vec<Option<AssistantBlock>>,
    /// Missing indices are invisible; same-kind appends preserve already-visible blocks.
    pub visible_by_index: Vec<bool>,
    pub visible_blocks: u32,
    pub first_visible_seq: Option<f64>,
    pub first_visible_time: Option<f64>,
    pub first_token_time: Option<f64>,
    pub final_match: Option<ConversationMatch>,
    pub usage: Option<Value>,
}

pub fn initial_state(turn: u32, step: u32) -> AssistantState {
    AssistantState {
        turn,
        step,
        blocks: Vec::new(),
        visible_by_index: Vec::new(),
        visible_blocks: 0,
        first_visible_seq: None,
        first_visible_time: None,
        first_token_time: None,
        final_match: None,
        usage: None,
    }
}

/// Drop sparse holes while preserving source order.
pub fn compact_blocks(blocks: &[Option<AssistantBlock>]) -> Vec<AssistantBlock> {
    blocks.iter().flatten().cloned().collect()
}

pub fn block_is_visible(block: Option<&AssistantBlock>) -> bool {
    match block {
        None | Some(AssistantBlock::ToolCall { .. }) => false,
        Some(AssistantBlock::Text { text }) | Some(AssistantBlock::Reasoning { text }) => {
            !text.trim().is_empty()
        }
        Some(_) => true,
    }
}

pub fn has_visible_content(blocks: &[AssistantBlock]) -> bool {
    blocks.iter().any(|block| block_is_visible(Some(block)))
}

/// Whether blocks contain a user-facing reply rather than only reasoning or
/// Tool-call protocol material (`contract/assistant-content.ts`).
pub fn has_assistant_reply_content(blocks: &[AssistantBlock]) -> bool {
    blocks.iter().any(|block| match block {
        AssistantBlock::Reasoning { .. } | AssistantBlock::ToolCall { .. } => false,
        AssistantBlock::Text { text } => !text.trim().is_empty(),
        _ => true,
    })
}

pub fn has_interruption_evidence(blocks: &[AssistantBlock]) -> bool {
    blocks.iter().any(|block| match block {
        AssistantBlock::Text { text } | AssistantBlock::Reasoning { text } => {
            !text.trim().is_empty()
        }
        _ => true,
    })
}

pub fn reset_for_retry(state: &AssistantState) -> AssistantState {
    let mut reset = initial_state(state.turn, state.step);
    reset.first_token_time = state.first_token_time;
    reset
}

fn ensure_block_slot(blocks: &mut Vec<Option<AssistantBlock>>, index: usize) {
    if blocks.len() <= index {
        blocks.resize(index + 1, None);
    }
}

fn ensure_visibility_slot(visible: &mut Vec<bool>, index: usize) {
    if visible.len() <= index {
        visible.resize(index + 1, false);
    }
}

pub fn update_chunk(
    state: &AssistantState,
    chunk: &StreamChunk,
    seq: f64,
    time: f64,
) -> AssistantState {
    if let StreamChunk::ToolCallDelta { index, name, .. } = chunk {
        let previous = state.blocks.get(*index).and_then(Option::as_ref);
        if let Some(AssistantBlock::ToolCall {
            call_id,
            name: previous_name,
            ..
        }) = previous
            && !call_id.is_empty()
            && (name.is_none() || name.as_ref() == Some(previous_name))
            && (state.first_token_time.is_some() || !is_token_delta(chunk))
        {
            return state.clone();
        }
    }

    let mut blocks = state.blocks.clone();
    let mut changed_index = usize::MAX;
    let mut previous_visible = false;
    let mut next_visible = false;

    match chunk {
        StreamChunk::BlockStart { index, block_type } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, *index);
            previous_visible = state.visible_by_index.get(*index).copied().unwrap_or(false);
            blocks[*index] = Some(empty_assistant_block(block_type));
            next_visible = block_is_visible(blocks[*index].as_ref());
        }
        StreamChunk::TextDelta { index, text } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, *index);
            previous_visible = state.visible_by_index.get(*index).copied().unwrap_or(false);
            let previous_block = blocks.get(*index).and_then(Option::as_ref);
            let previous_is_text = matches!(previous_block, Some(AssistantBlock::Text { .. }));
            let prior = match previous_block {
                Some(AssistantBlock::Text { text }) => text.clone(),
                _ => String::new(),
            };
            blocks[*index] = Some(AssistantBlock::Text {
                text: format!("{prior}{text}"),
            });
            next_visible = (previous_is_text && previous_visible) || !text.trim().is_empty();
        }
        StreamChunk::ReasoningDelta { index, text } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, *index);
            previous_visible = state.visible_by_index.get(*index).copied().unwrap_or(false);
            let previous_block = blocks.get(*index).and_then(Option::as_ref);
            let previous_is_reasoning =
                matches!(previous_block, Some(AssistantBlock::Reasoning { .. }));
            let prior = match previous_block {
                Some(AssistantBlock::Reasoning { text }) => text.clone(),
                _ => String::new(),
            };
            blocks[*index] = Some(AssistantBlock::Reasoning {
                text: format!("{prior}{text}"),
            });
            next_visible = (previous_is_reasoning && previous_visible) || !text.trim().is_empty();
        }
        StreamChunk::ToolCallDelta {
            index, id, name, ..
        } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, *index);
            previous_visible = state.visible_by_index.get(*index).copied().unwrap_or(false);
            let previous = blocks.get(*index).and_then(Option::as_ref);
            let (previous_call, previous_name, previous_args) = match previous {
                Some(AssistantBlock::ToolCall {
                    call_id,
                    name,
                    args_raw,
                }) => (call_id.clone(), name.clone(), args_raw.clone()),
                _ => (String::new(), String::new(), String::new()),
            };
            // Tool Nodes own streamed arguments; Assistant protocol blocks retain
            // identity until full settlement.
            blocks[*index] = Some(AssistantBlock::ToolCall {
                call_id: if previous_call.is_empty() {
                    super::events::json_id(id)
                } else {
                    previous_call
                },
                name: name.clone().unwrap_or(previous_name),
                args_raw: previous_args,
            });
        }
        StreamChunk::BlockEnd { index, block } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, *index);
            previous_visible = state.visible_by_index.get(*index).copied().unwrap_or(false);
            let projected = super::events::to_assistant_block(block);
            next_visible = block_is_visible(Some(&projected));
            blocks[*index] = Some(projected);
        }
        StreamChunk::Usage { usage } => {
            let mut next = state.clone();
            next.usage = Some(usage.clone());
            return next;
        }
        _ => return state.clone(),
    }

    let visible_blocks =
        state.visible_blocks - u32::from(previous_visible) + u32::from(next_visible);
    let mut visible_by_index = state.visible_by_index.clone();
    if previous_visible != next_visible && changed_index != usize::MAX {
        ensure_visibility_slot(&mut visible_by_index, changed_index);
        visible_by_index[changed_index] = next_visible;
    }
    let first_token = is_token_delta(chunk);
    let mut next = AssistantState {
        blocks,
        visible_by_index,
        visible_blocks,
        ..state.clone()
    };
    if visible_blocks > 0 && state.first_visible_seq.is_none() {
        next.first_visible_seq = Some(seq);
        next.first_visible_time = Some(time);
    }
    if first_token && state.first_token_time.is_none() {
        next.first_token_time = Some(time);
    }
    next
}

fn event_content_blocks(event: &ConversationEvent) -> Vec<AssistantBlock> {
    let content = event
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    to_assistant_blocks(&content)
}

pub fn settle_message(
    state: &AssistantState,
    conversation_match: &ConversationMatch,
    event: &ConversationEvent,
) -> AssistantState {
    let blocks = event_content_blocks(event);
    let visible_by_index: Vec<bool> = blocks
        .iter()
        .map(|block| block_is_visible(Some(block)))
        .collect();
    let visible_blocks = visible_by_index.iter().filter(|visible| **visible).count() as u32;
    AssistantState {
        blocks: blocks.into_iter().map(Some).collect(),
        visible_by_index,
        visible_blocks,
        final_match: Some(conversation_match.clone()),
        usage: event.data.get("usage").cloned(),
        ..state.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosingBoundary {
    pub seq: f64,
    pub time: f64,
}

pub fn closed_boundary(location: &ConversationLocation) -> Option<ClosingBoundary> {
    if let Some(step) = location.step_location()
        && step.status == super::events::LocationStatus::Closed
        && let Some(end) = &step.end
    {
        return Some(ClosingBoundary {
            seq: end.seq,
            time: end.time,
        });
    }
    if let Some(turn) = location.turn_location()
        && turn.status == super::events::LocationStatus::Closed
        && let Some(end) = &turn.end
    {
        return Some(ClosingBoundary {
            seq: end.seq,
            time: end.time,
        });
    }
    None
}

pub fn final_node(
    state: &AssistantState,
    context: &ConversationNodeContext<AssistantState>,
) -> Option<AssistantMessageNode> {
    if let Some(final_match) = &state.final_match
        && final_match.event.event_type == "assistant/message"
    {
        let event = &final_match.event;
        return Some(AssistantMessageNode {
            kind: "assistant",
            seq: event.seq,
            message_id: event
                .data
                .get("message")
                .and_then(|message| message.get("id"))
                .map(super::events::json_id),
            time: event.time,
            turn: state.turn,
            step: state.step,
            blocks: event_content_blocks(event),
            usage: event.data.get("usage").cloned(),
            timing: Some(AssistantTiming {
                step_start_time: context.start.as_ref().map(|start| start.event.time),
                first_token_time: state.first_token_time,
                completed_time: event.time,
            }),
            interrupted: event.data.get("interrupted").and_then(Value::as_bool) == Some(true),
        });
    }

    let location = context
        .start
        .as_ref()
        .map(|start| &start.location)
        .or_else(|| context.matches.last().map(|last| &last.location));
    let boundary = location.and_then(closed_boundary)?;
    let blocks = compact_blocks(&state.blocks);
    if !has_interruption_evidence(&blocks) {
        return None;
    }
    Some(AssistantMessageNode {
        kind: "assistant",
        seq: boundary.seq + CHAT_SYNTHETIC_SEQ_OFFSETS.interrupted_assistant,
        message_id: None,
        time: boundary.time,
        turn: state.turn,
        step: state.step,
        blocks,
        usage: None,
        timing: None,
        interrupted: true,
    })
}

pub fn fallback_state(context: &ConversationNodeContext<AssistantState>) -> Option<AssistantState> {
    let mut state: Option<AssistantState> = None;
    for conversation_match in &context.matches {
        match conversation_match.event.event_type.as_str() {
            "assistant/live-chunk" => {
                let event = &conversation_match.event;
                let turn = event.turn().unwrap_or(0);
                let step = event.step().unwrap_or(0);
                let current = state.take().unwrap_or_else(|| initial_state(turn, step));
                state = Some(match event.stream_chunk() {
                    Some(chunk) => update_chunk(&current, &chunk, event.seq, event.time),
                    None => current,
                });
            }
            "assistant/message" => {
                let event = &conversation_match.event;
                let turn = event.turn().unwrap_or(0);
                let step = event.step().unwrap_or(0);
                let current = state.unwrap_or_else(|| initial_state(turn, step));
                state = Some(settle_message(&current, conversation_match, event));
            }
            "llm/retry" => {
                if let Some(current) = state {
                    state = Some(reset_for_retry(&current));
                } else {
                    state = None;
                }
            }
            _ => {}
        }
    }
    state
}

#[derive(Clone, Debug)]
pub struct AssistantProjection {
    pub data: AssistantChatData,
    pub anchor_seq: f64,
    pub visible: bool,
    pub settled: Option<AssistantMessageNode>,
}

pub fn project_assistant(
    context: &ConversationNodeContext<AssistantState>,
) -> Option<AssistantProjection> {
    let state = context.state.clone().or_else(|| fallback_state(context))?;
    let settled = final_node(&state, context);
    let blocks = settled
        .as_ref()
        .map(|node| node.blocks.clone())
        .unwrap_or_else(|| compact_blocks(&state.blocks));
    let visible = if settled.is_none() {
        state.visible_blocks > 0
    } else {
        has_visible_content(&blocks)
    };
    let status = if settled.as_ref().is_some_and(|node| node.interrupted) {
        AssistantStatus::Interrupted
    } else if settled.is_none() {
        AssistantStatus::Running
    } else {
        AssistantStatus::Settled
    };
    let anchor_seq = if settled.as_ref().is_some_and(|node| node.interrupted) {
        settled.as_ref().map(|node| node.seq)
    } else {
        state
            .first_visible_seq
            .or_else(|| settled.as_ref().map(|node| node.seq))
    }
    .or_else(|| context.matches.first().map(|first| first.event.seq))
    .unwrap_or(0.0);
    let time = settled
        .as_ref()
        .map(|node| node.time)
        .or(state.first_visible_time)
        .or_else(|| context.matches.first().map(|first| first.event.time))
        .unwrap_or(0.0);
    Some(AssistantProjection {
        anchor_seq,
        visible,
        settled: settled.clone(),
        data: AssistantChatData {
            status,
            turn: state.turn,
            step: state.step,
            blocks,
            time,
            usage: state.usage.clone(),
            final_node: settled,
        },
    })
}

pub fn published_assistant_data(
    context: &ConversationNodeContext<AssistantState>,
) -> Option<AssistantChatData> {
    let location = context
        .start
        .as_ref()
        .map(|start| &start.location)
        .or_else(|| context.matches.last().map(|last| &last.location));
    let step = location.and_then(ConversationLocation::step_location)?;
    match step.data.get("assistant-step") {
        Some(LocationValue::AssistantStep(data)) => Some(data.clone()),
        _ => None,
    }
}

pub fn match_event(event: &ConversationEvent) -> Option<ConversationMatchResult> {
    match event.event_type.as_str() {
        "step/start" => Some(ConversationMatchResult::start(format!(
            "{}:{}",
            event.turn().unwrap_or(0),
            event.step().unwrap_or(0)
        ))),
        "assistant/live-chunk" => Some(ConversationMatchResult::update(format!(
            "{}:{}",
            event.turn().unwrap_or(0),
            event.step().unwrap_or(0)
        ))),
        "assistant/message" if event.surface_op.as_deref() == Some("append") => {
            Some(ConversationMatchResult::update(format!(
                "{}:{}",
                event.turn().unwrap_or(0),
                event.step().unwrap_or(0)
            )))
        }
        "llm/retry" => Some(ConversationMatchResult::update(format!(
            "{}:{}",
            event.turn().unwrap_or(0),
            event.step().unwrap_or(0)
        ))),
        _ => None,
    }
}

pub fn start(
    _context: &ConversationNodeContext<AssistantState>,
    conversation_match: &ConversationMatch,
) -> Result<AssistantState, String> {
    if conversation_match.event.event_type != "step/start" {
        return Err("assistant-step start requires step/start".into());
    }
    Ok(initial_state(
        conversation_match.event.turn().unwrap_or(0),
        conversation_match.event.step().unwrap_or(0),
    ))
}

pub fn update(
    context: &ConversationNodeContext<AssistantState>,
    conversation_match: &ConversationMatch,
) -> AssistantState {
    let state = context.state.clone().unwrap_or_else(|| {
        initial_state(
            conversation_match.event.turn().unwrap_or(0),
            conversation_match.event.step().unwrap_or(0),
        )
    });
    match conversation_match.event.event_type.as_str() {
        "assistant/live-chunk" => conversation_match
            .event
            .stream_chunk()
            .map(|chunk| {
                update_chunk(
                    &state,
                    &chunk,
                    conversation_match.event.seq,
                    conversation_match.event.time,
                )
            })
            .unwrap_or(state),
        "assistant/message" => {
            settle_message(&state, conversation_match, &conversation_match.event)
        }
        "llm/retry" => reset_for_retry(&state),
        _ => state,
    }
}

pub fn publication(conversation_match: &ConversationMatch) -> ConversationPublication {
    if conversation_match.event.event_type == "step/start" {
        return ConversationPublication::None;
    }
    if conversation_match.event.event_type != "assistant/live-chunk" {
        return ConversationPublication::Immediate;
    }
    match conversation_match
        .event
        .stream_chunk()
        .as_ref()
        .map(StreamChunk::type_name)
    {
        Some("usage" | "finish") => ConversationPublication::None,
        _ => ConversationPublication::AnimationFrame,
    }
}

pub fn build_location_data(
    context: &ConversationNodeContext<AssistantState>,
    scope: &str,
) -> Option<ConversationLocationData> {
    if scope != "step" {
        return None;
    }
    let projected = project_assistant(context)?;
    Some(ConversationLocationData {
        kind: "step",
        turn: projected.data.turn,
        step: Some(projected.data.step),
        key: "assistant-step",
        value: LocationValue::AssistantStep(projected.data),
    })
}

fn hide_current(current: Option<&ChatNode>) -> Option<ChatNode> {
    current.map(|node| {
        let mut hidden = node.clone();
        hidden.visibility = ChatVisibility::Hidden;
        hidden
    })
}

/// Per-step Assistant lifecycle; materialized keys survive cleared stream
/// content as hidden Nodes.
pub fn build_view_node(context: &ConversationNodeContext<AssistantState>) -> Option<ChatNode> {
    let current = context.current.get("chat").and_then(Option::as_ref);
    let state = context.state.clone().or_else(|| fallback_state(context));
    let data = published_assistant_data(context);
    let (Some(state), Some(data)) = (state, data) else {
        return hide_current(current);
    };
    let settled = data.final_node.as_ref();
    let visible = if settled.is_none() {
        state.visible_blocks > 0
    } else {
        has_visible_content(&data.blocks)
    };
    if settled.is_none() && !visible && current.is_none() {
        return None;
    }
    let settled_interrupted = settled.is_some_and(|node| node.interrupted);
    // A successful message retains its live anchor alongside pending Tool calls.
    let anchor_seq = if settled_interrupted {
        settled.map(|node| node.seq)
    } else {
        state
            .first_visible_seq
            .or_else(|| settled.map(|node| node.seq))
    }
    .or_else(|| context.matches.first().map(|first| first.event.seq))
    .unwrap_or(0.0);
    Some(chat_node(
        context,
        "assistant-step",
        anchor_seq,
        ChatNodeData::AssistantStep(data),
        None,
        Some(if settled_interrupted || visible {
            ChatVisibility::Visible
        } else {
            ChatVisibility::Hidden
        }),
        None,
    ))
}

/// Register the Assistant lifecycle business contribution through the native
/// ui-conversation registry seam.
pub fn register_assistant_conversation_node(registry: &mut impl ConversationNodeRegistry) {
    registry.register(ConversationNodeRegistration {
        kind: "assistant-step",
        target: Some("chat"),
        event_types: &[
            "step/start",
            "assistant/live-chunk",
            "assistant/message",
            "llm/retry",
        ],
    });
}
