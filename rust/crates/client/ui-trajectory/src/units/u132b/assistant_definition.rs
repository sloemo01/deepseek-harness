//! Trajectory-owned assistant streaming, settlement, retry, and request lifecycle.
//!
//! Behavior-faithful port of `trajectory-assistant-definition.ts`.

use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::event_projection::{
    AssistantBlock, display_failure, empty_assistant_block,
};

use super::contract::{
    AssistantMessageNode, AssistantProviderMetadataView, AssistantRequestView, AssistantTiming,
    ConversationLocation, ConversationMatch, ConversationMatchResult, ConversationMatchRole,
    ConversationNodeContext, ConversationPublication, LocationStatus, RequestStatus,
    RequestViewBase, SessionEvent, TrajectoryContribution, TrajectoryEventDefinitionFace,
    TrajectoryPartialAssistant, TrajectoryPartialTiming, js_number_key, json_number, json_str,
    trajectory_node,
};
use super::event_stream::{
    StreamChunk, UsageValue, assistant_blocks_from_json, assistant_stream_first_token_time,
    is_token_delta, stream_chunk_from_json,
};

/// Retry facts retained on a request across a recovered or terminal attempt.
#[derive(Clone, PartialEq, Debug)]
pub struct RetryValue {
    /// Sanitized failure message.
    pub message: String,
    /// Stable failure code.
    pub code: Option<String>,
    /// Retry ordinal.
    pub retry: u32,
    /// Configured maximum retries for normal-mode retries.
    pub max_retries: Option<u32>,
    /// Scheduled delay in milliseconds.
    pub delay_ms: f64,
}

/// Assistant step state assembled from live chunks, compact attempts, and settlement events.
#[derive(Clone, Debug)]
pub struct AssistantState {
    /// Owning turn.
    pub turn: u32,
    /// Owning step.
    pub step: u32,
    /// Step/start sequence.
    pub start_seq: f64,
    /// Step/start time.
    pub start_time: f64,
    /// Whether a durable step/start was inside the window.
    pub started: bool,
    /// Sparse indexed stream blocks.
    pub blocks: Vec<Option<AssistantBlock>>,
    /// Number of visible blocks.
    pub visible_blocks: usize,
    /// First visible-content sequence.
    pub first_visible_seq: Option<f64>,
    /// First visible-content time.
    pub first_visible_time: Option<f64>,
    /// First token time, retained across retries.
    pub first_token_time: Option<f64>,
    /// Final assistant/message match.
    pub final_match: Option<ConversationMatch>,
    /// Accumulated usage.
    pub usage: Option<UsageValue>,
    /// Latest scheduled retry.
    pub retry: Option<RetryValue>,
    /// Step/end match.
    pub step_end: Option<ConversationMatch>,
}

/// Invalid definition start use. The text intentionally matches the TypeScript throw.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum DefinitionStartError {
    /// Assistant definition received a non-step/start start.
    #[error("trajectory-assistant-step start requires step/start")]
    AssistantRequiresStepStart,
    /// Turn-end definition received a non-turn/end start.
    #[error("trajectory-turn-end start requires turn/end")]
    TurnEndRequiresTurnEnd,
}

/// Initial assistant state.
pub fn initial_state(
    turn: u32,
    step: u32,
    start_seq: f64,
    start_time: f64,
    started: bool,
) -> AssistantState {
    AssistantState {
        turn,
        step,
        start_seq,
        start_time,
        started,
        blocks: Vec::new(),
        visible_blocks: 0,
        first_visible_seq: None,
        first_visible_time: None,
        first_token_time: None,
        final_match: None,
        usage: None,
        retry: None,
        step_end: None,
    }
}

/// Remove sparse holes from the block vector.
pub fn compact_blocks(blocks: &[Option<AssistantBlock>]) -> Vec<AssistantBlock> {
    blocks.iter().flatten().cloned().collect()
}

/// Whether one block contributes visible transcript content.
pub fn block_is_visible(block: Option<&AssistantBlock>) -> bool {
    match block {
        None | Some(AssistantBlock::ToolCall { .. }) => false,
        Some(AssistantBlock::Text { text }) | Some(AssistantBlock::Reasoning { text }) => {
            !text.trim().is_empty()
        }
        Some(_) => true,
    }
}

/// Count visible finalized blocks.
pub fn count_visible_blocks(blocks: &[AssistantBlock]) -> usize {
    blocks
        .iter()
        .filter(|block| block_is_visible(Some(block)))
        .count()
}

/// Whether compacted blocks prove that interrupted output existed.
pub fn has_interruption_evidence(blocks: &[AssistantBlock]) -> bool {
    blocks.iter().any(|block| match block {
        AssistantBlock::Text { text } | AssistantBlock::Reasoning { text } => {
            !text.trim().is_empty()
        }
        _ => true,
    })
}

/// Apply one stream chunk at one event position.
pub fn update_chunk(
    state: &AssistantState,
    chunk: &StreamChunk,
    seq: f64,
    time: f64,
) -> AssistantState {
    if let StreamChunk::Usage { usage } = chunk {
        return AssistantState {
            usage: Some(UsageValue::add(state.usage, *usage)),
            ..state.clone()
        };
    }

    let mut blocks = state.blocks.clone();
    let changed_index;
    let previous_visible;
    match chunk {
        StreamChunk::BlockStart { index, block_type } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, changed_index);
            previous_visible = block_is_visible(blocks[changed_index].as_ref());
            blocks[changed_index] = Some(empty_assistant_block(block_type));
        }
        StreamChunk::TextDelta { index, text } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, changed_index);
            let previous = blocks[changed_index].clone();
            previous_visible = block_is_visible(previous.as_ref());
            let prefix = match previous {
                Some(AssistantBlock::Text { text }) => text,
                _ => String::new(),
            };
            blocks[changed_index] = Some(AssistantBlock::Text {
                text: prefix + text,
            });
        }
        StreamChunk::ReasoningDelta { index, text } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, changed_index);
            let previous = blocks[changed_index].clone();
            previous_visible = block_is_visible(previous.as_ref());
            let prefix = match previous {
                Some(AssistantBlock::Reasoning { text }) => text,
                _ => String::new(),
            };
            blocks[changed_index] = Some(AssistantBlock::Reasoning {
                text: prefix + text,
            });
        }
        StreamChunk::ToolCallDelta {
            index,
            id,
            name,
            arguments_delta,
        } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, changed_index);
            let previous = blocks[changed_index].clone();
            previous_visible = block_is_visible(previous.as_ref());
            let (base_call_id, base_name, base_args) = match previous {
                Some(AssistantBlock::ToolCall {
                    call_id,
                    name,
                    args_raw,
                }) => (call_id, name, args_raw),
                _ => (String::new(), String::new(), String::new()),
            };
            blocks[changed_index] = Some(AssistantBlock::ToolCall {
                call_id: if base_call_id.is_empty() {
                    id.clone()
                } else {
                    base_call_id
                },
                name: name.clone().unwrap_or(base_name),
                args_raw: base_args + arguments_delta,
            });
        }
        StreamChunk::BlockEnd { index, block } => {
            changed_index = *index;
            ensure_block_slot(&mut blocks, changed_index);
            previous_visible = block_is_visible(blocks[changed_index].as_ref());
            blocks[changed_index] = Some(super::event_stream::assistant_block_from_json(block));
        }
        StreamChunk::Usage { .. } | StreamChunk::Other(_) => return state.clone(),
    }

    let visible_blocks = state.visible_blocks - usize::from(previous_visible)
        + usize::from(block_is_visible(blocks[changed_index].as_ref()));
    AssistantState {
        blocks,
        visible_blocks,
        first_visible_seq: if visible_blocks > 0 && state.first_visible_seq.is_none() {
            Some(seq)
        } else {
            state.first_visible_seq
        },
        first_visible_time: if visible_blocks > 0 && state.first_visible_time.is_none() {
            Some(time)
        } else {
            state.first_visible_time
        },
        first_token_time: if is_token_delta(chunk) && state.first_token_time.is_none() {
            Some(time)
        } else {
            state.first_token_time
        },
        ..state.clone()
    }
}

fn ensure_block_slot(blocks: &mut Vec<Option<AssistantBlock>>, index: usize) {
    if blocks.len() <= index {
        blocks.resize_with(index + 1, || None);
    }
}

/// Retain first-token timing from a compact embedded stream.
pub fn settle_timing(state: &AssistantState, event: &SessionEvent) -> AssistantState {
    AssistantState {
        first_token_time: state.first_token_time.or_else(|| {
            event
                .data
                .get("stream")
                .and_then(assistant_stream_first_token_time)
        }),
        ..state.clone()
    }
}

/// Settle the assistant message and replace streamed blocks with durable content.
pub fn settle_message(
    state: &AssistantState,
    match_: &ConversationMatch,
    event: &SessionEvent,
) -> AssistantState {
    let content = event
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default();
    let blocks = assistant_blocks_from_json(&content);
    let timed = settle_timing(state, event);
    AssistantState {
        visible_blocks: count_visible_blocks(&blocks),
        blocks: blocks.into_iter().map(Some).collect(),
        final_match: Some(match_.clone()),
        usage: event.data.get("usage").and_then(UsageValue::from_json),
        ..timed
    }
}

/// Closing boundary from the step/end match or the assembler-resolved location.
pub fn closed_boundary(
    context: &ConversationNodeContext<AssistantState>,
) -> Option<super::contract::LocationBoundary> {
    if let Some(step_end) = context
        .state
        .as_ref()
        .and_then(|state| state.step_end.as_ref())
    {
        if step_end.event.event_type == "step/end" {
            return Some(super::contract::LocationBoundary {
                seq: step_end.event.seq,
                time: step_end.event.time,
            });
        }
    }
    let location = context
        .start
        .as_ref()
        .map(|start| &start.location)
        .or_else(|| context.matches.last().map(|match_| &match_.location));
    match location {
        Some(ConversationLocation::Step { turn, step }) => {
            if step.status == LocationStatus::Closed {
                return step.end;
            }
            if turn.status == LocationStatus::Closed {
                return turn.end;
            }
            None
        }
        Some(ConversationLocation::Turn { turn }) if turn.status == LocationStatus::Closed => {
            turn.end
        }
        _ => None,
    }
}

/// Reconstruct state when the window starts after the owning step/start.
pub fn fallback_state(context: &ConversationNodeContext<AssistantState>) -> Option<AssistantState> {
    let mut state: Option<AssistantState> = None;
    for match_ in &context.matches {
        let event = &match_.event;
        match event.event_type.as_str() {
            "assistant/live-chunk" => {
                let mut current = state.unwrap_or_else(|| {
                    initial_state(
                        json_number(&event.data, "turn").unwrap_or(0.0) as u32,
                        json_number(&event.data, "step").unwrap_or(0.0) as u32,
                        event.seq,
                        event.time,
                        false,
                    )
                });
                if let Some(chunk_json) = event.data.get("chunk") {
                    let chunk = stream_chunk_from_json(chunk_json);
                    current = update_chunk(&current, &chunk, event.seq, event.time);
                }
                state = Some(current);
            }
            "assistant/attempt" => {
                let current = state.unwrap_or_else(|| {
                    initial_state(
                        json_number(&event.data, "turn").unwrap_or(0.0) as u32,
                        json_number(&event.data, "step").unwrap_or(0.0) as u32,
                        event.seq,
                        event.time,
                        false,
                    )
                });
                state = Some(settle_timing(&current, event));
            }
            "assistant/message" => {
                let current = state.unwrap_or_else(|| {
                    initial_state(
                        json_number(&event.data, "turn").unwrap_or(0.0) as u32,
                        json_number(&event.data, "step").unwrap_or(0.0) as u32,
                        event.seq,
                        event.time,
                        false,
                    )
                });
                state = Some(settle_message(&current, match_, event));
            }
            "step/end" => {
                if let Some(current) = state {
                    state = Some(AssistantState {
                        step_end: Some(match_.clone()),
                        ..current
                    });
                }
            }
            _ => {}
        }
    }
    state
}

fn assistant_message_source_metadata(message: &JsonValue) -> Option<AssistantProviderMetadataView> {
    let source = message.get("source")?;
    Some(AssistantProviderMetadataView {
        provider: json_str(source, "provider")?.to_string(),
        model: json_str(source, "model")?.to_string(),
    })
}

/// Build the finalized assistant node or the interruption-frozen prefix.
pub fn final_node(
    state: &AssistantState,
    context: &ConversationNodeContext<AssistantState>,
) -> Option<AssistantMessageNode> {
    if let Some(final_match) = &state.final_match {
        if final_match.event.event_type == "assistant/message" {
            let event = &final_match.event;
            let message = event.data.get("message").unwrap_or(&JsonValue::Null);
            let content = message
                .get("content")
                .and_then(JsonValue::as_array)
                .cloned()
                .unwrap_or_default();
            return Some(AssistantMessageNode {
                seq: event.seq,
                message_id: json_str(message, "id").map(str::to_string),
                time: event.time,
                turn: state.turn,
                step: state.step,
                blocks: assistant_blocks_from_json(&content),
                usage: event.data.get("usage").cloned(),
                provider_metadata: assistant_message_source_metadata(message),
                request_config: None,
                timing: Some(AssistantTiming {
                    step_start_time: state.started.then_some(state.start_time),
                    first_token_time: state.first_token_time,
                    completed_time: event.time,
                }),
                interrupted: event
                    .data
                    .get("interrupted")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false),
            });
        }
    }
    let boundary = closed_boundary(context)?;
    let blocks = compact_blocks(&state.blocks);
    if !has_interruption_evidence(&blocks) {
        return None;
    }
    Some(AssistantMessageNode {
        seq: boundary.seq - 0.9,
        message_id: None,
        time: boundary.time,
        turn: state.turn,
        step: state.step,
        blocks,
        usage: None,
        provider_metadata: None,
        request_config: None,
        timing: None,
        interrupted: true,
    })
}

/// Build the assistant request lifecycle view.
pub fn assistant_request(
    state: &AssistantState,
    node: Option<&AssistantMessageNode>,
    boundary: Option<super::contract::LocationBoundary>,
) -> Option<AssistantRequestView> {
    if !state.started {
        return None;
    }
    let status = if let Some(node) = node {
        if node.interrupted {
            RequestStatus::Error
        } else {
            RequestStatus::Complete
        }
    } else if boundary.is_some() {
        RequestStatus::Error
    } else {
        RequestStatus::Running
    };
    Some(AssistantRequestView {
        base: RequestViewBase {
            start_seq: state.start_seq,
            started_at: state.start_time,
            completed_at: node
                .map(|node| node.time)
                .or(boundary.map(|boundary| boundary.time)),
            status,
            error: state.retry.as_ref().map(|retry| retry.message.clone()),
            error_code: state.retry.as_ref().and_then(|retry| retry.code.clone()),
            provider_metadata: node.and_then(|node| {
                node.message_id
                    .as_ref()
                    .and_then(|_| node.provider_metadata.clone())
            }),
            request_config: None,
            usage: state.usage.as_ref().map(UsageValue::to_json),
            result_seq: node.and_then(|node| node.message_id.as_ref().map(|_| node.seq)),
        },
        turn: state.turn,
        step: state.step,
        prompt: None,
        prompt_change: None,
        retry: state.retry.as_ref().map(|retry| retry.retry),
        max_retries: state.retry.as_ref().and_then(|retry| retry.max_retries),
        retry_delay_ms: state.retry.as_ref().map(|retry| retry.delay_ms),
    })
}

/// Trajectory-owned assistant definition. Inherent methods carry the exact
/// state machine; the object-safe face carries matching/publication for the
/// cross-lane registrar.
pub struct TrajectoryAssistantDefinition;

impl TrajectoryAssistantDefinition {
    /// Definition kind.
    pub const KIND: &'static str = "trajectory-assistant-step";

    /// Extract the owning step identity from one event.
    pub fn match_event_impl(event: &SessionEvent) -> Option<ConversationMatchResult> {
        let event_type = event.event_type.as_str();
        if event_type == "step/start" {
            return Some(ConversationMatchResult {
                id: format!(
                    "{}:{}",
                    js_number_key(json_number(&event.data, "turn").unwrap_or(0.0)),
                    js_number_key(json_number(&event.data, "step").unwrap_or(0.0))
                ),
                role: ConversationMatchRole::Start,
                exclusive: false,
            });
        }
        if matches!(
            event_type,
            "assistant/live-chunk"
                | "assistant/message"
                | "assistant/attempt"
                | "llm/retry"
                | "step/end"
        ) {
            return Some(ConversationMatchResult {
                id: format!(
                    "{}:{}",
                    js_number_key(json_number(&event.data, "turn").unwrap_or(0.0)),
                    js_number_key(json_number(&event.data, "step").unwrap_or(0.0))
                ),
                role: ConversationMatchRole::Update,
                exclusive: false,
            });
        }
        None
    }

    /// Initialize from step/start.
    pub fn start(
        &self,
        _context: &ConversationNodeContext<AssistantState>,
        match_: &ConversationMatch,
    ) -> Result<AssistantState, DefinitionStartError> {
        if match_.event.event_type != "step/start" {
            return Err(DefinitionStartError::AssistantRequiresStepStart);
        }
        Ok(initial_state(
            json_number(&match_.event.data, "turn").unwrap_or(0.0) as u32,
            json_number(&match_.event.data, "step").unwrap_or(0.0) as u32,
            match_.event.seq,
            match_.event.time,
            true,
        ))
    }

    /// Apply one later accepted match.
    pub fn update(
        &self,
        context: &ConversationNodeContext<AssistantState>,
        match_: &ConversationMatch,
    ) -> AssistantState {
        let state = context
            .state
            .as_ref()
            .expect("trajectory assistant update requires state");
        let event = &match_.event;
        match event.event_type.as_str() {
            "assistant/live-chunk" => {
                let chunk = event
                    .data
                    .get("chunk")
                    .map(stream_chunk_from_json)
                    .unwrap_or_else(|| StreamChunk::Other(JsonValue::Null));
                update_chunk(state, &chunk, event.seq, event.time)
            }
            "assistant/message" => settle_message(state, match_, event),
            "assistant/attempt" => settle_timing(state, event),
            "step/end" => AssistantState {
                step_end: Some(match_.clone()),
                ..state.clone()
            },
            "llm/retry" => {
                let failure =
                    display_failure(event.data.get("failure").unwrap_or(&JsonValue::Null));
                let reset = initial_state(
                    state.turn,
                    state.step,
                    state.start_seq,
                    state.start_time,
                    true,
                );
                AssistantState {
                    first_token_time: state.first_token_time,
                    usage: state.usage,
                    retry: Some(RetryValue {
                        message: failure.message,
                        code: failure.code,
                        retry: json_number(&event.data, "retry").unwrap_or(0.0) as u32,
                        max_retries: if json_str(&event.data, "mode") == Some("normal") {
                            json_number(&event.data, "maxRetries").map(|value| value as u32)
                        } else {
                            None
                        },
                        delay_ms: json_number(&event.data, "delayMs").unwrap_or(0.0),
                    }),
                    ..reset
                }
            }
            _ => state.clone(),
        }
    }

    /// Publication cadence for one accepted match.
    pub fn publication_impl(match_: &ConversationMatch) -> ConversationPublication {
        if matches!(
            match_.event.event_type.as_str(),
            "step/start" | "assistant/attempt"
        ) {
            return ConversationPublication::None;
        }
        if match_.event.event_type != "assistant/live-chunk" {
            return ConversationPublication::Immediate;
        }
        let chunk_type = match_
            .event
            .data
            .get("chunk")
            .and_then(|chunk| json_str(chunk, "type"));
        if matches!(chunk_type, Some("usage") | Some("finish")) {
            ConversationPublication::None
        } else {
            ConversationPublication::AnimationFrame
        }
    }

    /// Materialize the assistant contribution.
    pub fn build_view_node(
        &self,
        context: &ConversationNodeContext<AssistantState>,
    ) -> Option<super::contract::TrajectoryConversationViewNode> {
        let state = context.state.clone().or_else(|| fallback_state(context))?;
        let node = final_node(&state, context);
        let boundary = closed_boundary(context);
        let partial = if node.is_none() && boundary.is_none() && !state.blocks.is_empty() {
            Some(TrajectoryPartialAssistant {
                turn: state.turn,
                step: state.step,
                blocks: compact_blocks(&state.blocks),
                timing: Some(TrajectoryPartialTiming {
                    step_start_time: state.started.then_some(state.start_time),
                    first_token_time: state.first_token_time,
                }),
            })
        } else {
            None
        };
        let request = assistant_request(&state, node.as_ref(), boundary);
        if node.is_none() && partial.is_none() && request.is_none() {
            return None;
        }
        Some(trajectory_node(
            context,
            state.start_seq,
            TrajectoryContribution::Assistant {
                node,
                partial,
                request,
            },
        ))
    }
}

impl TrajectoryEventDefinitionFace for TrajectoryAssistantDefinition {
    fn kind(&self) -> &'static str {
        Self::KIND
    }

    fn target(&self) -> Option<&'static str> {
        Some("trajectory")
    }

    fn match_event(&self, event: &SessionEvent) -> Option<ConversationMatchResult> {
        Self::match_event_impl(event)
    }

    fn publication(&self, match_: &ConversationMatch) -> ConversationPublication {
        Self::publication_impl(match_)
    }
}

/// Turn-end state retained for request error propagation.
#[derive(Clone, PartialEq, Debug)]
pub struct TurnEndState {
    /// Turn number.
    pub turn: u32,
    /// Event sequence.
    pub seq: f64,
    /// Event time.
    pub time: f64,
    /// Sanitized error message.
    pub error: Option<String>,
    /// Stable error code.
    pub error_code: Option<String>,
}

/// Trajectory turn-end definition.
pub struct TrajectoryTurnEndDefinition;

impl TrajectoryTurnEndDefinition {
    /// Definition kind.
    pub const KIND: &'static str = "trajectory-turn-end";

    /// Match turn/end as a context start.
    pub fn match_event_impl(event: &SessionEvent) -> Option<ConversationMatchResult> {
        if event.event_type != "turn/end" {
            return None;
        }
        Some(ConversationMatchResult {
            id: js_number_key(event.seq),
            role: ConversationMatchRole::Start,
            exclusive: false,
        })
    }

    /// Initialize from turn/end.
    pub fn start(
        &self,
        _context: &ConversationNodeContext<TurnEndState>,
        match_: &ConversationMatch,
    ) -> Result<TurnEndState, DefinitionStartError> {
        if match_.event.event_type != "turn/end" {
            return Err(DefinitionStartError::TurnEndRequiresTurnEnd);
        }
        let reason = match_.event.data.get("reason").unwrap_or(&JsonValue::Null);
        let failure = if json_str(reason, "kind") == Some("error") {
            Some(display_failure(
                reason.get("error").unwrap_or(&JsonValue::Null),
            ))
        } else {
            None
        };
        Ok(TurnEndState {
            turn: json_number(&match_.event.data, "turn").unwrap_or(0.0) as u32,
            seq: match_.event.seq,
            time: match_.event.time,
            error: failure.as_ref().map(|failure| failure.message.clone()),
            error_code: failure.as_ref().and_then(|failure| failure.code.clone()),
        })
    }

    /// Turn-end state is immutable after start.
    pub fn update(
        &self,
        context: &ConversationNodeContext<TurnEndState>,
        _match: &ConversationMatch,
    ) -> TurnEndState {
        context
            .state
            .clone()
            .expect("trajectory turn-end update requires state")
    }

    /// Materialize the turn-end contribution.
    pub fn build_view_node(
        &self,
        context: &ConversationNodeContext<TurnEndState>,
    ) -> Option<super::contract::TrajectoryConversationViewNode> {
        let state = context.state.as_ref()?;
        Some(trajectory_node(
            context,
            state.seq,
            TrajectoryContribution::TurnEnd {
                turn: state.turn,
                time: state.time,
                error: state.error.clone(),
                error_code: state.error_code.clone(),
            },
        ))
    }
}

impl TrajectoryEventDefinitionFace for TrajectoryTurnEndDefinition {
    fn kind(&self) -> &'static str {
        Self::KIND
    }

    fn target(&self) -> Option<&'static str> {
        Some("trajectory")
    }

    fn match_event(&self, event: &SessionEvent) -> Option<ConversationMatchResult> {
        Self::match_event_impl(event)
    }
}

/// Register the trajectory assistant lifecycle through the narrow registrar facade.
pub fn register_trajectory_assistant_definition(
    registrar: &mut dyn super::contract::TrajectoryDefinitionRegistrar,
) {
    registrar.register_event_definition(Box::new(TrajectoryAssistantDefinition));
    registrar.register_event_definition(Box::new(TrajectoryTurnEndDefinition));
}
