//! Chat projection: ordered rows, process grouping, bottom exchange membership,
//! navigation previews, and incremental snapshot publication.
//!
//! The web implementation spreads this behavior across the conversation-node
//! definitions and `chat-snapshot-builder.ts`. This module keeps the same data
//! invariants in a native, UI-toolkit-independent core so GPUI rendering stays
//! a pure projection of it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::format::{preview_text, reasoning_text};
use crate::chat::model::{
    ChatGroupTree, ChatNode, ChatNodeData, ProcessActivity, ProcessActivityCount,
    ProcessActivitySummary, ProcessGroupData, StepReading, ToolCallBlock, TurnContext,
    TurnEndReason, TurnProcessSpec, TurnStatus, assistant_step_reading,
    has_assistant_reply_content, is_at_or_outside, is_running_tool, is_visible_chat_node,
};

/// Timeline subset consumed by Chat presentation.
///
/// Producers must keep each [`TurnContext`] current through `turn/end`: process
/// chrome reads the projected status, end reason, and boundary times from here
/// rather than expecting immutable nodes created at `turn/start` to mutate.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationTimelineSnapshot {
    pub turn_order: Vec<u32>,
    pub turns: BTreeMap<u32, TurnContext>,
}

/// One loaded Turn projected into the compact Chat navigation rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnNavigationItem {
    pub turn: u32,
    pub anchor_key: String,
    pub prompt: String,
    pub response: String,
}

/// Cross-Node presentation facts derived for one Turn process.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurnProcessPresentation {
    pub turn: u32,
    pub spec: TurnProcessSpec,
    pub turn_started: bool,
    pub turn_closed: bool,
    /// Current timeline status/end facts for the owning Turn. These are projected
    /// beside the immutable node payload because a node created at `turn/start`
    /// cannot carry later `turn/end` facts by value.
    pub turn_status: Option<TurnStatus>,
    pub end_reason: Option<TurnEndReason>,
    pub start_time_ms: Option<u64>,
    pub end_time_ms: Option<u64>,
    pub has_external_process: bool,
    pub has_non_reply_process: bool,
    pub has_interleaved_input: bool,
}

/// Stable live Location index for Chat nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatLocationNodeIndex {
    turns: BTreeMap<u32, Vec<String>>,
    steps: BTreeMap<(u32, u32), Vec<String>>,
    positions: BTreeMap<String, GroupNodePosition>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNodePosition {
    pub turn: Option<u32>,
    pub previous: Option<String>,
    pub next: Option<String>,
}

impl ChatLocationNodeIndex {
    pub fn get_turn(&self, turn: u32) -> &[String] {
        self.turns.get(&turn).map_or(&[], Vec::as_slice)
    }

    pub fn get_step(&self, turn: u32, step: u32) -> &[String] {
        self.steps.get(&(turn, step)).map_or(&[], Vec::as_slice)
    }

    pub fn get_position(&self, key: &str) -> Option<&GroupNodePosition> {
        self.positions.get(key)
    }

    fn rebuild(order: &[String], nodes: &BTreeMap<String, ChatNode>) -> Self {
        let mut turns: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        let mut steps: BTreeMap<(u32, u32), Vec<String>> = BTreeMap::new();
        let mut positions = BTreeMap::new();
        for (index, key) in order.iter().enumerate() {
            let Some(node) = nodes.get(key) else { continue };
            let (turn, step) = node.location.coordinates();
            let position = GroupNodePosition {
                turn,
                previous: index.checked_sub(1).and_then(|i| order.get(i)).cloned(),
                next: order.get(index + 1).cloned(),
            };
            positions.insert(key.clone(), position);
            if let Some(turn) = turn {
                turns.entry(turn).or_default().push(key.clone());
                if let Some(step) = step {
                    steps.entry((turn, step)).or_default().push(key.clone());
                }
            }
        }
        Self {
            turns,
            steps,
            positions,
        }
    }
}

fn as_record(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn read_string<'a>(record: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    record
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn collect_strings(
    source: &serde_json::Map<String, Value>,
    member: &str,
    field: &str,
) -> Vec<String> {
    let mut seen = Vec::<String>::new();
    for entry in source
        .get(member)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(value) = entry.as_object().and_then(|r| read_string(r, field))
            && !seen.iter().any(|existing| existing == value)
        {
            seen.push(value.to_owned());
        }
    }
    seen
}

/// Read distinct labels cited by a durable cross-session recall source.
pub fn session_recall_labels(source: &Value) -> Vec<String> {
    let Some(record) = as_record(source) else {
        return Vec::new();
    };
    if read_string(record, "kind") != Some("session-reference") {
        return Vec::new();
    }
    collect_strings(record, "references", "label")
}

/// Read the skill name a durable skill-invocation injection loaded.
pub fn skill_invocation_name(source: &Value) -> Option<String> {
    let record = as_record(source)?;
    if read_string(record, "kind") != Some("skill-invocation") {
        return None;
    }
    read_string(record, "name").map(str::to_owned)
}

/// Display-safe failure fields retained by Chat projections. AUTH diagnostics
/// can contain masked credentials, so UI state keeps only the stable code.
pub fn display_failure(failure: &Value) -> (Option<String>, String) {
    let Some(record) = failure.as_object() else {
        return (None, failure.to_string());
    };
    let code = record
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_owned);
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

fn with_reference_labels(node: &ChatNode, labels: &[String]) -> ChatNode {
    let mut next = node.clone();
    match &mut next.data {
        ChatNodeData::User(data) => {
            data.reference_labels = (!labels.is_empty()).then(|| labels.to_vec())
        }
        ChatNodeData::Steering(data) => {
            data.reference_labels = (!labels.is_empty()).then(|| labels.to_vec())
        }
        _ => return next,
    }
    next
}

fn with_skill_names(node: &ChatNode, names: &[String]) -> ChatNode {
    let mut next = node.clone();
    match &mut next.data {
        ChatNodeData::User(data) => data.skill_names = (!names.is_empty()).then(|| names.to_vec()),
        ChatNodeData::Steering(data) => {
            data.skill_names = (!names.is_empty()).then(|| names.to_vec())
        }
        _ => return next,
    }
    next
}

fn message_reference_seq(node: &ChatNode) -> Option<u64> {
    match &node.data {
        ChatNodeData::User(data) => Some(data.seq),
        ChatNodeData::Steering(data) => Some(data.seq),
        _ => None,
    }
}

fn following_recall(node: &ChatNode) -> Option<(u64, Vec<String>)> {
    let ChatNodeData::Context(data) = &node.data else {
        return None;
    };
    Some((
        data.seq.saturating_sub(1),
        session_recall_labels(&data.source),
    ))
}

/// Associate direct messages with adjacent recall events and step-loaded skills.
pub fn decorate_direct_messages(nodes: &[ChatNode]) -> Vec<ChatNode> {
    let mut labels_by_message = HashMap::<u64, Vec<String>>::new();
    for node in nodes {
        if let Some((message_seq, labels)) = following_recall(node)
            && !labels.is_empty()
        {
            labels_by_message.insert(message_seq, labels);
        }
    }

    #[derive(Clone)]
    struct SlashEntry {
        key: String,
        seq: u64,
        kind: SlashKind,
        name: Option<String>,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SlashKind {
        Message,
        Skill,
        Boundary,
    }
    let mut entries = Vec::new();
    for node in nodes {
        let entry = match &node.data {
            ChatNodeData::User(_) | ChatNodeData::Steering(_) => Some(SlashEntry {
                key: node.key.clone(),
                seq: node.anchor_seq,
                kind: SlashKind::Message,
                name: None,
            }),
            ChatNodeData::Context(data) => {
                skill_invocation_name(&data.source).map(|name| SlashEntry {
                    key: node.key.clone(),
                    seq: node.anchor_seq,
                    kind: SlashKind::Skill,
                    name: Some(name),
                })
            }
            _ => Some(SlashEntry {
                key: node.key.clone(),
                seq: node.anchor_seq,
                kind: SlashKind::Boundary,
                name: None,
            }),
        };
        if let Some(entry) = entry {
            entries.push(entry);
        }
    }
    entries.sort_by_key(|entry| entry.seq);
    let mut skill_names_by_message = HashMap::<String, Vec<String>>::new();
    let mut index = 0;
    while index < entries.len() {
        if entries[index].kind == SlashKind::Boundary {
            index += 1;
            continue;
        }
        let mut end = index;
        let mut names = Vec::<String>::new();
        let mut messages = Vec::<String>::new();
        while end < entries.len() && entries[end].kind != SlashKind::Boundary {
            if entries[end].kind == SlashKind::Skill {
                if let Some(name) = &entries[end].name
                    && !names.contains(name)
                {
                    names.push(name.clone());
                }
            } else {
                messages.push(entries[end].key.clone());
            }
            end += 1;
        }
        for key in messages {
            skill_names_by_message.insert(key, names.clone());
        }
        index = end;
    }

    nodes
        .iter()
        .map(|node| {
            let mut next = node.clone();
            if let Some(seq) = message_reference_seq(node)
                && let Some(labels) = labels_by_message.get(&seq)
            {
                next = with_reference_labels(&next, labels);
            }
            if let Some(names) = skill_names_by_message.get(&node.key) {
                next = with_skill_names(&next, names);
            }
            next
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
struct PresentationPosition {
    anchor: u64,
    rank: i8,
    original_anchor: u64,
}

#[derive(Default)]
struct ProcessPresentationInput {
    control_key: Option<String>,
    control_anchor_seq: Option<u64>,
    opening_input_anchor: Option<u64>,
    earliest_process_anchor: Option<u64>,
}

fn turn_process_presentation_inputs(nodes: &[&ChatNode]) -> HashMap<u32, ProcessPresentationInput> {
    let mut presentations = HashMap::<u32, ProcessPresentationInput>::new();
    for node in nodes {
        if let ChatNodeData::TurnProcess(data) = &node.data {
            let entry = presentations.entry(data.turn).or_default();
            entry.control_key = Some(node.key.clone());
            entry.control_anchor_seq = Some(data.control_anchor_seq);
        }
    }
    for node in nodes {
        let Some(turn) = node.location.turn_context().map(|t| t.turn) else {
            continue;
        };
        let entry = presentations.entry(turn).or_default();
        if is_at_or_outside(node.group_tree, ChatGroupTree::Input)
            && entry.control_anchor_seq.is_some_and(|control| {
                Some(control) == node.location.turn_context().and_then(|t| t.start_seq)
                    || node.anchor_seq < control
            })
        {
            entry.opening_input_anchor = Some(
                entry
                    .opening_input_anchor
                    .map_or(node.anchor_seq, |old| old.max(node.anchor_seq)),
            );
            continue;
        }
        if is_at_or_outside(node.group_tree, ChatGroupTree::Turn) {
            continue;
        }
        entry.earliest_process_anchor = Some(
            entry
                .earliest_process_anchor
                .map_or(node.anchor_seq, |old| old.min(node.anchor_seq)),
        );
    }
    presentations
}

fn presentation_position(
    node: &ChatNode,
    presentations: &HashMap<u32, ProcessPresentationInput>,
) -> PresentationPosition {
    let original = PresentationPosition {
        anchor: node.anchor_seq,
        rank: 0,
        original_anchor: node.anchor_seq,
    };
    let Some(turn) = node.location.turn_context().map(|t| t.turn) else {
        return original;
    };
    let Some(presentation) = presentations.get(&turn) else {
        return original;
    };
    if let Some(opening_input_anchor) = presentation.opening_input_anchor
        && node.anchor_seq < opening_input_anchor
        && !is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
    {
        return PresentationPosition {
            anchor: opening_input_anchor,
            rank: 2,
            original_anchor: node.anchor_seq,
        };
    }
    if presentation.control_key.as_deref() == Some(node.key.as_str()) {
        return if let Some(opening) = presentation.opening_input_anchor {
            PresentationPosition {
                anchor: opening,
                rank: 1,
                original_anchor: node.anchor_seq,
            }
        } else {
            PresentationPosition {
                anchor: presentation
                    .earliest_process_anchor
                    .unwrap_or(node.anchor_seq),
                rank: -1,
                original_anchor: node.anchor_seq,
            }
        };
    }
    original
}

/// Order visible Chat Nodes without changing existing relative order as process
/// eligibility changes. Opening input precedes process candidates, while each
/// synthetic process control sits between them.
pub fn ordered_visible_chat_nodes(nodes: &[ChatNode]) -> Vec<ChatNode> {
    let visible: Vec<&ChatNode> = nodes
        .iter()
        .filter(|node| is_visible_chat_node(node))
        .collect();
    let presentations = turn_process_presentation_inputs(&visible);
    let mut ordered = visible;
    ordered.sort_by(|left, right| {
        let lp = presentation_position(left, &presentations);
        let rp = presentation_position(right, &presentations);
        lp.anchor
            .cmp(&rp.anchor)
            .then(lp.rank.cmp(&rp.rank))
            .then(lp.original_anchor.cmp(&rp.original_anchor))
            .then(left.key.cmp(&right.key))
    });
    ordered.into_iter().cloned().collect()
}

/// Preview budgets, sized to the rail card's clamps and mirrored by the host outline.
pub const PROMPT_PREVIEW_LIMIT: usize = 50;
pub const RESPONSE_PREVIEW_LIMIT: usize = 120;

fn prompt_text(node: &ChatNode) -> String {
    let ChatNodeData::User(data) = &node.data else {
        return String::new();
    };
    preview_text(
        data.content.iter().filter_map(|block| block.as_text()),
        PROMPT_PREVIEW_LIMIT,
    )
}

fn response_text(node: &ChatNode) -> String {
    let ChatNodeData::AssistantStep(data) = &node.data else {
        return String::new();
    };
    preview_text(
        data.blocks.iter().filter_map(|block| match block {
            crate::chat::model::AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        }),
        RESPONSE_PREVIEW_LIMIT,
    )
}

/// Project one loaded Turn into its rail item.
pub fn turn_navigation_item(
    turn: u32,
    locations: &ChatLocationNodeIndex,
    nodes: &BTreeMap<String, ChatNode>,
) -> Option<TurnNavigationItem> {
    let loaded: Vec<&ChatNode> = locations
        .get_turn(turn)
        .iter()
        .filter_map(|key| nodes.get(key))
        .filter(|node| is_visible_chat_node(node))
        .collect();
    let user = loaded.iter().copied().find(|node| node.kind() == "user");
    let anchor = user.or_else(|| loaded.first().copied())?;
    let response = loaded
        .iter()
        .copied()
        .rev()
        .find(|node| !response_text(node).is_empty());
    Some(TurnNavigationItem {
        turn,
        anchor_key: anchor.key.clone(),
        prompt: user.map_or_else(String::new, prompt_text),
        response: response.map_or_else(String::new, response_text),
    })
}

fn normalize_live_tool_text(text: &str) -> String {
    const MAX_CHARS: usize = 160;
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = normalized.chars().count();
    if count <= MAX_CHARS {
        return normalized;
    }
    let prefix: String = normalized.chars().take(MAX_CHARS - 1).collect();
    format!("{}…", prefix.trim_end())
}

fn normalize_live_tool_detail(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => normalize_live_tool_text(text),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => {
            normalize_live_tool_text(
                &items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
        _ => String::new(),
    }
}

const LIVE_TOOL_DETAIL_KEYS: [&str; 22] = [
    "title",
    "description",
    "objective",
    "task",
    "task_name",
    "name",
    "question",
    "questions",
    "prompt",
    "message",
    "command",
    "cmd",
    "queries",
    "query",
    "pattern",
    "url",
    "uri",
    "file_path",
    "path",
    "target",
    "action",
    "status",
];

fn question_detail(value: Option<&Value>) -> String {
    let Some(items) = value.and_then(Value::as_array) else {
        return String::new();
    };
    for item in items {
        let detail = normalize_live_tool_detail(item.get("question"));
        if !detail.is_empty() {
            return detail;
        }
    }
    String::new()
}

fn live_tool_detail(call: &ToolCallBlock) -> String {
    let args = call.args();
    for key in LIVE_TOOL_DETAIL_KEYS {
        if !args.has(key) {
            continue;
        }
        let detail = if key == "questions" {
            question_detail(args.field(key))
        } else {
            args.text_prefix(key, 512)
                .map(|s| normalize_live_tool_text(&s))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| normalize_live_tool_detail(args.field(key)))
        };
        if !detail.is_empty() {
            return detail;
        }
    }
    if args.closed() {
        normalize_live_tool_detail(Some(&Value::String(call.name().to_owned())))
    } else {
        String::new()
    }
}

/// Tool category of one live or settled call.
pub fn process_activity_kind(name: &str) -> ProcessActivity {
    crate::chat::process::activity(name)
}

fn live_reasoning_detail(nodes: &[&ChatNode]) -> String {
    for node in nodes.iter().rev() {
        let ChatNodeData::AssistantStep(data) = &node.data else {
            continue;
        };
        if data.status != crate::chat::model::AssistantStatus::Running {
            continue;
        }
        for block in data.blocks.iter().rev() {
            let crate::chat::model::AssistantBlock::Reasoning { text } = block else {
                continue;
            };
            for paragraph in reasoning_text(text)
                .split("\n\n")
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                let detail = normalize_live_tool_text(&paragraph.replace("**", ""));
                if !detail.is_empty() {
                    return detail;
                }
            }
        }
    }
    String::new()
}

/// Rank categories by distinct call count, breaking ties by first appearance.
/// Context members count only when every member is Context.
pub fn process_activity(nodes: &[&ChatNode]) -> ProcessActivitySummary {
    let mut counts: Vec<(ProcessActivity, u32)> = Vec::new();
    let mut seen = HashSet::new();
    let mut running = None;
    let mut running_detail = String::new();
    let mut preparing = false;

    fn increment(counts: &mut Vec<(ProcessActivity, u32)>, kind: ProcessActivity) {
        if let Some((_, count)) = counts.iter_mut().find(|(candidate, _)| *candidate == kind) {
            *count += 1;
        } else {
            counts.push((kind, 1));
        }
    }

    fn visit(
        tool: &ToolCallBlock,
        counts: &mut Vec<(ProcessActivity, u32)>,
        seen: &mut HashSet<String>,
        running: &mut Option<ProcessActivity>,
        running_detail: &mut String,
        preparing: &mut bool,
    ) {
        let id = match tool {
            ToolCallBlock::Preparing(call) => call.head.call_id.clone(),
            ToolCallBlock::Start(call) => call.head.call_id.clone(),
            ToolCallBlock::Result(result) => result.call_id.clone(),
        };
        if seen.insert(id) {
            let kind = process_activity_kind(tool.name());
            if is_running_tool(tool) {
                *running = Some(kind);
                *running_detail = live_tool_detail(tool);
                *preparing = tool.is_preparing();
            }
            increment(counts, kind);
        }
        for child in tool.sub_calls() {
            visit(child, counts, seen, running, running_detail, preparing);
        }
    }

    for node in nodes {
        if let ChatNodeData::ToolCall(data) = &node.data {
            visit(
                &data.root,
                &mut counts,
                &mut seen,
                &mut running,
                &mut running_detail,
                &mut preparing,
            );
        }
    }
    if running.is_none() {
        running_detail = live_reasoning_detail(nodes);
    }
    if !nodes.is_empty() && nodes.iter().all(|node| node.kind() == "context") {
        counts.push((ProcessActivity::Context, nodes.len() as u32));
    }
    counts.sort_by_key(|left| std::cmp::Reverse(left.1));
    ProcessActivitySummary {
        counts: counts
            .into_iter()
            .map(|(kind, count)| ProcessActivityCount { kind, count })
            .collect(),
        running,
        running_detail,
        preparing,
    }
}

/// Chat group member reference. `group_part` splits one assistant node into its
/// reasoning row and independent response row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeReference {
    pub key: String,
    pub group_part: Option<String>,
}

/// Render entry published to the flow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RenderEntry {
    Node {
        key: String,
        group_part: Option<String>,
    },
    Group {
        key: String,
    },
}

/// Published process-group snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupSnapshot {
    pub key: String,
    pub members: Vec<NodeReference>,
    pub data: ProcessGroupData,
}

fn reasoning(node: &ChatNode) -> bool {
    matches!(&node.data, ChatNodeData::AssistantStep(data) if data.blocks.iter().any(|block| matches!(block, crate::chat::model::AssistantBlock::Reasoning { text } if !text.trim().is_empty())))
}

fn reply(node: &ChatNode) -> bool {
    matches!(&node.data, ChatNodeData::AssistantStep(data) if has_assistant_reply_content(&data.blocks))
}

fn turn_of(node: &ChatNode) -> Option<u32> {
    node.location.coordinates().0
}

/// Segment one turn into process groups between independent replies and inputs.
pub fn build_turn_groups(
    turn: u32,
    turn_closed: bool,
    turn_keys: &[String],
    nodes: &BTreeMap<String, ChatNode>,
    locations: &ChatLocationNodeIndex,
) -> (Vec<GroupSnapshot>, BTreeMap<String, Vec<RenderEntry>>) {
    let mut groups = Vec::new();
    let mut roots: BTreeMap<String, Vec<RenderEntry>> = BTreeMap::new();
    let mut pending: Vec<NodeReference> = Vec::new();
    let emit = |key: &str, entry: RenderEntry, roots: &mut BTreeMap<String, Vec<RenderEntry>>| {
        roots.entry(key.to_owned()).or_default().push(entry);
    };
    let flush = |closed: bool,
                 pending: &mut Vec<NodeReference>,
                 groups: &mut Vec<GroupSnapshot>,
                 roots: &mut BTreeMap<String, Vec<RenderEntry>>| {
        let Some(first) = pending.first() else { return };
        let member_nodes: Vec<&ChatNode> = pending
            .iter()
            .filter_map(|member| nodes.get(&member.key))
            .collect();
        let activity = process_activity(&member_nodes);
        let summary = if closed {
            ProcessActivitySummary {
                counts: activity.counts,
                running: None,
                running_detail: String::new(),
                preparing: false,
            }
        } else {
            activity
        };
        let key = format!(
            "process:{}:{}",
            first.key,
            first.group_part.as_deref().unwrap_or("")
        );
        emit(&first.key, RenderEntry::Group { key: key.clone() }, roots);
        groups.push(GroupSnapshot {
            key,
            members: std::mem::take(pending),
            data: ProcessGroupData {
                turn,
                closed: closed || turn_closed,
                summary,
            },
        });
    };

    let mut previous: Option<String> = None;
    let mut followed = false;
    for key in turn_keys {
        let Some(position) = locations.get_position(key) else {
            continue;
        };
        if previous
            .as_ref()
            .is_some_and(|previous| position.previous.as_ref() != Some(previous))
        {
            flush(true, &mut pending, &mut groups, &mut roots);
        }
        previous = Some(key.clone());
        followed = position.next.is_some();
        let Some(node) = nodes.get(key) else { continue };
        if is_at_or_outside(node.group_tree, ChatGroupTree::Process) {
            flush(true, &mut pending, &mut groups, &mut roots);
            emit(
                key,
                RenderEntry::Node {
                    key: key.clone(),
                    group_part: None,
                },
                &mut roots,
            );
        } else if node.kind() == "assistant-step" {
            if reasoning(node) {
                pending.push(NodeReference {
                    key: key.clone(),
                    group_part: Some("reasoning".into()),
                });
            }
            if reply(node) {
                flush(true, &mut pending, &mut groups, &mut roots);
                emit(
                    key,
                    RenderEntry::Node {
                        key: key.clone(),
                        group_part: Some("response".into()),
                    },
                    &mut roots,
                );
            }
        } else {
            pending.push(NodeReference {
                key: key.clone(),
                group_part: None,
            });
        }
    }
    flush(followed, &mut pending, &mut groups, &mut roots);
    (groups, roots)
}

/// Complete root entry stream for the ordered flow.
pub fn flow_entries(
    order: &[String],
    locations: &ChatLocationNodeIndex,
    groups_by_turn: &BTreeMap<u32, BTreeMap<String, Vec<RenderEntry>>>,
) -> Vec<RenderEntry> {
    let mut entries = Vec::new();
    for key in order {
        let turn = locations.get_position(key).and_then(|p| p.turn);
        if let Some(turn) = turn
            && let Some(roots) = groups_by_turn.get(&turn).and_then(|turn| turn.get(key))
        {
            entries.extend(roots.iter().cloned());
            continue;
        }
        entries.push(RenderEntry::Node {
            key: key.clone(),
            group_part: None,
        });
    }
    entries
}

/// Incremental keyed Chat projection. `upsert` preserves node identity for
/// unchanged keys and recomputes only derived indexes; rows can therefore keep
/// stable GPUI identities during streaming frames.
#[derive(Clone, Debug, Default)]
pub struct ChatProjection {
    pub nodes: BTreeMap<String, ChatNode>,
    pub order: Vec<String>,
    pub entries: Vec<RenderEntry>,
    pub groups: BTreeMap<String, GroupSnapshot>,
    pub locations: ChatLocationNodeIndex,
    pub navigation: Vec<TurnNavigationItem>,
    pub timeline: ConversationTimelineSnapshot,
    pub process: BTreeMap<u32, ChatTurnProcessPresentation>,
    latest_exchange_start: Option<u32>,
}

impl ChatProjection {
    pub fn replace(&mut self, nodes: Vec<ChatNode>, timeline: ConversationTimelineSnapshot) {
        self.nodes.clear();
        for node in decorate_direct_messages(&nodes) {
            self.nodes.insert(node.key.clone(), node);
        }
        self.timeline = timeline;
        self.rebuild();
    }

    /// Apply content/structure upserts. Deletion is deliberately explicit through
    /// `replace` because history windows replace rather than tombstone nodes.
    pub fn upsert(&mut self, upserts: Vec<ChatNode>, timeline: ConversationTimelineSnapshot) {
        for node in decorate_direct_messages(&upserts) {
            self.nodes.insert(node.key.clone(), node);
        }
        self.timeline = timeline;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let all: Vec<ChatNode> = self.nodes.values().cloned().collect();
        let ordered_nodes = ordered_visible_chat_nodes(&all);
        self.order = ordered_nodes.iter().map(|node| node.key.clone()).collect();
        self.locations = ChatLocationNodeIndex::rebuild(&self.order, &self.nodes);
        self.navigation = self
            .timeline
            .turn_order
            .iter()
            .filter_map(|turn| turn_navigation_item(*turn, &self.locations, &self.nodes))
            .collect();
        self.latest_exchange_start = self.latest_exchange_start();
        self.rebuild_process_presentations();
        self.rebuild_groups();
    }

    fn latest_exchange_start(&self) -> Option<u32> {
        let mut latest_opening = None;
        for node in self.nodes.values() {
            if is_at_or_outside(node.group_tree, ChatGroupTree::Exchange)
                && let Some(turn) = turn_of(node)
            {
                latest_opening = Some(latest_opening.map_or(turn, |old: u32| old.max(turn)));
            }
        }
        latest_opening.or_else(|| self.timeline.turn_order.first().copied())
    }

    /// Whether the visible node belongs to the latest loaded exchange.
    pub fn in_latest_exchange(&self, key: &str) -> bool {
        let Some(node) = self.nodes.get(key) else {
            return false;
        };
        let Some(turn) = turn_of(node) else {
            return false;
        };
        is_visible_chat_node(node)
            && self
                .latest_exchange_start
                .is_some_and(|start| turn >= start)
    }

    fn rebuild_process_presentations(&mut self) {
        self.process.clear();
        let mut specs = BTreeMap::<u32, TurnProcessSpec>::new();
        for node in self.nodes.values() {
            if let ChatNodeData::TurnProcess(spec) = &node.data {
                specs.insert(spec.turn, spec.clone());
            }
        }
        for (turn, spec) in specs {
            let keys = self.locations.get_turn(turn);
            let nodes: Vec<&ChatNode> = keys.iter().filter_map(|key| self.nodes.get(key)).collect();
            let has_external_process = nodes.iter().any(|node| {
                !is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
                    && node.key != format!("turn-process:{turn}")
            });
            let has_non_reply_process = nodes.iter().any(|node| match &node.data {
                ChatNodeData::AssistantStep(data) => data.blocks.iter().any(|block| {
                    matches!(block, crate::chat::model::AssistantBlock::Reasoning { .. })
                }),
                _ => !is_at_or_outside(node.group_tree, ChatGroupTree::Turn),
            });
            let has_interleaved_input = nodes.iter().any(|node| {
                is_at_or_outside(node.group_tree, ChatGroupTree::Input)
                    && node.anchor_seq > spec.process_start_seq
            });
            let context = self.timeline.turns.get(&turn);
            self.process.insert(
                turn,
                ChatTurnProcessPresentation {
                    turn,
                    spec,
                    turn_started: context.and_then(|t| t.start_seq).is_some(),
                    turn_closed: context.is_some_and(|t| t.status == TurnStatus::Closed),
                    turn_status: context.map(|t| t.status),
                    end_reason: context.and_then(|t| t.end_reason),
                    start_time_ms: context.and_then(|t| t.start_time_ms),
                    end_time_ms: context.and_then(|t| t.end_time_ms),
                    has_external_process,
                    has_non_reply_process,
                    has_interleaved_input,
                },
            );
        }
    }

    fn rebuild_groups(&mut self) {
        self.groups.clear();
        let mut by_turn = BTreeMap::<u32, BTreeMap<String, Vec<RenderEntry>>>::new();
        let mut turns: HashSet<u32> = self
            .locations
            .positions
            .values()
            .filter_map(|position| position.turn)
            .collect();
        turns.extend(self.timeline.turn_order.iter().copied());
        for turn in turns {
            let keys = self.locations.get_turn(turn).to_vec();
            if keys.is_empty() {
                continue;
            }
            let closed = self
                .timeline
                .turns
                .get(&turn)
                .is_some_and(|t| t.status == TurnStatus::Closed);
            let (groups, roots) =
                build_turn_groups(turn, closed, &keys, &self.nodes, &self.locations);
            for group in groups {
                self.groups.insert(group.key.clone(), group);
            }
            by_turn.insert(turn, roots);
        }
        self.entries = flow_entries(&self.order, &self.locations, &by_turn);
    }

    /// Per-turn assistant latency readings in step order.
    pub fn step_readings(&self, turn: u32) -> Vec<StepReading> {
        self.nodes
            .values()
            .filter_map(|node| match &node.data {
                ChatNodeData::AssistantStep(data) if data.turn == turn => data.final_node.as_ref(),
                _ => None,
            })
            .map(assistant_step_reading)
            .collect()
    }

    /// Turns whose end reason keeps process disclosure open regardless of preference.
    pub fn turn_always_open(&self, turn: u32) -> bool {
        self.timeline.turns.get(&turn).is_some_and(|context| {
            context.status == TurnStatus::Open
                || matches!(
                    context.end_reason,
                    Some(
                        TurnEndReason::Aborted | TurnEndReason::Interrupted | TurnEndReason::Error
                    )
                )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::model::*;
    use serde_json::json;

    fn turn_context(turn: u32, status: TurnStatus) -> TurnContext {
        TurnContext {
            turn,
            status,
            start_seq: Some(turn as u64 * 100),
            start_time_ms: None,
            end_time_ms: None,
            end_reason: None,
        }
    }

    fn node(key: &str, seq: u64, turn: u32, data: ChatNodeData) -> ChatNode {
        ChatNode {
            key: key.into(),
            anchor_seq: seq,
            location: ConversationLocation::Turn {
                turn: turn_context(turn, TurnStatus::Open),
            },
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data,
        }
    }

    #[test]
    fn process_activity_ranks_distinct_calls_and_extracts_live_detail() {
        let call = ToolCallBlock::Start(StartedToolCall {
            head: ToolCallHead {
                call_id: "a".into(),
                parent_call_id: None,
                name: "bash".into(),
                turn: 1,
                step: 1,
                time: 0,
                sub_calls: vec![],
                args: ToolArgs::sealed(r#"{"command":"cargo test --workspace"}"#),
            },
            args_raw: r#"{"command":"cargo test --workspace"}"#.into(),
        });
        let row = node(
            "tool",
            2,
            1,
            ChatNodeData::ToolCall(ToolChatData { root: call }),
        );
        let rows = [&row];
        let summary = process_activity(&rows);
        assert_eq!(summary.running, Some(ProcessActivity::Commands));
        assert_eq!(summary.running_detail, "cargo test --workspace");
        assert_eq!(summary.counts[0].count, 1);
    }

    #[test]
    fn skill_names_attach_to_messages_before_the_next_boundary() {
        let mut user_data = UserMessageNode {
            message_id: Some("m".into()),
            seq: 1,
            time: 0,
            content: vec![ContentBlock::text("/review do it")],
            source: json!({"kind":"user"}),
            reference_labels: None,
            skill_names: None,
        };
        user_data.content[0] = ContentBlock::text("/review do it");
        let user = node("user", 1, 1, ChatNodeData::User(user_data));
        let context = node(
            "skill",
            2,
            1,
            ChatNodeData::Context(ContextMessageNode {
                seq: 2,
                time: 0,
                content: vec![],
                source: json!({"kind":"skill-invocation","name":"review"}),
                producer: ContextProducerView {
                    role: "inject".into(),
                    producer: "review".into(),
                },
                form: None,
            }),
        );
        let assistant = node(
            "assistant",
            3,
            1,
            ChatNodeData::AssistantStep(AssistantChatData {
                status: AssistantStatus::Running,
                turn: 1,
                step: 1,
                blocks: vec![],
                time: 0,
                usage: None,
                final_node: None,
            }),
        );
        let decorated = decorate_direct_messages(&[user, context, assistant]);
        let ChatNodeData::User(data) = &decorated[0].data else {
            panic!()
        };
        assert_eq!(
            data.skill_names.as_deref(),
            Some(&["review".to_string()][..])
        );
    }

    #[test]
    fn process_presentation_projects_current_turn_status_reason_and_times() {
        let process = node(
            "turn-process:1",
            10,
            1,
            ChatNodeData::TurnProcess(TurnProcessChatData {
                turn: 1,
                control_anchor_seq: 10,
                process_start_seq: 10,
                answer_anchor_seq: Some(20),
                answer_step: Some(1),
                inline_reasoning: true,
                message_count: 1,
                tool_call_count: 1,
                subagent_count: 0,
                turn_status: None,
                end_reason: None,
                start_time_ms: None,
                end_time_ms: None,
            }),
        );
        let mut closed = turn_context(1, TurnStatus::Closed);
        closed.end_reason = Some(TurnEndReason::Completed);
        closed.start_time_ms = Some(1_000);
        closed.end_time_ms = Some(49_000);
        let mut projection = ChatProjection::default();
        projection.replace(
            vec![process],
            ConversationTimelineSnapshot {
                turn_order: vec![1],
                turns: BTreeMap::from([(1, closed)]),
            },
        );
        let presentation = projection.process.get(&1).expect("process presentation");
        assert_eq!(presentation.turn_status, Some(TurnStatus::Closed));
        assert_eq!(presentation.end_reason, Some(TurnEndReason::Completed));
        assert_eq!(presentation.start_time_ms, Some(1_000));
        assert_eq!(presentation.end_time_ms, Some(49_000));
    }

    #[test]
    fn navigation_uses_bounded_prompt_and_response_previews() {
        let long_user = "word ".repeat(100);
        let user = node(
            "u",
            1,
            1,
            ChatNodeData::User(UserMessageNode {
                message_id: None,
                seq: 1,
                time: 0,
                content: vec![ContentBlock::text(long_user)],
                source: json!({}),
                reference_labels: None,
                skill_names: None,
            }),
        );
        let mut projection = ChatProjection::default();
        projection.replace(
            vec![user],
            ConversationTimelineSnapshot {
                turn_order: vec![1],
                turns: BTreeMap::from([(1, turn_context(1, TurnStatus::Open))]),
            },
        );
        assert_eq!(projection.navigation.len(), 1);
        assert!(projection.navigation[0].prompt.ends_with('…'));
        assert!(projection.navigation[0].prompt.chars().count() <= PROMPT_PREVIEW_LIMIT);
    }
}
