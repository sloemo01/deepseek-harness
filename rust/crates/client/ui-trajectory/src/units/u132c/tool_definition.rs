//! Trajectory-owned root tool lifecycle with nested PTC dispatch calls.
//!
//! Behavior-faithful port of `trajectory-tool-definition.ts`.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::Value as JsonValue;
use dsh_util_values::units::u079c::PartialArguments;

use crate::units::u132b::contract::{
    ConversationMatch, ConversationMatchResult, ConversationMatchRole, ConversationNodeContext,
    LocationBoundary, RunningToolCall, SessionEvent, ToolCallBlock, ToolCallPhase, ToolCallRef,
    ToolError, ToolResultNode, TrajectoryContribution, TrajectoryEventDefinitionFace, js_string,
    json_number, json_str, trajectory_node,
};

const MAX_DEPTH: usize = 256;

/// Root tool state: flat call facts plus parent/child indexes.
#[derive(Clone, Debug)]
pub struct ToolState {
    /// Root call identity.
    pub root_id: String,
    /// Calls by id.
    pub calls: HashMap<String, ToolCallBlock>,
    /// Child ids by parent id, in dispatch order.
    pub children: HashMap<String, Vec<String>>,
    /// Parent id by child id.
    pub parents: HashMap<String, String>,
}

/// PTC dispatch payload fields consumed by the definition.
#[derive(Clone, Debug)]
pub struct DispatchData {
    /// Parent call id.
    pub parent_call_id: String,
    /// Sub-call id.
    pub sub_call_id: String,
    /// Tool name.
    pub name: String,
    /// Structured arguments.
    pub arguments: JsonValue,
    /// Error flag for settled dispatch.
    pub is_error: Option<bool>,
    /// Error details for settled dispatch.
    pub error: Option<ToolError>,
    /// Result content for settled dispatch.
    pub content: Option<Vec<JsonValue>>,
    /// Result metadata.
    pub meta: Option<JsonValue>,
}

impl DispatchData {
    fn from_json(value: &JsonValue) -> Self {
        Self {
            parent_call_id: value.get("parentCallId").map(js_string).unwrap_or_default(),
            sub_call_id: value.get("subCallId").map(js_string).unwrap_or_default(),
            name: json_str(value, "name").unwrap_or("").to_string(),
            arguments: value.get("arguments").cloned().unwrap_or(JsonValue::Null),
            is_error: value.get("isError").and_then(JsonValue::as_bool),
            error: value.get("error").and_then(tool_error_from_json),
            content: value.get("content").and_then(JsonValue::as_array).cloned(),
            meta: value.get("meta").cloned(),
        }
    }
}

fn tool_error_from_json(value: &JsonValue) -> Option<ToolError> {
    if !value.is_object() {
        return None;
    }
    Some(ToolError {
        name: json_str(value, "name").unwrap_or("").to_string(),
        code: json_str(value, "code").unwrap_or("").to_string(),
        reason: json_str(value, "reason").map(str::to_string),
    })
}

fn arguments_json(arguments: &JsonValue) -> String {
    dsh_prelude::serde_json::to_string(arguments).unwrap_or_else(|_| "null".to_string())
}

/// Invalid definition start use. The text intentionally matches the TypeScript throw.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum ToolDefinitionStartError {
    /// Tool definition received a non-tool/call start.
    #[error("trajectory-tool-call start requires tool/call")]
    RequiresToolCall,
}

/// Construct the root started call from its tool/call start match.
pub fn root_call(match_: &ConversationMatch) -> Result<RunningToolCall, ToolDefinitionStartError> {
    if match_.event.event_type != "tool/call" {
        return Err(ToolDefinitionStartError::RequiresToolCall);
    }
    let args_raw = json_str(&match_.event.data, "arguments")
        .unwrap_or("")
        .to_string();
    Ok(RunningToolCall {
        phase: ToolCallPhase::Start,
        call_id: match_
            .event
            .data
            .get("callId")
            .map(js_string)
            .unwrap_or_default(),
        parent_call_id: None,
        name: json_str(&match_.event.data, "name")
            .unwrap_or("")
            .to_string(),
        args: PartialArguments::from_text(args_raw.clone()),
        args_raw,
        turn: json_number(&match_.event.data, "turn").unwrap_or(0.0) as u32,
        step: json_number(&match_.event.data, "step").unwrap_or(0.0) as u32,
        time: match_.event.time,
        sub_calls: Vec::new(),
    })
}

/// Construct a root result, pairing it with the in-window call when available.
pub fn root_result(
    match_: &ConversationMatch,
    previous: Option<&RunningToolCall>,
) -> Option<ToolResultNode> {
    if match_.event.event_type != "tool/result" {
        return None;
    }
    let message = match_.event.data.get("message")?;
    let source = message.get("source").unwrap_or(&JsonValue::Null);
    Some(ToolResultNode {
        seq: match_.event.seq,
        time: match_.event.time,
        call_id: source.get("callId").map(js_string).unwrap_or_default(),
        parent_call_id: None,
        name: previous.map(|call| call.name.clone()).unwrap_or_default(),
        args: previous
            .map(|call| call.args.clone())
            .unwrap_or_else(PartialArguments::empty),
        call: previous.map(|call| ToolCallRef {
            name: call.name.clone(),
            args_raw: call.args_raw.clone(),
        }),
        call_time: previous.map(|call| call.time),
        content: message
            .get("content")
            .and_then(JsonValue::as_array)
            .cloned()
            .unwrap_or_default(),
        is_error: message
            .get("isError")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        error: match_
            .event
            .data
            .get("error")
            .and_then(tool_error_from_json),
        meta: match_.event.data.get("meta").cloned(),
        sub_calls: Vec::new(),
    })
}

fn location_turn(match_: &ConversationMatch) -> u32 {
    match &match_.location {
        crate::units::u132b::contract::ConversationLocation::Step { turn, .. }
        | crate::units::u132b::contract::ConversationLocation::Turn { turn } => turn.turn,
        _ => 0,
    }
}

fn location_step(match_: &ConversationMatch) -> u32 {
    match &match_.location {
        crate::units::u132b::contract::ConversationLocation::Step { step, .. } => step.step,
        _ => 0,
    }
}

fn child_call(match_: &ConversationMatch, data: &DispatchData) -> RunningToolCall {
    let args_raw = arguments_json(&data.arguments);
    RunningToolCall {
        phase: ToolCallPhase::Start,
        call_id: data.sub_call_id.clone(),
        parent_call_id: Some(data.parent_call_id.clone()),
        name: data.name.clone(),
        args: PartialArguments::from_object(data.arguments.clone()),
        args_raw,
        turn: location_turn(match_),
        step: location_step(match_),
        time: match_.event.time,
        sub_calls: Vec::new(),
    }
}

fn child_result(
    match_: &ConversationMatch,
    data: &DispatchData,
    previous: Option<&ToolCallBlock>,
) -> ToolResultNode {
    ToolResultNode {
        seq: match_.event.seq,
        time: match_.event.time,
        call_id: data.sub_call_id.clone(),
        parent_call_id: Some(data.parent_call_id.clone()),
        name: data.name.clone(),
        args: previous
            .map(|block| block.args().clone())
            .unwrap_or_else(|| PartialArguments::from_object(data.arguments.clone())),
        call: Some(ToolCallRef {
            name: data.name.clone(),
            args_raw: arguments_json(&data.arguments),
        }),
        call_time: match previous {
            Some(ToolCallBlock::Running(call)) => Some(call.time),
            _ => None,
        },
        content: data.content.clone().unwrap_or_default(),
        meta: data.meta.clone(),
        is_error: data.is_error.unwrap_or(false),
        error: data.error.clone(),
        sub_calls: Vec::new(),
    }
}

/// Whether attaching `child` below `parent` preserves acyclic depth-bounded structure.
pub fn accepts_edge(state: &ToolState, parent: &str, child: &str) -> bool {
    if parent == child || state.parents.contains_key(child) {
        return false;
    }
    let mut cursor = Some(parent.to_string());
    let mut parent_depth = 0usize;
    let mut ancestors = HashSet::new();
    while let Some(current) = cursor {
        if current == child || ancestors.contains(&current) {
            return false;
        }
        ancestors.insert(current.clone());
        parent_depth += 1;
        cursor = state.parents.get(&current).cloned();
    }

    let mut pending = vec![(child.to_string(), 1usize)];
    let mut descendants = HashSet::new();
    let mut subtree_depth = 0usize;
    let mut index = 0usize;
    while index < pending.len() {
        let (candidate, depth) = pending[index].clone();
        index += 1;
        if descendants.contains(&candidate) {
            return false;
        }
        descendants.insert(candidate.clone());
        subtree_depth = subtree_depth.max(depth);
        if let Some(children) = state.children.get(&candidate) {
            for nested in children {
                pending.push((nested.clone(), depth + 1));
            }
        }
    }
    parent_depth + subtree_depth <= MAX_DEPTH
}

/// Apply one PTC dispatch start/settle event.
pub fn update_dispatch(state: &ToolState, match_: &ConversationMatch) -> ToolState {
    let event = &match_.event;
    if event.event_type != "tool/ptc-dispatch-start" && event.event_type != "tool/ptc-dispatch" {
        return state.clone();
    }
    let data = DispatchData::from_json(&event.data);
    let parent_id = data.parent_call_id.clone();
    let child_id = data.sub_call_id.clone();
    let siblings = state.children.get(&parent_id).cloned().unwrap_or_default();
    let index = siblings.iter().position(|sibling| sibling == &child_id);
    if index.is_none() && !accepts_edge(state, &parent_id, &child_id) {
        return state.clone();
    }
    if event.event_type == "tool/ptc-dispatch-start" && index.is_some() {
        return state.clone();
    }

    let mut calls = state.calls.clone();
    let previous = calls.get(&child_id).cloned();
    calls.insert(
        child_id.clone(),
        if event.event_type == "tool/ptc-dispatch-start" {
            ToolCallBlock::Running(child_call(match_, &data))
        } else {
            ToolCallBlock::Settled(child_result(match_, &data, previous.as_ref()))
        },
    );
    if index.is_some() {
        return ToolState {
            calls,
            ..state.clone()
        };
    }
    let mut children = state.children.clone();
    let mut next_siblings = siblings;
    next_siblings.push(child_id.clone());
    children.insert(parent_id.clone(), next_siblings);
    let mut parents = state.parents.clone();
    parents.insert(child_id, parent_id);
    ToolState {
        calls,
        children,
        parents,
        ..state.clone()
    }
}

/// Interruption boundary visible from the root start location.
pub fn interruption(context: &ConversationNodeContext<ToolState>) -> Option<LocationBoundary> {
    let location = &context.start.as_ref()?.location;
    match location {
        crate::units::u132b::contract::ConversationLocation::Step { turn, step } => {
            if step.status == crate::units::u132b::contract::LocationStatus::Closed {
                return step.end;
            }
            if turn.status == crate::units::u132b::contract::LocationStatus::Closed {
                return turn.end;
            }
            None
        }
        crate::units::u132b::contract::ConversationLocation::Turn { turn }
            if turn.status == crate::units::u132b::contract::LocationStatus::Closed =>
        {
            turn.end
        }
        _ => None,
    }
}

/// Project one call tree, synthesizing interrupted results for unfinished calls.
pub fn project_call(
    state: &ToolState,
    call_id: &str,
    interrupted_at: Option<LocationBoundary>,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Option<ToolCallBlock> {
    let block = state.calls.get(call_id)?.clone();
    if visited.contains(call_id) || depth > MAX_DEPTH {
        let mut truncated = block;
        truncated.set_sub_calls(Vec::new());
        return Some(truncated);
    }
    let mut next_visited = visited.clone();
    next_visited.insert(call_id.to_string());
    let sub_calls = state
        .children
        .get(call_id)
        .into_iter()
        .flatten()
        .filter_map(|child_id| {
            project_call(
                state,
                child_id,
                interrupted_at,
                &mut next_visited,
                depth + 1,
            )
        })
        .collect::<Vec<_>>();
    match block {
        ToolCallBlock::Settled(mut result) => {
            result.sub_calls = sub_calls;
            Some(ToolCallBlock::Settled(result))
        }
        ToolCallBlock::Running(call) => {
            let Some(boundary) = interrupted_at else {
                let mut running = call;
                running.sub_calls = sub_calls;
                return Some(ToolCallBlock::Running(running));
            };
            Some(ToolCallBlock::Settled(ToolResultNode {
                seq: boundary.seq - 0.8,
                time: boundary.time,
                call_id: call.call_id.clone(),
                parent_call_id: call.parent_call_id.clone(),
                name: call.name.clone(),
                args: call.args.clone(),
                call: Some(ToolCallRef {
                    name: call.name.clone(),
                    args_raw: call.args_raw.clone(),
                }),
                call_time: Some(call.time),
                content: Vec::new(),
                is_error: true,
                error: Some(ToolError {
                    name: "Interrupted".to_string(),
                    code: "interrupted".to_string(),
                    reason: None,
                }),
                meta: None,
                sub_calls,
            }))
        }
    }
}

/// Reconstruct the root from a result-only history window.
pub fn fallback_state(context: &ConversationNodeContext<ToolState>) -> Option<ToolState> {
    let result_match = context
        .matches
        .iter()
        .find(|match_| match_.event.event_type == "tool/result")?;
    let root = root_result(result_match, None)?;
    let mut state = ToolState {
        root_id: root.call_id.clone(),
        calls: HashMap::from([(root.call_id.clone(), ToolCallBlock::Settled(root))]),
        children: HashMap::new(),
        parents: HashMap::new(),
    };
    for match_ in &context.matches {
        state = update_dispatch(&state, match_);
    }
    Some(state)
}

/// Trajectory root tool definition.
pub struct TrajectoryToolDefinition;

impl TrajectoryToolDefinition {
    /// Definition kind.
    pub const KIND: &'static str = "trajectory-tool-call";

    /// Extract root call identity from tool and dispatch events.
    pub fn match_event_impl(event: &SessionEvent) -> Option<ConversationMatchResult> {
        match event.event_type.as_str() {
            "tool/call" => Some(ConversationMatchResult {
                id: event.data.get("callId").map(js_string).unwrap_or_default(),
                role: ConversationMatchRole::Start,
                exclusive: false,
            }),
            "tool/result" => Some(ConversationMatchResult {
                id: event
                    .data
                    .get("message")
                    .and_then(|message| message.get("source"))
                    .and_then(|source| source.get("callId"))
                    .map(js_string)
                    .unwrap_or_default(),
                role: ConversationMatchRole::Update,
                exclusive: false,
            }),
            "tool/ptc-dispatch-start" | "tool/ptc-dispatch" => {
                let root_call_id = event.data.get("rootCallId")?;
                let root_call_id = root_call_id.as_str()?;
                if root_call_id.is_empty() {
                    None
                } else {
                    Some(ConversationMatchResult {
                        id: root_call_id.to_string(),
                        role: ConversationMatchRole::Update,
                        exclusive: false,
                    })
                }
            }
            _ => None,
        }
    }

    /// Initialize the root state.
    pub fn start(
        &self,
        _context: &ConversationNodeContext<ToolState>,
        match_: &ConversationMatch,
    ) -> Result<ToolState, ToolDefinitionStartError> {
        let root = root_call(match_)?;
        Ok(ToolState {
            root_id: root.call_id.clone(),
            calls: HashMap::from([(root.call_id.clone(), ToolCallBlock::Running(root))]),
            children: HashMap::new(),
            parents: HashMap::new(),
        })
    }

    /// Apply one root result or nested dispatch event.
    pub fn update(
        &self,
        context: &ConversationNodeContext<ToolState>,
        match_: &ConversationMatch,
    ) -> ToolState {
        let state = context
            .state
            .as_ref()
            .expect("trajectory tool update requires state");
        if match_.event.event_type != "tool/result" {
            return update_dispatch(state, match_);
        }
        let previous = state.calls.get(&state.root_id);
        let running = match previous {
            Some(ToolCallBlock::Running(call)) => Some(call),
            _ => None,
        };
        let Some(result) = root_result(match_, running) else {
            return state.clone();
        };
        let mut calls = state.calls.clone();
        calls.insert(state.root_id.clone(), ToolCallBlock::Settled(result));
        ToolState {
            calls,
            ..state.clone()
        }
    }

    /// Materialize the root tool contribution.
    pub fn build_view_node(
        &self,
        context: &ConversationNodeContext<ToolState>,
    ) -> Option<crate::units::u132b::contract::TrajectoryConversationViewNode> {
        let state = context.state.clone().or_else(|| fallback_state(context))?;
        let root = project_call(
            &state,
            &state.root_id,
            interruption(context),
            &mut HashSet::new(),
            1,
        )?;
        let anchor_seq = context
            .start
            .as_ref()
            .map(|start| start.event.seq)
            .or_else(|| match &root {
                ToolCallBlock::Settled(result) => Some(result.seq),
                ToolCallBlock::Running(_) => None,
            })
            .or_else(|| context.matches.first().map(|match_| match_.event.seq))
            .unwrap_or(0.0);
        Some(trajectory_node(
            context,
            anchor_seq,
            TrajectoryContribution::Tool { root },
        ))
    }
}

impl TrajectoryEventDefinitionFace for TrajectoryToolDefinition {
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

/// Register the trajectory tool lifecycle.
pub fn register_trajectory_tool_definition(
    registrar: &mut dyn crate::units::u132b::contract::TrajectoryDefinitionRegistrar,
) {
    registrar.register_event_definition(Box::new(TrajectoryToolDefinition));
}
