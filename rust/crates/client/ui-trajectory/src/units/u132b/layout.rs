//! Trajectory layout fold adapter.
//!
//! The ledger-expansion engine was already ported in sibling unit `u132a`.
//! This unit owns the `layout.ts` contract surface and converts the exact
//! conversation/snapshot model assembled by the definitions into that engine's
//! narrow documented facade. Keeping the conversion here avoids a second copy
//! of the 1,150-line fold while making the unit boundary explicit.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::facade as narrow;
use crate::units::u132a::locales::Translator;
use crate::units::u132a::model::TrajectoryTurnModel;

use super::contract::{
    AssistantMessageNode, AssistantRequestView, CompactionRequestView, ConversationLocation,
    ConversationNode, RequestPromptChange, RequestPromptChangeKind, RequestStatus, RequestView,
    RunningToolCall, SystemPromptNode, ToolCallBlock, ToolCallPhase, ToolResultNode,
    TrajectoryPartialAssistant, TrajectorySnapshot,
};

/// Snapshot slice folded by the trajectory view, in the exact rich contract
/// produced by the conversation definitions.
#[derive(Clone, Debug)]
pub struct TrajectoryLayoutInput {
    /// Complete loaded prompt text whose request header is outside the window.
    pub system_prompts: Option<Vec<SystemPromptNode>>,
    /// Finalized events.
    pub nodes: Vec<ConversationNode>,
    /// Event locations by sequence.
    pub event_locations: Option<HashMap<u64, ConversationLocation>>,
    /// In-flight assistant.
    pub partial: Option<TrajectoryPartialAssistant>,
    /// In-flight root calls.
    pub running_calls: Vec<RunningToolCall>,
    /// Request lifecycles.
    pub requests: Option<Vec<RequestView>>,
    /// Call-time schemas by call id.
    pub call_schemas: Option<HashMap<String, JsonValue>>,
}

impl TrajectoryLayoutInput {
    /// Project a complete snapshot into the layout input shape.
    pub fn from_snapshot(snapshot: &TrajectorySnapshot) -> Self {
        Self {
            system_prompts: snapshot.system_prompts.clone(),
            nodes: snapshot.event_nodes.clone(),
            event_locations: Some(snapshot.event_locations.clone()),
            partial: snapshot.partial.clone(),
            running_calls: snapshot.running_calls.clone(),
            requests: Some(snapshot.requests.clone()),
            call_schemas: Some(snapshot.call_schemas.clone()),
        }
    }
}

/// Convert one JavaScript event sequence to the integer facade used by the
/// already landed fold. Durable session sequences are integral; fractional
/// synthetic interruption records are an inherent limitation of that facade
/// and are truncated only at this adapter boundary.
fn seq_u64(seq: f64) -> u64 {
    if !seq.is_finite() || seq <= 0.0 {
        return 0;
    }
    seq.min(u64::MAX as f64) as u64
}

fn convert_prompt_change_kind(kind: RequestPromptChangeKind) -> narrow::RequestPromptChangeKind {
    match kind {
        RequestPromptChangeKind::Initial => narrow::RequestPromptChangeKind::Initial,
        RequestPromptChangeKind::System => narrow::RequestPromptChangeKind::System,
        RequestPromptChangeKind::Tools => narrow::RequestPromptChangeKind::Tools,
        RequestPromptChangeKind::SystemAndTools => narrow::RequestPromptChangeKind::SystemAndTools,
    }
}

fn prompt_snapshot_json(prompt: &super::contract::ConversationPromptSnapshot) -> JsonValue {
    dsh_prelude::serde_json::json!({
        "config": prompt.config,
        "system": prompt.system,
        "tools": prompt.tools,
    })
}

fn convert_prompt_change(change: &RequestPromptChange) -> narrow::RequestPromptChange {
    narrow::RequestPromptChange {
        seq: seq_u64(change.seq),
        time: change.time,
        kind: convert_prompt_change_kind(change.kind),
        previous: change
            .previous
            .as_ref()
            .map(|previous| prompt_snapshot_json(previous)),
    }
}

fn convert_system_prompt(prompt: &SystemPromptNode) -> narrow::SystemPromptNode {
    narrow::SystemPromptNode {
        seq: seq_u64(prompt.seq),
        time: prompt.time,
        text: prompt.text.clone(),
        update: prompt.update,
    }
}

fn convert_location(location: &ConversationLocation) -> narrow::ConversationLocation {
    narrow::ConversationLocation {
        turn: location.turn_number(),
        step: match location {
            ConversationLocation::Step { step, .. } => Some(step.step),
            _ => None,
        },
    }
}

fn convert_running_call(call: &RunningToolCall) -> narrow::RunningToolCall {
    narrow::RunningToolCall {
        call_id: call.call_id.clone(),
        name: call.name.clone(),
        args_raw: call.args_raw.clone(),
        time: call.time,
        turn: call.turn,
        step: call.step,
        phase: match call.phase {
            ToolCallPhase::Preparing => narrow::RunningToolCallPhase::Preparing,
            ToolCallPhase::Start => narrow::RunningToolCallPhase::Running,
        },
        sub_calls: call.sub_calls.iter().map(convert_sub_call).collect(),
    }
}

fn convert_result(result: &ToolResultNode) -> narrow::ToolResultNode {
    narrow::ToolResultNode {
        seq: seq_u64(result.seq),
        call_id: result.call_id.clone(),
        call: result.call.as_ref().map(|call| narrow::ToolCallRef {
            name: call.name.clone(),
            args_raw: call.args_raw.clone(),
        }),
        content: result.content.clone(),
        call_time: result.call_time,
        time: result.time,
        is_error: result.is_error,
        error: result.error.as_ref().map(|error| narrow::ToolError {
            name: error.name.clone(),
            code: error.code.clone(),
        }),
        sub_calls: result.sub_calls.iter().map(convert_sub_call).collect(),
    }
}

fn convert_sub_call(block: &ToolCallBlock) -> narrow::SubCall {
    match block {
        ToolCallBlock::Running(call) => {
            narrow::SubCall::Running(Box::new(convert_running_call(call)))
        }
        ToolCallBlock::Settled(result) => {
            narrow::SubCall::Settled(Box::new(convert_result(result)))
        }
    }
}

fn convert_assistant(node: &AssistantMessageNode) -> narrow::AssistantMessageNode {
    narrow::AssistantMessageNode {
        seq: seq_u64(node.seq),
        time: node.time,
        turn: node.turn,
        step: node.step,
        blocks: node.blocks.clone(),
        usage: node.usage.clone(),
        timing: node.timing.map(|timing| narrow::AssistantTiming {
            step_start_time: timing.step_start_time,
            first_token_time: timing.first_token_time,
        }),
        interrupted: node.interrupted,
    }
}

fn convert_node(node: &ConversationNode) -> Option<narrow::ConversationNode> {
    match node {
        ConversationNode::User(node) => Some(narrow::ConversationNode::Input(narrow::InputNode {
            seq: seq_u64(node.seq),
            time: node.time,
            kind: narrow::InputNodeKind::User,
            content: node.content.clone(),
            source: Some(node.source.clone()),
        })),
        ConversationNode::Steering(node) => {
            Some(narrow::ConversationNode::Input(narrow::InputNode {
                seq: seq_u64(node.seq),
                time: node.time,
                kind: narrow::InputNodeKind::Steering,
                content: node.content.clone(),
                source: Some(node.source.clone()),
            }))
        }
        ConversationNode::Context(node) => {
            Some(narrow::ConversationNode::Input(narrow::InputNode {
                seq: seq_u64(node.seq),
                time: node.time,
                kind: narrow::InputNodeKind::Context,
                content: node.content.clone(),
                source: Some(node.source.clone()),
            }))
        }
        ConversationNode::Assistant(node) => {
            Some(narrow::ConversationNode::Assistant(convert_assistant(node)))
        }
        ConversationNode::ToolResult(node) => {
            Some(narrow::ConversationNode::ToolResult(convert_result(node)))
        }
        ConversationNode::Compaction(node) => Some(narrow::ConversationNode::Compaction {
            seq: seq_u64(node.seq),
            time: node.time,
        }),
        ConversationNode::Unknown(_) => None,
    }
}

fn convert_partial(partial: &TrajectoryPartialAssistant) -> narrow::PartialAssistant {
    narrow::PartialAssistant {
        turn: partial.turn,
        step: partial.step,
        blocks: partial.blocks.clone(),
        timing: partial.timing.map(|timing| narrow::AssistantTiming {
            step_start_time: timing.step_start_time,
            first_token_time: timing.first_token_time,
        }),
    }
}

fn convert_status(status: RequestStatus) -> narrow::RequestStatus {
    match status {
        RequestStatus::Running => narrow::RequestStatus::Running,
        RequestStatus::Complete => narrow::RequestStatus::Complete,
        RequestStatus::Error => narrow::RequestStatus::Error,
    }
}

fn convert_assistant_request(request: &AssistantRequestView) -> narrow::RequestView {
    narrow::RequestView {
        purpose: narrow::RequestPurpose::Assistant,
        start_seq: seq_u64(request.base.start_seq),
        started_at: request.base.started_at,
        completed_at: request.base.completed_at,
        status: convert_status(request.base.status),
        error: request.base.error.clone(),
        usage: request.base.usage.clone(),
        turn: Some(request.turn),
        step: request.step,
        prompt: request.prompt.as_ref().map(prompt_snapshot_json),
        prompt_change: request.prompt_change.as_ref().map(convert_prompt_change),
        summary: None,
        raw_output: None,
    }
}

fn convert_compaction_request(request: &CompactionRequestView) -> narrow::RequestView {
    narrow::RequestView {
        purpose: narrow::RequestPurpose::Compaction,
        start_seq: seq_u64(request.base.start_seq),
        started_at: request.base.started_at,
        completed_at: request.base.completed_at,
        status: convert_status(request.base.status),
        error: request.base.error.clone(),
        usage: request.base.usage.clone(),
        turn: request.turn,
        step: request.step,
        prompt: None,
        prompt_change: None,
        summary: request.summary.clone(),
        raw_output: request.raw_output.clone(),
    }
}

fn convert_request(request: &RequestView) -> narrow::RequestView {
    match request {
        RequestView::Assistant(request) => convert_assistant_request(request),
        RequestView::Compaction(request) => convert_compaction_request(request),
    }
}

/// Convert the exact rich layout contract to the existing fold engine facade.
pub fn narrow_layout_input(input: &TrajectoryLayoutInput) -> narrow::TrajectoryLayoutInput {
    narrow::TrajectoryLayoutInput {
        system_prompts: input
            .system_prompts
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(convert_system_prompt)
            .collect(),
        nodes: input.nodes.iter().filter_map(convert_node).collect(),
        event_locations: input
            .event_locations
            .as_ref()
            .map(|locations| {
                locations
                    .iter()
                    .map(|(seq, location)| (*seq, convert_location(location)))
                    .collect()
            })
            .unwrap_or_default(),
        partial: input.partial.as_ref().map(convert_partial),
        running_calls: input
            .running_calls
            .iter()
            .map(convert_running_call)
            .collect(),
        requests: input
            .requests
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(convert_request)
            .collect(),
        call_schemas: input.call_schemas.clone().unwrap_or_default(),
    }
}

/// Fold a snapshot into turn → Message/Step groups with expanded cells.
pub fn derive_trajectory_layout(
    input: &TrajectoryLayoutInput,
    t: &Translator,
) -> Vec<TrajectoryTurnModel> {
    crate::units::u132a::layout::derive_trajectory_layout(&narrow_layout_input(input), t)
}

/// Fold a complete trajectory snapshot.
pub fn derive_trajectory_layout_from_snapshot(
    snapshot: &TrajectorySnapshot,
    t: &Translator,
) -> Vec<TrajectoryTurnModel> {
    derive_trajectory_layout(&TrajectoryLayoutInput::from_snapshot(snapshot), t)
}

/// Append the changing in-flight assistant cells to a stable finalized layout.
pub fn append_trajectory_partial_layout(
    turns: &[TrajectoryTurnModel],
    partial: Option<&TrajectoryPartialAssistant>,
    last_index: u32,
    t: &Translator,
) -> Vec<TrajectoryTurnModel> {
    let partial = partial.map(convert_partial);
    crate::units::u132a::layout::append_trajectory_partial_layout(
        turns,
        partial.as_ref(),
        last_index,
        t,
    )
}
