//! Root Tool preparation, dispatch, result, and nested PTC calls
//! (`conversation-nodes/tool.ts`).

use std::collections::{BTreeMap, HashSet, VecDeque};

use dsh_prelude::serde_json::Value;
use dsh_util_values::units::u079c::PartialArguments;

use super::events::{
    CHAT_SYNTHETIC_SEQ_OFFSETS, ChatNode, ChatNodeData, ChatVisibility, ConversationEvent,
    ConversationLocation, ConversationMatch, ConversationMatchResult, ConversationNodeContext,
    ConversationNodeRegistration, ConversationNodeRegistry, ConversationPublication,
    LocationStatus, StreamChunk, chat_node, context_location, json_id,
};

pub const MAX_DEPTH: usize = 256;

/// Identity and placement shared by tool preparation and dispatch.
#[derive(Clone, Debug)]
pub struct ToolCallHead {
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub turn: u32,
    pub step: u32,
    pub time: f64,
    pub sub_calls: Vec<ToolCallBlock>,
    pub args: PartialArguments,
}

/// A named model call whose complete arguments are not yet available.
#[derive(Clone, Debug)]
pub struct PreparingToolCall {
    pub head: ToolCallHead,
}

/// A dispatched tool call with complete arguments and no result yet.
#[derive(Clone, Debug)]
pub struct StartedToolCall {
    pub head: ToolCallHead,
    pub args_raw: String,
}

/// Failure identity carried outside model content on a failed tool result.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolError {
    pub name: String,
    pub code: String,
    pub reason: Option<String>,
}

/// A tool result paired (when in-window) with its call head.
#[derive(Clone, Debug)]
pub struct ToolResultNode {
    pub kind: &'static str,
    pub seq: f64,
    pub time: f64,
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub args: PartialArguments,
    pub call: Option<ToolCallSummary>,
    pub call_time: Option<f64>,
    pub content: Vec<Value>,
    pub is_error: bool,
    pub error: Option<ToolError>,
    pub meta: Option<Value>,
    pub sub_calls: Vec<ToolCallBlock>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCallSummary {
    pub name: String,
    pub args_raw: String,
}

/// One preparing, dispatched, or settled call, recursively owning child calls.
#[derive(Clone, Debug)]
pub enum ToolCallBlock {
    Preparing(PreparingToolCall),
    Start(StartedToolCall),
    Result(ToolResultNode),
}

impl ToolCallBlock {
    pub fn call_id(&self) -> &str {
        match self {
            Self::Preparing(call) => &call.head.call_id,
            Self::Start(call) => &call.head.call_id,
            Self::Result(result) => &result.call_id,
        }
    }

    pub fn parent_call_id(&self) -> Option<&str> {
        match self {
            Self::Preparing(call) => call.head.parent_call_id.as_deref(),
            Self::Start(call) => call.head.parent_call_id.as_deref(),
            Self::Result(result) => result.parent_call_id.as_deref(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Preparing(call) => &call.head.name,
            Self::Start(call) => &call.head.name,
            Self::Result(result) => &result.name,
        }
    }

    pub fn time(&self) -> f64 {
        match self {
            Self::Preparing(call) => call.head.time,
            Self::Start(call) => call.head.time,
            Self::Result(result) => result.time,
        }
    }

    pub fn args(&self) -> &PartialArguments {
        match self {
            Self::Preparing(call) => &call.head.args,
            Self::Start(call) => &call.head.args,
            Self::Result(result) => &result.args,
        }
    }

    pub fn sub_calls(&self) -> &[ToolCallBlock] {
        match self {
            Self::Preparing(call) => &call.head.sub_calls,
            Self::Start(call) => &call.head.sub_calls,
            Self::Result(result) => &result.sub_calls,
        }
    }

    fn set_sub_calls(&mut self, children: Vec<ToolCallBlock>) {
        match self {
            Self::Preparing(call) => call.head.sub_calls = children,
            Self::Start(call) => call.head.sub_calls = children,
            Self::Result(result) => result.sub_calls = children,
        }
    }

    pub fn is_preparing(&self) -> bool {
        matches!(self, Self::Preparing(_))
    }

    pub fn is_result(&self) -> bool {
        matches!(self, Self::Result(_))
    }
}

/// Root Tool lifecycle with recursively nested subcalls.
#[derive(Clone, Debug, Default)]
pub struct ToolState {
    /// Absent until a named delta or `tool/call` identifies the call.
    pub root: Option<ToolCallBlock>,
    pub children: BTreeMap<String, Vec<ToolCallBlock>>,
    pub parents: BTreeMap<String, String>,
}

/// Root Tool row payload; the root lifecycle owns all recursive subcalls.
#[derive(Clone, Debug)]
pub struct ToolChatData {
    pub root: ToolCallBlock,
}

pub fn json_arguments(value: &Value) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

pub fn root_call(
    conversation_match: &ConversationMatch,
    previous: Option<&ToolCallBlock>,
) -> Result<StartedToolCall, String> {
    let event = &conversation_match.event;
    if event.event_type != "tool/call" {
        return Err("tool-call start requires tool/call".into());
    }
    let arguments = event
        .data
        .get("arguments")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let args = match previous {
        None => PartialArguments::from_text(arguments.clone()),
        Some(previous) => previous.args().clone().settle(&arguments),
    };
    Ok(StartedToolCall {
        head: ToolCallHead {
            call_id: event.data.get("callId").map(json_id).unwrap_or_default(),
            parent_call_id: None,
            name: event
                .data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            turn: event.turn().unwrap_or(0),
            step: event.step().unwrap_or(0),
            time: event.time,
            sub_calls: Vec::new(),
            args,
        },
        args_raw: arguments,
    })
}

fn root_preparing_mut(root: &mut ToolCallBlock) -> Option<&mut PreparingToolCall> {
    match root {
        ToolCallBlock::Preparing(call) => Some(call),
        _ => None,
    }
}

/// Retain argument fragments in the named call's lazy view. Root replacement
/// belongs to publication, after all pending fragments can be observed together.
pub fn apply_delta(state: &ToolState, conversation_match: &ConversationMatch) -> ToolState {
    let event = &conversation_match.event;
    if event.event_type != "assistant/live-chunk" {
        return state.clone();
    }
    let Some(chunk) = event.stream_chunk() else {
        return state.clone();
    };
    let mut next = state.clone();
    match chunk {
        StreamChunk::BlockEnd { block, .. }
            if block.get("type").and_then(Value::as_str) == Some("tool-call") =>
        {
            let Some(root) = next.root.as_mut().and_then(root_preparing_mut) else {
                return state.clone();
            };
            root.head.name = block
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let arguments = block
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or_default();
            root.head.args = root.head.args.clone().settle(arguments);
            next
        }
        StreamChunk::ToolCallDelta {
            id,
            name,
            arguments_delta,
            ..
        } => {
            if next.root.is_none() {
                // An unnamed delta before the name is skipped; a view opened late
                // sees a non-object prefix and reports nothing.
                let Some(name) = name else {
                    return state.clone();
                };
                let mut args = PartialArguments::streaming();
                args.append(&arguments_delta);
                next.root = Some(ToolCallBlock::Preparing(PreparingToolCall {
                    head: ToolCallHead {
                        call_id: json_id(&id),
                        parent_call_id: None,
                        name,
                        turn: event.turn().unwrap_or(0),
                        step: event.step().unwrap_or(0),
                        time: event.time,
                        sub_calls: Vec::new(),
                        args,
                    },
                }));
                return next;
            }
            let Some(root) = next.root.as_mut().and_then(root_preparing_mut) else {
                return state.clone();
            };
            if root.head.args.is_sealed() {
                return state.clone();
            }
            root.head.args.append(&arguments_delta);
            next
        }
        _ => state.clone(),
    }
}

/// Publish a preparing root only when one observed lazy answer changed.
pub fn preparing_block(
    mut root: PreparingToolCall,
    current: Option<&ToolCallBlock>,
) -> PreparingToolCall {
    let changed = root.head.args.refresh();
    if !changed
        && let Some(ToolCallBlock::Preparing(current)) = current
        && current.head.name == root.head.name
    {
        return current.clone();
    }
    root
}

fn tool_error(value: Option<&Value>) -> Option<ToolError> {
    let value = value?;
    Some(ToolError {
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        code: value
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        reason: value
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

pub fn root_result(
    conversation_match: &ConversationMatch,
    previous: Option<&StartedToolCall>,
) -> Option<ToolResultNode> {
    let event = &conversation_match.event;
    if event.event_type != "tool/result" {
        return None;
    }
    let message = event.data.get("message")?;
    Some(ToolResultNode {
        kind: "tool-result",
        seq: event.seq,
        time: event.time,
        call_id: message
            .get("source")
            .and_then(|source| source.get("callId"))
            .map(json_id)
            .unwrap_or_default(),
        parent_call_id: None,
        name: previous
            .map(|call| call.head.name.clone())
            .unwrap_or_default(),
        args: previous
            .map(|call| call.head.args.clone())
            .unwrap_or_else(PartialArguments::empty),
        call: previous.map(|call| ToolCallSummary {
            name: call.head.name.clone(),
            args_raw: call.args_raw.clone(),
        }),
        call_time: previous.map(|call| call.head.time),
        content: message
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        is_error: message.get("isError").and_then(Value::as_bool) == Some(true),
        error: tool_error(event.data.get("error")),
        meta: event.data.get("meta").cloned(),
        sub_calls: Vec::new(),
    })
}

/// Dispatch payload shared by PTC start and settlement events.
#[derive(Clone, Debug)]
pub struct DispatchData {
    pub parent_call_id: String,
    pub sub_call_id: String,
    pub name: String,
    pub arguments: Value,
    pub is_error: Option<bool>,
    pub error: Option<ToolError>,
    pub content: Option<Vec<Value>>,
    pub meta: Option<Value>,
}

impl DispatchData {
    pub fn from_event(event: &ConversationEvent) -> Option<Self> {
        Some(Self {
            parent_call_id: event.data.get("parentCallId").map(json_id)?,
            sub_call_id: event.data.get("subCallId").map(json_id)?,
            name: event
                .data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            arguments: event.data.get("arguments").cloned().unwrap_or(Value::Null),
            is_error: event.data.get("isError").and_then(Value::as_bool),
            error: tool_error(event.data.get("error")),
            content: event.data.get("content").and_then(Value::as_array).cloned(),
            meta: event.data.get("meta").cloned(),
        })
    }
}

pub fn child_call(conversation_match: &ConversationMatch, data: &DispatchData) -> StartedToolCall {
    let args_raw = json_arguments(&data.arguments);
    StartedToolCall {
        head: ToolCallHead {
            call_id: data.sub_call_id.clone(),
            parent_call_id: Some(data.parent_call_id.clone()),
            name: data.name.clone(),
            turn: location_turn(conversation_match),
            step: location_step(conversation_match),
            time: conversation_match.event.time,
            sub_calls: Vec::new(),
            args: PartialArguments::from_object(data.arguments.clone()),
        },
        args_raw,
    }
}

pub fn child_result(
    conversation_match: &ConversationMatch,
    data: &DispatchData,
    previous: Option<&ToolCallBlock>,
) -> ToolResultNode {
    ToolResultNode {
        kind: "tool-result",
        seq: conversation_match.event.seq,
        time: conversation_match.event.time,
        call_id: data.sub_call_id.clone(),
        parent_call_id: Some(data.parent_call_id.clone()),
        name: data.name.clone(),
        args: previous
            .filter(|block| !block.is_result())
            .map(|block| block.args().clone())
            .unwrap_or_else(|| PartialArguments::from_object(data.arguments.clone())),
        call: Some(ToolCallSummary {
            name: data.name.clone(),
            args_raw: json_arguments(&data.arguments),
        }),
        call_time: previous.map(|block| block.time()),
        content: data.content.clone().unwrap_or_default(),
        meta: data.meta.clone(),
        is_error: data.is_error == Some(true),
        error: data.error.clone(),
        sub_calls: Vec::new(),
    }
}

pub fn location_turn(conversation_match: &ConversationMatch) -> u32 {
    conversation_match
        .location
        .turn_location()
        .map(|turn| turn.turn)
        .unwrap_or(0)
}

pub fn location_step(conversation_match: &ConversationMatch) -> u32 {
    conversation_match
        .location
        .step_location()
        .map(|step| step.step)
        .unwrap_or(0)
}

pub fn accepts_edge(state: &ToolState, parent: &str, child: &str) -> bool {
    if parent == child || state.parents.contains_key(child) {
        return false;
    }
    let mut cursor = Some(parent.to_owned());
    let mut parent_depth = 0usize;
    let mut ancestors = HashSet::<String>::new();
    while let Some(current) = cursor {
        if current == child || ancestors.contains(&current) {
            return false;
        }
        ancestors.insert(current.clone());
        parent_depth += 1;
        cursor = state.parents.get(&current).cloned();
    }

    let mut pending = VecDeque::from([(child.to_owned(), 1usize)]);
    let mut descendants = HashSet::<String>::new();
    let mut subtree_depth = 0usize;
    while let Some((call_id, depth)) = pending.pop_front() {
        if descendants.contains(&call_id) {
            return false;
        }
        descendants.insert(call_id.clone());
        subtree_depth = subtree_depth.max(depth);
        for nested in state.children.get(&call_id).into_iter().flatten() {
            pending.push_back((nested.call_id().to_owned(), depth + 1));
        }
    }
    parent_depth + subtree_depth <= MAX_DEPTH
}

pub fn update_dispatch(state: &ToolState, conversation_match: &ConversationMatch) -> ToolState {
    let event = &conversation_match.event;
    if event.event_type != "tool/ptc-dispatch-start" && event.event_type != "tool/ptc-dispatch" {
        return state.clone();
    }
    let Some(data) = DispatchData::from_event(event) else {
        return state.clone();
    };
    let parent_call_id = data.parent_call_id.clone();
    let sub_call_id = data.sub_call_id.clone();
    let siblings = state
        .children
        .get(&parent_call_id)
        .cloned()
        .unwrap_or_default();
    let index = siblings
        .iter()
        .position(|candidate| candidate.call_id() == sub_call_id);

    if event.event_type == "tool/ptc-dispatch-start" {
        if index.is_some() || !accepts_edge(state, &parent_call_id, &sub_call_id) {
            return state.clone();
        }
        let mut next = state.clone();
        let mut siblings = siblings;
        siblings.push(ToolCallBlock::Start(child_call(conversation_match, &data)));
        next.children.insert(parent_call_id, siblings);
        next.parents.insert(sub_call_id, data.parent_call_id);
        return next;
    }

    if index.is_none() && !accepts_edge(state, &parent_call_id, &sub_call_id) {
        return state.clone();
    }
    let previous = index.and_then(|at| siblings.get(at));
    let settled = ToolCallBlock::Result(child_result(conversation_match, &data, previous));
    let mut next = state.clone();
    let mut siblings = siblings;
    if let Some(index) = index {
        siblings[index] = settled;
    } else {
        siblings.push(settled);
        next.parents.insert(sub_call_id, data.parent_call_id);
    }
    next.children.insert(parent_call_id, siblings);
    next
}

fn with_projected_children(block: &ToolCallBlock, children: Vec<ToolCallBlock>) -> ToolCallBlock {
    let mut projected = block.clone();
    projected.set_sub_calls(children);
    projected
}

/// Project nested child calls into a root. An interrupted started call is
/// materialized as the synthetic failed result rendered at the closing boundary.
pub fn project_block(
    block: &ToolCallBlock,
    state: &ToolState,
    interrupted_at: Option<ClosingTime>,
    visited: &HashSet<String>,
    depth: usize,
) -> ToolCallBlock {
    if block.is_preparing() {
        return block.clone();
    }
    if visited.contains(block.call_id()) || depth > MAX_DEPTH {
        return with_projected_children(block, Vec::new());
    }
    let mut next_visited = visited.clone();
    next_visited.insert(block.call_id().to_owned());
    let source_children = state
        .children
        .get(block.call_id())
        .cloned()
        .unwrap_or_else(|| block.sub_calls().to_vec());
    let children: Vec<ToolCallBlock> = source_children
        .iter()
        .map(|child| project_block(child, state, interrupted_at, &next_visited, depth + 1))
        .collect();
    if block.is_result() || interrupted_at.is_none() {
        return with_projected_children(block, children);
    }
    let interrupted = interrupted_at.expect("checked above");
    let running = match block {
        ToolCallBlock::Start(call) => call,
        ToolCallBlock::Preparing(_) => unreachable!("preparing returns before recursion"),
        ToolCallBlock::Result(_) => unreachable!("results return above"),
    };
    ToolCallBlock::Result(ToolResultNode {
        kind: "tool-result",
        seq: interrupted.seq + CHAT_SYNTHETIC_SEQ_OFFSETS.interrupted_followup,
        time: interrupted.time,
        call_id: running.head.call_id.clone(),
        parent_call_id: running.head.parent_call_id.clone(),
        name: running.head.name.clone(),
        args: running.head.args.clone(),
        call: Some(ToolCallSummary {
            name: running.head.name.clone(),
            args_raw: running.args_raw.clone(),
        }),
        call_time: Some(running.head.time),
        content: Vec::new(),
        is_error: true,
        error: Some(ToolError {
            name: "Interrupted".into(),
            code: "interrupted".into(),
            reason: None,
        }),
        meta: None,
        sub_calls: children,
    })
}

/// Structural equality used by the oracle's reference cache. Native projection
/// does not depend on object identity, so equality compares the stable recursive
/// call identities and lifecycle discriminant rather than allocating a cache.
pub fn same_references(left: &[ToolCallBlock], right: &[ToolCallBlock]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.call_id() == right.call_id() && left.is_result() == right.is_result()
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosingTime {
    pub seq: f64,
    pub time: f64,
}

pub fn interruption(context: &ConversationNodeContext<ToolState>) -> Option<ClosingTime> {
    let location = context.start.as_ref().map(|start| &start.location)?;
    if let Some(step) = location.step_location()
        && step.status == LocationStatus::Closed
    {
        return step.end.as_ref().map(|end| ClosingTime {
            seq: end.seq,
            time: end.time,
        });
    }
    if let Some(turn) = location.turn_location()
        && turn.status == LocationStatus::Closed
    {
        return turn.end.as_ref().map(|end| ClosingTime {
            seq: end.seq,
            time: end.time,
        });
    }
    None
}

pub fn fallback_state(context: &ConversationNodeContext<ToolState>) -> Option<ToolState> {
    let root_match = context
        .matches
        .iter()
        .find(|candidate| candidate.event.event_type == "tool/result")?;
    let root = root_result(root_match, None)?;
    let mut state = ToolState {
        root: Some(ToolCallBlock::Result(root)),
        children: BTreeMap::new(),
        parents: BTreeMap::new(),
    };
    for candidate in &context.matches {
        state = update_dispatch(&state, candidate);
    }
    Some(state)
}

pub fn match_event(event: &ConversationEvent) -> Option<ConversationMatchResult> {
    match event.event_type.as_str() {
        "assistant/live-chunk" => {
            let chunk = event.stream_chunk()?;
            match chunk {
                StreamChunk::BlockEnd { block, .. }
                    if block.get("type").and_then(Value::as_str) == Some("tool-call") =>
                {
                    Some(ConversationMatchResult::start(
                        block.get("id").map(json_id).unwrap_or_default(),
                    ))
                }
                StreamChunk::ToolCallDelta { id, .. } => {
                    Some(ConversationMatchResult::start(json_id(&id)))
                }
                _ => None,
            }
        }
        "tool/call" => Some(ConversationMatchResult::start(
            event.data.get("callId").map(json_id).unwrap_or_default(),
        )),
        "tool/result" if event.is_append_surface_event() => Some(ConversationMatchResult::update(
            event
                .data
                .get("message")
                .and_then(|message| message.get("source"))
                .and_then(|source| source.get("callId"))
                .map(json_id)
                .unwrap_or_default(),
        )),
        "tool/ptc-dispatch-start" | "tool/ptc-dispatch" => {
            let root_call_id = event.data.get("rootCallId").and_then(Value::as_str);
            if root_call_id.is_some_and(|id| !id.is_empty()) {
                Some(ConversationMatchResult::update(
                    root_call_id.unwrap_or_default(),
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn start(
    _context: &ConversationNodeContext<ToolState>,
    conversation_match: &ConversationMatch,
) -> Result<ToolState, String> {
    let state = ToolState::default();
    if conversation_match.event.event_type == "tool/call" {
        return root_call(conversation_match, None).map(|root| ToolState {
            root: Some(ToolCallBlock::Start(root)),
            ..state
        });
    }
    Ok(apply_delta(&state, conversation_match))
}

pub fn update(
    context: &ConversationNodeContext<ToolState>,
    conversation_match: &ConversationMatch,
) -> ToolState {
    let state = context.state.clone().unwrap_or_default();
    match conversation_match.event.event_type.as_str() {
        "assistant/live-chunk" => apply_delta(&state, conversation_match),
        "tool/call" => root_call(conversation_match, state.root.as_ref())
            .map(|root| ToolState {
                root: Some(ToolCallBlock::Start(root)),
                ..state.clone()
            })
            .unwrap_or(state),
        "tool/result" => {
            let running = match state.root.as_ref() {
                Some(ToolCallBlock::Start(call)) => Some(call),
                _ => None,
            };
            root_result(conversation_match, running)
                .map(|root| ToolState {
                    root: Some(ToolCallBlock::Result(root)),
                    ..state.clone()
                })
                .unwrap_or(state)
        }
        _ => update_dispatch(&state, conversation_match),
    }
}

pub fn publication(conversation_match: &ConversationMatch) -> ConversationPublication {
    if conversation_match.event.event_type == "assistant/live-chunk" {
        ConversationPublication::AnimationFrame
    } else {
        ConversationPublication::Immediate
    }
}

fn hide_current(current: Option<&ChatNode>) -> Option<ChatNode> {
    current.map(|node| {
        let mut hidden = node.clone();
        hidden.visibility = ChatVisibility::Hidden;
        hidden
    })
}

/// Materialize the root Tool lifecycle and nested-subcall view node.
pub fn build_view_node(context: &ConversationNodeContext<ToolState>) -> Option<ChatNode> {
    let current = context.current.get("chat").and_then(Option::as_ref);
    let state = context.state.clone().or_else(|| fallback_state(context));
    let Some(state) = state else {
        return hide_current(current);
    };
    let Some(root) = state.root.clone() else {
        return hide_current(current);
    };
    let interrupted_at = interruption(context);
    let root = match root {
        ToolCallBlock::Preparing(call) => ToolCallBlock::Preparing(preparing_block(
            call,
            current.and_then(|node| match &node.data {
                ChatNodeData::ToolCall(data) => Some(&data.root),
                _ => None,
            }),
        )),
        root => root,
    };
    let projected = project_block(&root, &state, interrupted_at, &HashSet::new(), 1);
    let anchor = context
        .start
        .as_ref()
        .map(|start| start.event.seq)
        .or_else(|| match &state.root {
            Some(ToolCallBlock::Result(result)) => Some(result.seq),
            _ => context.matches.first().map(|first| first.event.seq),
        })
        .unwrap_or(0.0);
    let preparing = projected.is_preparing();
    let visibility = if preparing && interrupted_at.is_some() {
        ChatVisibility::Hidden
    } else {
        ChatVisibility::Visible
    };
    Some(chat_node(
        context,
        "tool-call",
        anchor,
        ChatNodeData::ToolCall(ToolChatData { root: projected }),
        Some(context_location(context)),
        Some(visibility),
        None,
    ))
}

/// Register the root Tool lifecycle and nested-subcall contribution through
/// the native ui-conversation registry seam.
pub fn register_tool_conversation_node(registry: &mut impl ConversationNodeRegistry) {
    registry.register(ConversationNodeRegistration {
        kind: "tool-call",
        target: Some("chat"),
        event_types: &[
            "assistant/live-chunk",
            "tool/call",
            "tool/result",
            "tool/ptc-dispatch-start",
            "tool/ptc-dispatch",
        ],
    });
}
