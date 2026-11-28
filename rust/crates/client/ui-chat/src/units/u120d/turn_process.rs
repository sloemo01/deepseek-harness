//! Turn-scoped process disclosure projection (`conversation-nodes/turn-process.ts`).

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

use super::assistant::{AssistantChatData, has_assistant_reply_content};
use super::events::{
    AssistantBlock, CHAT_SYNTHETIC_SEQ_OFFSETS, ChatGroupTree, ChatNode, ChatNodeData,
    ConversationEvent, ConversationLocation, ConversationLocationData, ConversationMatch,
    ConversationMatchResult, ConversationNodeContext, ConversationNodeRegistration,
    ConversationNodeRegistry, ConversationPublication, LocationStatus, LocationValue, StreamChunk,
    TurnLocation, chat_node, context_location, empty_assistant_block, is_token_delta,
    to_assistant_blocks,
};

/// Turn-level disclosure controlling process rows before the finalized answer.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnProcessChatData {
    pub turn: u32,
    /// Stable control-node anchor source, including currently ineligible evidence.
    pub control_anchor_seq: f64,
    pub process_start_seq: f64,
    pub answer_anchor_seq: Option<f64>,
    pub answer_step: Option<u32>,
    pub inline_reasoning: bool,
    /// Reply-bearing durable Assistant messages before the final answer.
    pub message_count: u32,
    /// Durable non-subagent Tool calls recorded by this Turn.
    pub tool_call_count: u32,
    /// Tool calls whose configured name identifies a subagent delegation.
    pub subagent_count: u32,
    /// Lifecycle mirrored from the owning Turn location.
    pub turn_status: LocationStatus,
    /// Terminal end reason kind mirrored from `turn/end` when present.
    pub end_reason: Option<String>,
    /// Real `turn/start` time in Unix epoch ms; absent while paging has not loaded it.
    pub start_time_ms: Option<i64>,
    /// Real `turn/end` time in Unix epoch ms; absent while the Turn is open.
    pub end_time_ms: Option<i64>,
}

pub type TurnProcessSpec = TurnProcessChatData;

pub fn same_turn_process_spec(left: &TurnProcessSpec, right: &TurnProcessSpec) -> bool {
    left == right
}

/// Recognize the shipped subagent delegation name and configured variants.
pub fn is_subagent_delegation_tool(name: &str) -> bool {
    name == "subagent" || name.starts_with("subagent_")
}

#[derive(Clone, Debug)]
pub struct TurnProcessState {
    pub turn: u32,
    pub assistant_start_by_step: BTreeMap<u32, f64>,
    pub message_count_by_step: BTreeMap<u32, u32>,
    pub other_start_seq: Option<f64>,
    pub control_anchor_seq: Option<f64>,
    pub message_count: u32,
    pub tool_call_count: u32,
    pub subagent_count: u32,
}

pub fn initial_turn_process_state(turn: u32) -> TurnProcessState {
    TurnProcessState {
        turn,
        assistant_start_by_step: BTreeMap::new(),
        message_count_by_step: BTreeMap::new(),
        other_start_seq: None,
        control_anchor_seq: None,
        message_count: 0,
        tool_call_count: 0,
        subagent_count: 0,
    }
}

pub fn event_turn(event: &ConversationEvent) -> Option<u32> {
    event.turn()
}

pub fn visible_chunk(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } | StreamChunk::ReasoningDelta { text, .. } => {
            !text.trim().is_empty()
        }
        StreamChunk::BlockStart { block_type, .. } => {
            block_type != "text" && block_type != "reasoning" && block_type != "tool-call"
        }
        StreamChunk::BlockEnd { block, .. } => {
            let projected = super::events::to_assistant_block(block);
            match projected {
                AssistantBlock::ToolCall { .. } => false,
                AssistantBlock::Text { text } | AssistantBlock::Reasoning { text } => {
                    !text.trim().is_empty()
                }
                _ => true,
            }
        }
        _ => false,
    }
}

pub fn visible_assistant_event(event: &ConversationEvent) -> bool {
    if event.event_type == "assistant/live-chunk" {
        return event.stream_chunk().as_ref().is_some_and(visible_chunk);
    }
    if event.event_type == "assistant/attempt" {
        return false;
    }
    event.event_type == "assistant/message" && event.surface_op.as_deref() == Some("append") && {
        let content = event
            .data
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        to_assistant_blocks(&content)
            .iter()
            .any(|block| match block {
                AssistantBlock::ToolCall { .. } => false,
                AssistantBlock::Text { text } | AssistantBlock::Reasoning { text } => {
                    !text.trim().is_empty()
                }
                _ => true,
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProcessEvidence {
    Assistant { seq: f64, step: u32 },
    Other { seq: f64 },
}

pub fn process_evidence(event: &ConversationEvent) -> Option<ProcessEvidence> {
    if visible_assistant_event(event) {
        if event.event_type != "assistant/live-chunk"
            && event.event_type != "assistant/message"
            && event.event_type != "assistant/attempt"
        {
            return None;
        }
        return Some(ProcessEvidence::Assistant {
            seq: event.seq,
            step: event.step().unwrap_or(0),
        });
    }
    if event.event_type == "tool/call"
        || (event.event_type == "tool/result" && event.surface_op.as_deref() == Some("append"))
        || event.event_type == "llm/retry"
    {
        return Some(ProcessEvidence::Other { seq: event.seq });
    }
    None
}

/// Turn of one Step that recorded durable process evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessEvidenceState {
    pub turn: u32,
}

pub fn durable_evidence_step(event: &ConversationEvent) -> Option<(u32, u32)> {
    process_evidence(event)?;
    match event.event_type.as_str() {
        "assistant/message" | "tool/call" | "tool/result" | "llm/retry" => {
            Some((event.turn().unwrap_or(0), event.step().unwrap_or(0)))
        }
        _ => None,
    }
}

pub fn process_evidence_match(event: &ConversationEvent) -> Option<ConversationMatchResult> {
    let (turn, step) = durable_evidence_step(event)?;
    Some(ConversationMatchResult::start(format!("{turn}:{step}")))
}

pub fn process_evidence_start(
    conversation_match: &ConversationMatch,
) -> Result<ProcessEvidenceState, String> {
    let Some((turn, _step)) = durable_evidence_step(&conversation_match.event) else {
        return Err("process-evidence start requires durable process evidence".into());
    };
    Ok(ProcessEvidenceState { turn })
}

pub fn turn_location<State>(context: &ConversationNodeContext<State>) -> Option<&TurnLocation> {
    let location = context
        .start
        .as_ref()
        .map(|start| &start.location)
        .or_else(|| context.matches.last().map(|last| &last.location));
    location.and_then(ConversationLocation::turn_location)
}

pub fn fallback_state(
    context: &ConversationNodeContext<TurnProcessState>,
) -> Option<TurnProcessState> {
    let turn = context
        .matches
        .iter()
        .find_map(|conversation_match| event_turn(&conversation_match.event))?;
    let mut state = initial_turn_process_state(turn);
    for conversation_match in &context.matches {
        state = update_process_state(&state, &conversation_match.event);
    }
    Some(state)
}

pub fn is_final_assistant(data: Option<&AssistantChatData>) -> bool {
    data.is_some_and(|data| data.final_node.is_some())
}

pub fn latest_answer(turn: &TurnLocation) -> Option<AssistantChatData> {
    let latest_step = turn.steps.last()?;
    let data = match latest_step.data.get("assistant-step") {
        Some(LocationValue::AssistantStep(data)) => data,
        _ => return None,
    };
    if data.final_node.is_none() || !has_assistant_reply_content(&data.blocks) {
        return None;
    }
    if data
        .blocks
        .iter()
        .any(|block| matches!(block, AssistantBlock::ToolCall { .. }))
    {
        return None;
    }
    Some(data.clone())
}

pub fn process_spec(state: &TurnProcessState, turn: &TurnLocation) -> Option<TurnProcessSpec> {
    let control_anchor_seq = state
        .control_anchor_seq
        .or_else(|| turn.start.as_ref().map(|start| start.seq))?;
    let answer = latest_answer(turn);
    let message_count = if answer.is_none() {
        state.message_count
    } else {
        let answer_step = answer.as_ref().map(|answer| answer.step).unwrap_or(0);
        state
            .message_count_by_step
            .iter()
            .filter(|(step, _)| **step < answer_step)
            .map(|(_, count)| *count)
            .sum()
    };
    let end_reason = turn.end.as_ref().and_then(|end| {
        end.data
            .get("reason")
            .and_then(|reason| {
                reason
                    .get("kind")
                    .and_then(Value::as_str)
                    .or_else(|| reason.as_str())
            })
            .map(str::to_owned)
    });
    let start_time_ms = turn.start.as_ref().map(|start| start.time as i64);
    let end_time_ms = turn.end.as_ref().map(|end| end.time as i64);
    let turn_status = turn.status;
    let counts = |answer_anchor_seq: Option<f64>,
                  answer_step: Option<u32>,
                  inline_reasoning: bool,
                  process_start_seq: f64| {
        TurnProcessSpec {
            turn: turn.turn,
            control_anchor_seq,
            process_start_seq,
            answer_anchor_seq,
            answer_step,
            inline_reasoning,
            message_count,
            tool_call_count: state.tool_call_count,
            subagent_count: state.subagent_count,
            turn_status,
            end_reason: end_reason.clone(),
            start_time_ms,
            end_time_ms,
        }
    };
    let Some(answer) = answer else {
        return Some(counts(None, None, false, control_anchor_seq));
    };
    let inline_reasoning = answer.blocks.iter().any(
        |block| matches!(block, AssistantBlock::Reasoning { text } if !text.trim().is_empty()),
    );
    let earlier_assistant_seq = state
        .assistant_start_by_step
        .iter()
        .filter(|(step, _)| **step < answer.step)
        .map(|(_, seq)| *seq)
        .fold(f64::INFINITY, f64::min);
    let external_process_seq = state
        .other_start_seq
        .unwrap_or(f64::INFINITY)
        .min(earlier_assistant_seq);
    let answer_seq = answer
        .final_node
        .as_ref()
        .map(|node| node.seq)
        .unwrap_or(0.0);
    let process_start_seq =
        turn.start
            .as_ref()
            .map(|start| start.seq)
            .unwrap_or(if external_process_seq.is_finite() {
                external_process_seq
            } else {
                answer_seq
            });
    Some(counts(
        Some(answer_seq),
        Some(answer.step),
        inline_reasoning,
        process_start_seq,
    ))
}

pub fn update_process_state(
    state: &TurnProcessState,
    event: &ConversationEvent,
) -> TurnProcessState {
    let mut current = state.clone();
    if event.event_type == "assistant/message" && event.surface_op.as_deref() == Some("append") {
        let content = event
            .data
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if has_assistant_reply_content(&to_assistant_blocks(&content)) {
            let step = event.step().unwrap_or(0);
            *current.message_count_by_step.entry(step).or_insert(0) += 1;
            current.message_count += 1;
        }
    }
    if event.event_type == "tool/call" {
        let name = event
            .data
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let subagent = is_subagent_delegation_tool(name);
        if subagent {
            current.subagent_count += 1;
        } else {
            current.tool_call_count += 1;
        }
    }
    let Some(evidence) = process_evidence(event) else {
        return current;
    };
    match evidence {
        ProcessEvidence::Other { seq } => {
            if current.other_start_seq.is_some() {
                return current;
            }
            current.other_start_seq = Some(seq);
            current.control_anchor_seq =
                Some(current.control_anchor_seq.unwrap_or(f64::INFINITY).min(seq));
            current
        }
        ProcessEvidence::Assistant { seq, step } => {
            if current.assistant_start_by_step.contains_key(&step) {
                return current;
            }
            current.assistant_start_by_step.insert(step, seq);
            current.control_anchor_seq =
                Some(current.control_anchor_seq.unwrap_or(f64::INFINITY).min(seq));
            current
        }
    }
}

pub fn match_event(event: &ConversationEvent) -> Option<ConversationMatchResult> {
    if event.event_type == "turn/start" {
        return Some(ConversationMatchResult::start(
            event.turn().unwrap_or(0).to_string(),
        ));
    }
    let turn = event_turn(event)?;
    if matches!(
        event.event_type.as_str(),
        "assistant/live-chunk"
            | "assistant/message"
            | "tool/call"
            | "tool/result"
            | "llm/retry"
            | "step/start"
            | "step/end"
            | "turn/end"
    ) {
        return Some(ConversationMatchResult::update(turn.to_string()));
    }
    None
}

pub fn start(
    _context: &ConversationNodeContext<TurnProcessState>,
    conversation_match: &ConversationMatch,
) -> Result<TurnProcessState, String> {
    if conversation_match.event.event_type != "turn/start" {
        return Err("turn-process start requires turn/start".into());
    }
    Ok(initial_turn_process_state(
        conversation_match.event.turn().unwrap_or(0),
    ))
}

pub fn update(
    context: &ConversationNodeContext<TurnProcessState>,
    conversation_match: &ConversationMatch,
) -> TurnProcessState {
    let state = context.state.clone().unwrap_or_else(|| {
        initial_turn_process_state(conversation_match.event.turn().unwrap_or(0))
    });
    update_process_state(&state, &conversation_match.event)
}

pub fn publication(conversation_match: &ConversationMatch) -> ConversationPublication {
    if conversation_match.event.event_type == "assistant/live-chunk" {
        return match conversation_match
            .event
            .stream_chunk()
            .as_ref()
            .map(StreamChunk::type_name)
        {
            Some("usage" | "finish") => ConversationPublication::None,
            _ => ConversationPublication::AnimationFrame,
        };
    }
    ConversationPublication::Immediate
}

/// Publish the Turn-scoped process spec. The previous-value fast path retains
/// equality semantics without depending on object identity across native stores.
pub fn build_location_data(
    context: &ConversationNodeContext<TurnProcessState>,
    scope: &str,
    previous: Option<&ConversationLocationData>,
) -> Option<ConversationLocationData> {
    if scope != "turn" {
        return None;
    }
    let state = context.state.clone().or_else(|| fallback_state(context))?;
    let turn = turn_location(context)?;
    if let Some(previous) = previous
        && previous.kind == "turn"
        && previous.key == "turn-process"
        && let LocationValue::TurnProcess(previous_spec) = &previous.value
    {
        let spec = process_spec(&state, turn)?;
        if same_turn_process_spec(previous_spec, &spec) {
            return Some(previous.clone());
        }
        return Some(ConversationLocationData {
            kind: "turn",
            turn: turn.turn,
            step: None,
            key: "turn-process",
            value: LocationValue::TurnProcess(spec),
        });
    }
    let spec = process_spec(&state, turn)?;
    Some(ConversationLocationData {
        kind: "turn",
        turn: turn.turn,
        step: None,
        key: "turn-process",
        value: LocationValue::TurnProcess(spec),
    })
}

pub fn build_view_node(context: &ConversationNodeContext<TurnProcessState>) -> Option<ChatNode> {
    let turn = turn_location(context)?;
    let data = match turn.data.get("turn-process") {
        Some(LocationValue::TurnProcess(data)) => data.clone(),
        _ => return None,
    };
    Some(chat_node(
        context,
        "turn-process",
        data.control_anchor_seq + CHAT_SYNTHETIC_SEQ_OFFSETS.process_control,
        ChatNodeData::TurnProcess(data),
        Some(context_location(context)),
        None,
        Some(ChatGroupTree::Turn),
    ))
}

/// Register the Turn-scoped process disclosure projection and its per-Step
/// evidence record through the native ui-conversation registry seam.
pub fn register_turn_process(registry: &mut impl ConversationNodeRegistry) {
    registry.register(ConversationNodeRegistration {
        kind: "turn-process",
        target: Some("chat"),
        event_types: &[
            "turn/start",
            "assistant/live-chunk",
            "assistant/message",
            "tool/call",
            "tool/result",
            "llm/retry",
            "step/start",
            "step/end",
            "turn/end",
        ],
    });
    registry.register(ConversationNodeRegistration {
        kind: "process-evidence",
        target: None,
        event_types: &["assistant/message", "tool/call", "tool/result", "llm/retry"],
    });
}
