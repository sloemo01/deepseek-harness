//! Trajectory list fold: expand assistant blocks, attach usage to Message,
//! own-duration times, in-flight partial/runningCalls, and group descriptions.
//! Behavior-faithful port of `packages/client/ui-trajectory/src/client/layout.ts`.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::Value as JsonValue;
use indexmap::IndexMap;

use super::copy_codes::COMPACTION_INTERRUPTED_ERROR;
use super::event_projection::AssistantBlock;
use super::facade::{
    AssistantMessageNode, AssistantTiming, ConversationNode, InputNode, InputNodeKind,
    PartialAssistant, RequestPromptChange, RequestPromptChangeKind, RequestPurpose, RequestStatus,
    RunningToolCallPhase, SubCall, ToolResultNode, TrajectoryLayoutInput,
};
use super::locales::Translator;
use super::model::{TrajectoryGroupModel, TrajectoryTurnModel};
use super::types::{
    AssistantMetricDetail, TrajectoryCellKind, TrajectoryCellProps, TrajectorySourceBlock,
    format_elapsed_seconds,
};

/// Cell plus absolute ms for group wall-span descriptions.
struct LaidCell {
    cell: TrajectoryCellProps,
    abs_time: Option<f64>,
    tool_name: Option<String>,
    call_id: Option<String>,
    sub_calls: Vec<SubCall>,
}

struct LaidGroup {
    title: String,
    laid: Vec<LaidCell>,
}

#[derive(Default)]
struct TurnBucket {
    groups: Vec<LaidGroup>,
}

enum OrderedLayoutEntry {
    Node {
        seq: u64,
        node_index: usize,
    },
    Compaction {
        seq: u64,
        request_index: usize,
    },
    System {
        seq: u64,
        request_index: Option<usize>,
        system_prompt_index: Option<usize>,
        change: RequestPromptChange,
    },
    Request {
        seq: u64,
        request_index: usize,
    },
}

impl OrderedLayoutEntry {
    fn order(&self) -> f64 {
        match self {
            OrderedLayoutEntry::System { change, .. }
                if change.kind == RequestPromptChangeKind::Initial =>
            {
                f64::NEG_INFINITY
            }
            _ => self.seq() as f64,
        }
    }

    fn seq(&self) -> u64 {
        match self {
            OrderedLayoutEntry::Node { seq, .. }
            | OrderedLayoutEntry::Compaction { seq, .. }
            | OrderedLayoutEntry::System { seq, .. }
            | OrderedLayoutEntry::Request { seq, .. } => *seq,
        }
    }
}

fn json_type(block: &JsonValue) -> &str {
    block.get("type").and_then(JsonValue::as_str).unwrap_or("")
}

fn json_text(block: &JsonValue) -> Option<&str> {
    block.get("text").and_then(JsonValue::as_str)
}

fn image_block_count(content: &[JsonValue]) -> usize {
    content
        .iter()
        .filter(|block| json_type(block) == "image")
        .count()
}

fn file_block_count(content: &[JsonValue]) -> usize {
    content
        .iter()
        .filter(|block| json_type(block) == "file")
        .count()
}

fn stringify_source_value(value: &JsonValue) -> String {
    dsh_prelude::serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// One source content block preserved in model order for the details panel.
fn source_block(value: &JsonValue) -> TrajectorySourceBlock {
    if !value.is_object() {
        return TrajectorySourceBlock {
            block_type: "unknown".to_string(),
            content: stringify_source_value(value),
            attachment: None,
            file: None,
            call_id: None,
            tool_name: None,
        };
    }
    let type_attr = json_type(value);
    let block_type = if type_attr.is_empty() {
        "unknown"
    } else {
        type_attr
    };
    if let Some(text) = json_text(value) {
        return TrajectorySourceBlock {
            block_type: if block_type == "reasoning" {
                "thinking"
            } else {
                block_type
            }
            .to_string(),
            content: text.to_string(),
            attachment: None,
            file: None,
            call_id: None,
            tool_name: None,
        };
    }
    let attachment = value.get("attachment");
    let has_attachment_id = attachment
        .and_then(|attachment| attachment.get("attachmentId"))
        .and_then(JsonValue::as_str)
        .is_some();
    if (block_type == "image" || block_type == "file") && has_attachment_id {
        // Session-log content is validated into core ContentBlocks by the
        // Conversation node assembly; the `attachmentId` guard only keeps
        // wire-shaped 'other' blocks with an unrelated `attachment` member
        // out.
        return TrajectorySourceBlock {
            block_type: block_type.to_string(),
            content: stringify_source_value(value),
            attachment: if block_type == "image" {
                attachment.cloned()
            } else {
                None
            },
            file: if block_type == "file" {
                attachment.cloned()
            } else {
                None
            },
            call_id: None,
            tool_name: None,
        };
    }
    TrajectorySourceBlock {
        block_type: block_type.to_string(),
        content: stringify_source_value(value),
        attachment: None,
        file: None,
        call_id: None,
        tool_name: None,
    }
}

fn assistant_source_block(block: &AssistantBlock) -> TrajectorySourceBlock {
    match block {
        AssistantBlock::Text { text } => TrajectorySourceBlock {
            block_type: "text".to_string(),
            content: text.clone(),
            attachment: None,
            file: None,
            call_id: None,
            tool_name: None,
        },
        AssistantBlock::Reasoning { text } => TrajectorySourceBlock {
            block_type: "thinking".to_string(),
            content: text.clone(),
            attachment: None,
            file: None,
            call_id: None,
            tool_name: None,
        },
        AssistantBlock::ToolCall {
            call_id,
            name,
            args_raw,
        } => TrajectorySourceBlock {
            block_type: "tool-call".to_string(),
            content: args_raw.clone(),
            attachment: None,
            file: None,
            call_id: Some(call_id.clone()),
            tool_name: Some(name.clone()),
        },
        AssistantBlock::Image { attachment } => {
            let value =
                dsh_prelude::serde_json::json!({ "type": "image", "attachment": attachment });
            source_block(&value)
        }
        AssistantBlock::Other(value) => source_block(value),
    }
}

fn detail_content(content: &[JsonValue]) -> String {
    content
        .iter()
        .filter(|block| json_type(block) == "text" && json_text(block).is_some())
        .filter_map(|block| json_text(block))
        .collect::<Vec<_>>()
        .join("\n")
}

fn detail_reasoning(content: &[JsonValue]) -> String {
    content
        .iter()
        .filter(|block| json_type(block) == "reasoning" && json_text(block).is_some())
        .filter_map(|block| json_text(block))
        .collect::<Vec<_>>()
        .join("\n")
}

fn preview_content(content: &[JsonValue]) -> Option<String> {
    for block in content {
        if json_type(block) == "text" {
            if let Some(text) = json_text(block) {
                return Some(text.to_string());
            }
        }
    }
    None
}

/// Epoch-ms usable as an absolute time, else `None`.
fn finite_time(time: Option<f64>) -> Option<f64> {
    time.filter(|time| time.is_finite())
}

/// Own-duration seconds from two epoch-ms stamps; `None` when either is
/// unusable.
fn duration_seconds(later: f64, earlier: Option<f64>) -> Option<f64> {
    let earlier = earlier?;
    if !later.is_finite() || !earlier.is_finite() {
        return None;
    }
    Some(((later - earlier) / 1_000.0).max(0.0))
}

fn summarize_call(name: &str, args_raw: &str) -> (String, Option<String>, Option<String>) {
    (
        name.to_string(),
        if args_raw.is_empty() {
            None
        } else {
            Some(args_raw.to_string())
        },
        Some(name.to_string()),
    )
}

/// (result, result_preview_markdown) exactly as the TypeScript partial
/// object: at most one of the two is non-empty by construction.
fn summarize_result(node: &ToolResultNode, t: &Translator) -> (Option<String>, Option<String>) {
    for block in &node.content {
        if json_type(block) == "text" {
            if let Some(text) = json_text(block) {
                if !text.is_empty() {
                    return (Some(String::new()), Some(text.to_string()));
                }
            }
        }
    }
    if node.is_error {
        return (
            Some(
                node.error
                    .as_ref()
                    .map(|error| error.code.clone())
                    .unwrap_or_else(|| "error".to_string()),
            ),
            None,
        );
    }
    let images = image_block_count(&node.content);
    if images > 0 {
        return (
            Some(t.t("layout.imageCount", &[("count", &images.to_string())])),
            None,
        );
    }
    (Some(t.t("record.noOutput", &[])), None)
}

fn detail_result(node: &ToolResultNode, t: &Translator) -> String {
    let text = detail_content(&node.content);
    let has_visible_text = node.content.iter().any(|block| {
        json_type(block) == "text" && json_text(block).is_some_and(|text| !text.is_empty())
    });
    if !text.is_empty() && (!node.is_error || has_visible_text) {
        return text;
    }
    if node.is_error {
        return match &node.error {
            None => "error".to_string(),
            Some(error) => format!("{}: {}", error.name, error.code),
        };
    }
    let images = image_block_count(&node.content);
    if images > 0 {
        return t.t("layout.imageCount", &[("count", &images.to_string())]);
    }
    if node.content.is_empty()
        || node.content.iter().all(|block| {
            json_type(block) == "text" && json_text(block).is_none_or(|text| text.is_empty())
        })
    {
        return t.t("record.noOutput", &[]);
    }
    stringify_source_value(&JsonValue::Array(node.content.clone()))
}

struct InputDetail {
    text: String,
    preview_markdown: Option<String>,
    message_source: bool,
    input_detail: Option<String>,
    source_blocks: Vec<TrajectorySourceBlock>,
}

fn input_cell_detail(node: &InputNode, t: &Translator) -> InputDetail {
    let all_tool_changes = !node.content.is_empty()
        && node
            .content
            .iter()
            .all(|block| matches!(json_type(block), "tool-addition" | "tool-removal"));
    if node.kind == InputNodeKind::Context && all_tool_changes {
        let added: Vec<&str> = node
            .content
            .iter()
            .filter(|block| json_type(block) == "tool-addition")
            .filter_map(|block| block.get("toolName").and_then(JsonValue::as_str))
            .collect();
        let removed: Vec<&str> = node
            .content
            .iter()
            .filter(|block| json_type(block) == "tool-removal")
            .filter_map(|block| block.get("toolName").and_then(JsonValue::as_str))
            .collect();
        let single = if node.content.len() == 1 {
            node.content.first()
        } else {
            None
        };
        let summary = if !added.is_empty() && !removed.is_empty() {
            t.t(
                "layout.toolsChanged",
                &[
                    ("added", &added.len().to_string()),
                    ("removed", &removed.len().to_string()),
                ],
            )
        } else if !added.is_empty() {
            t.t(
                "layout.toolsAddedCount",
                &[("count", &added.len().to_string())],
            )
        } else {
            t.t(
                "layout.toolsRemovedCount",
                &[("count", &removed.len().to_string())],
            )
        };
        let text = match single {
            Some(block) => t.t(
                if json_type(block) == "tool-addition" {
                    "layout.toolAdded"
                } else {
                    "layout.toolRemoved"
                },
                &[(
                    "name",
                    block
                        .get("toolName")
                        .and_then(JsonValue::as_str)
                        .unwrap_or(""),
                )],
            ),
            None => format!("{} · {summary}", t.t("layout.toolUpdateNotice", &[])),
        };
        let input_detail = if single.is_none() {
            let mut lines: Vec<String> = Vec::new();
            if !added.is_empty() {
                lines.push(t.t("layout.toolsAdded", &[("names", &added.join(", "))]));
            }
            if !removed.is_empty() {
                lines.push(t.t("layout.toolsRemoved", &[("names", &removed.join(", "))]));
            }
            Some(lines.join("\n"))
        } else {
            None
        };
        return InputDetail {
            text,
            preview_markdown: None,
            message_source: false,
            input_detail,
            source_blocks: node
                .content
                .iter()
                .map(|block| TrajectorySourceBlock {
                    block_type: json_type(block).to_string(),
                    content: block
                        .get("toolName")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    attachment: None,
                    file: None,
                    call_id: None,
                    tool_name: None,
                })
                .collect(),
        };
    }
    let preview = preview_content(&node.content).filter(|preview| !preview.is_empty());
    let images = image_block_count(&node.content);
    let files = file_block_count(&node.content);
    let mut parts: Vec<String> = Vec::new();
    if images > 0 {
        parts.push(t.t("layout.imageCount", &[("count", &images.to_string())]));
    }
    if files > 0 {
        parts.push(t.t("layout.fileAttachments", &[("count", &files.to_string())]));
    }
    InputDetail {
        text: parts.join(" · "),
        preview_markdown: preview,
        message_source: true,
        input_detail: Some(detail_content(&node.content)),
        source_blocks: node.content.iter().map(source_block).collect(),
    }
}

fn prompt_change_label(change: &RequestPromptChange, t: &Translator) -> String {
    match change.kind {
        RequestPromptChangeKind::Initial => t.t("layout.initialSystemPrompt", &[]),
        RequestPromptChangeKind::System => t.t("layout.systemPromptUpdated", &[]),
        RequestPromptChangeKind::Tools => t.t("layout.toolsUpdated", &[]),
        RequestPromptChangeKind::SystemAndTools => t.t("layout.systemPromptAndToolsUpdated", &[]),
    }
}

fn usage_field(usage: &Option<JsonValue>, key: &str) -> Option<f64> {
    usage.as_ref()?.get(key)?.as_f64()
}

/// Copy provider usage onto a Message cell when present.
fn attach_usage(cell: &mut TrajectoryCellProps, usage: &Option<JsonValue>) {
    if usage.is_none() {
        return;
    }
    if let Some(value) = usage_field(usage, "inputTokens") {
        cell.input = Some(value);
    }
    if let Some(value) = usage_field(usage, "cacheReadTokens") {
        cell.cache_read = Some(value);
    }
    if let Some(value) = usage_field(usage, "cacheWriteTokens") {
        cell.cache_write = Some(value);
    }
    if let Some(value) = usage_field(usage, "outputTokens") {
        cell.output = Some(value);
    }
    if let Some(value) = usage_field(usage, "reasoningTokens") {
        cell.think = Some(value);
    }
}

fn summarize_assistant_activity(blocks: &[AssistantBlock], t: &Translator) -> String {
    let mut tools: IndexMap<&str, usize> = IndexMap::new();
    for block in blocks {
        if let AssistantBlock::ToolCall { name, .. } = block {
            *tools.entry(name.as_str()).or_insert(0) += 1;
        }
    }
    if !tools.is_empty() {
        return t.t("layout.toolCallOnly", &[]);
    }
    let images = blocks
        .iter()
        .filter(|block| matches!(block, AssistantBlock::Image { .. }))
        .count();
    if images > 0 {
        return t.t("layout.imageCount", &[("count", &images.to_string())]);
    }
    String::new()
}

struct ExpandOptions<'a> {
    streaming: bool,
    timing: Option<&'a AssistantTiming>,
}

fn expand_assistant(
    node: &AssistantMessageNode,
    start_index: u32,
    prev_abs_time: Option<f64>,
    results: &HashMap<String, ToolResultNode>,
    call_starts: &HashMap<String, f64>,
    running_by_id: &HashMap<String, super::facade::RunningToolCall>,
    t: &Translator,
    opts: ExpandOptions<'_>,
) -> Vec<LaidCell> {
    if opts.streaming && node.blocks.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<LaidCell> = Vec::new();
    let mut index = start_index - 1;
    let streaming = opts.streaming;
    let timing = opts.timing.or(node.timing.as_ref());
    let recorded_start = finite_time(timing.and_then(|timing| timing.step_start_time));
    let message_duration = if streaming {
        None
    } else {
        duration_seconds(node.time, recorded_start.or(prev_abs_time))
    };
    let node_abs = if streaming {
        None
    } else {
        finite_time(Some(node.time))
    };
    let message_text = node
        .blocks
        .iter()
        .filter(|block| match block {
            AssistantBlock::Text { text } => !streaming || !text.is_empty(),
            _ => false,
        })
        .filter_map(|block| match block {
            AssistantBlock::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let thinking_text = node
        .blocks
        .iter()
        .filter(|block| match block {
            AssistantBlock::Reasoning { text } => !streaming || !text.is_empty(),
            _ => false,
        })
        .filter_map(|block| match block {
            AssistantBlock::Reasoning { text } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    index += 1;
    let mut message = TrajectoryCellProps::new(
        index,
        TrajectoryCellKind::Message,
        if message_text.is_empty() && thinking_text.is_empty() {
            summarize_assistant_activity(&node.blocks, t)
        } else {
            String::new()
        },
    );
    message.record_id = Some(format!("assistant\u{0}{}\u{0}{}", node.turn, node.step));
    message.source_seq = Some(node.seq);
    if !message_text.is_empty() {
        message.preview_markdown = Some(message_text.clone());
        message.output_detail = Some(message_text.clone());
    } else if !thinking_text.is_empty() {
        message.preview_markdown = Some(thinking_text.clone());
    }
    if !thinking_text.is_empty() {
        message.thinking_detail = Some(thinking_text.clone());
    }
    message.source_blocks = Some(node.blocks.iter().map(assistant_source_block).collect());
    message.is_error = node.interrupted;
    message.time_seconds = message_duration;
    message.started_at = recorded_start;
    attach_usage(&mut message, &node.usage);
    let output_tokens = usage_field(&node.usage, "outputTokens");
    message.assistant_metrics = Some(AssistantMetricDetail {
        timing_recorded: timing.is_some(),
        step_start_time: timing.and_then(|timing| timing.step_start_time),
        first_token_time: timing.and_then(|timing| timing.first_token_time),
        completed_time: if streaming {
            None
        } else {
            finite_time(Some(node.time))
        },
        usage_provided: node.usage.is_some(),
        output_tokens,
    });
    out.push(LaidCell {
        abs_time: node_abs,
        cell: message,
        tool_name: None,
        call_id: None,
        sub_calls: Vec::new(),
    });

    for block in &node.blocks {
        let AssistantBlock::ToolCall {
            call_id,
            name,
            args_raw,
        } = block
        else {
            continue;
        };
        let result = results.get(call_id);
        let tool_duration = if streaming || result.is_none() {
            None
        } else {
            result.and_then(|result| duration_seconds(result.time, result.call_time))
        };
        let call_abs = finite_time(call_starts.get(call_id).copied());
        let (text, preview_markdown, tool_name) = summarize_call(name, args_raw);
        index += 1;
        let mut cell = TrajectoryCellProps::new(index, TrajectoryCellKind::Tool, text);
        cell.preview_markdown = preview_markdown;
        cell.tool_name = tool_name;
        cell.input_detail = Some(args_raw.clone());
        cell.call_id = Some(call_id.clone());
        if let Some(result) = result {
            let (result_text, result_preview) = summarize_result(result, t);
            cell.output_detail = Some(detail_result(result, t));
            cell.result_seq = Some(result.seq);
            cell.output_blocks = Some(result.content.iter().map(source_block).collect());
            cell.result = result_text;
            cell.result_preview_markdown = result_preview;
            cell.is_error = result.is_error;
        }
        cell.time_seconds = tool_duration;
        cell.started_at = call_abs;
        // `callById` seeds from the settled results and is then overlaid by
        // the running calls, so a running record's live subcalls win while a
        // settled result's own subcalls still surface after it completes.
        let sub_calls = running_by_id
            .get(call_id)
            .map(|call| call.sub_calls.clone())
            .or_else(|| result.map(|result| result.sub_calls.clone()))
            .unwrap_or_default();
        out.push(LaidCell {
            abs_time: call_abs,
            tool_name: Some(name.clone()),
            call_id: Some(call_id.clone()),
            sub_calls,
            cell,
        });
    }
    out
}

/// Sub-dispatch cells for one run_code parent, in start order (running =
/// null duration).
fn expand_sub_calls(subs: &[SubCall], start_index: u32, t: &Translator) -> Vec<LaidCell> {
    if subs.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<LaidCell> = Vec::new();
    let mut index = start_index;
    for sub in subs {
        if let SubCall::Running(call) = sub {
            if call.phase == RunningToolCallPhase::Preparing {
                continue;
            }
        }
        let (abs_time, tool_name, call_id, mut cell, nested) = match sub {
            SubCall::Settled(result) => {
                let (result_text, result_preview) = summarize_result(result, t);
                let (text, preview_markdown, _) = match &result.call {
                    Some(call) => summarize_call(&call.name, &call.args_raw),
                    None => (
                        result_text.clone().unwrap_or_default(),
                        result_preview.clone(),
                        None,
                    ),
                };
                index += 1;
                let mut cell = TrajectoryCellProps::new(index, TrajectoryCellKind::Subtool, text);
                cell.call_id = Some(result.call_id.clone());
                cell.preview_markdown = preview_markdown;
                if let Some(call) = &result.call {
                    cell.input_detail = Some(call.args_raw.clone());
                }
                cell.output_detail = Some(detail_result(result, t));
                cell.result_seq = Some(result.seq);
                cell.output_blocks = Some(result.content.iter().map(source_block).collect());
                cell.result = result_text;
                cell.result_preview_markdown = result_preview;
                cell.is_error = result.is_error;
                // The code-dispatch start/settle pair carries per-sub-call
                // wall time; a running or pre-pair entry shows the em dash.
                cell.time_seconds = duration_seconds(result.time, result.call_time);
                cell.started_at = finite_time(result.call_time);
                let tool_name = result
                    .call
                    .as_ref()
                    .map(|call| call.name.clone())
                    .unwrap_or_else(|| result.call_id.clone());
                (
                    finite_time(Some(result.call_time.unwrap_or(result.time))),
                    tool_name,
                    result.call_id.clone(),
                    cell,
                    result.sub_calls.clone(),
                )
            }
            SubCall::Running(call) => {
                let (text, preview_markdown, _) = summarize_call(&call.name, &call.args_raw);
                index += 1;
                let mut cell = TrajectoryCellProps::new(index, TrajectoryCellKind::Subtool, text);
                cell.call_id = Some(call.call_id.clone());
                cell.preview_markdown = preview_markdown;
                cell.input_detail = Some(call.args_raw.clone());
                cell.time_seconds = None;
                cell.started_at = finite_time(Some(call.time));
                (
                    finite_time(Some(call.time)),
                    call.name.clone(),
                    call.call_id.clone(),
                    cell,
                    call.sub_calls.clone(),
                )
            }
        };
        let _ = &mut cell;
        out.push(LaidCell {
            abs_time,
            tool_name: Some(tool_name),
            call_id: Some(call_id),
            sub_calls: nested.clone(),
            cell,
        });
        for child in expand_sub_calls(&nested, index, t) {
            index = child.cell.index;
            out.push(child);
        }
    }
    out
}

/// Interleave each tool cell's nested child calls right after it, reindexing
/// followers.
fn with_sub_calls(laid_list: Vec<LaidCell>, t: &Translator) -> Vec<LaidCell> {
    if !laid_list.iter().any(|laid| !laid.sub_calls.is_empty()) {
        return laid_list;
    }
    let mut out: Vec<LaidCell> = Vec::new();
    let mut index = laid_list
        .first()
        .map(|laid| laid.cell.index - 1)
        .unwrap_or(0);
    for laid in laid_list {
        index += 1;
        let mut cell = laid.cell.clone();
        cell.index = index;
        let sub_calls = laid.sub_calls.clone();
        out.push(LaidCell { cell, ..laid });
        for sub in expand_sub_calls(&sub_calls, index, t) {
            index = sub.cell.index;
            out.push(sub);
        }
    }
    out
}

struct Placement {
    turn: u32,
    step: Option<u32>,
}

fn input_placement(
    following_assistant: Option<&AssistantMessageNode>,
    partial: Option<&PartialAssistant>,
    location: Option<super::facade::ConversationLocation>,
    fallback_turn: u32,
) -> Placement {
    if let Some(location) = location {
        if let Some(step) = location.step {
            return Placement {
                turn: location.turn,
                step: Some(step),
            };
        }
    }
    let located_turn = location
        .filter(|location| location.step.is_none())
        .map(|location| location.turn);
    if let Some(assistant) = following_assistant {
        if located_turn.is_none() || located_turn == Some(assistant.turn) {
            return Placement {
                turn: assistant.turn,
                step: if assistant.step > 0 {
                    Some(assistant.step)
                } else {
                    None
                },
            };
        }
    }
    if let Some(partial) = partial {
        if located_turn.is_none() || located_turn == Some(partial.turn) {
            return Placement {
                turn: partial.turn,
                step: if partial.step > 0 {
                    Some(partial.step)
                } else {
                    None
                },
            };
        }
    }
    if let Some(turn) = located_turn {
        return Placement { turn, step: None };
    }
    Placement {
        turn: fallback_turn,
        step: None,
    }
}

fn index_following_assistants(nodes: &[ConversationNode]) -> Vec<Option<usize>> {
    let mut following = vec![None; nodes.len()];
    let mut assistant: Option<usize> = None;
    for index in (0..nodes.len()).rev() {
        following[index] = assistant;
        if matches!(nodes[index], ConversationNode::Assistant(_)) {
            assistant = Some(index);
        }
    }
    following
}

fn enclosing_prompt_turn(
    nodes: &[ConversationNode],
    seq: u64,
    partial: Option<&PartialAssistant>,
) -> u32 {
    for node in nodes {
        if node.seq() > seq {
            if let ConversationNode::Assistant(assistant) = node {
                if assistant.step > 0 {
                    return assistant.turn;
                }
            }
        }
    }
    partial.map(|partial| partial.turn).unwrap_or(1)
}

/// Earliest raw turn represented by the selected trajectory branch.
fn first_visible_turn(nodes: &[ConversationNode], partial: Option<&PartialAssistant>) -> u32 {
    let mut turns: Vec<u32> = nodes
        .iter()
        .filter_map(|node| match node {
            ConversationNode::Assistant(assistant) if assistant.turn > 0 => Some(assistant.turn),
            _ => None,
        })
        .collect();
    if let Some(partial) = partial {
        if partial.turn > 0 {
            turns.push(partial.turn);
        }
    }
    turns.into_iter().min().unwrap_or(1)
}

/// Wall-span duration + tool histogram, e.g. `1.5 s bash×6`.
fn group_description(laid: &[LaidCell], t: &Translator) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    // Tool rows contribute start (abs_time) and end (start + own duration) so
    // a single Tool cell still spans call→result for the group wall clock.
    let mut times: Vec<f64> = Vec::new();
    for laid_cell in laid {
        let Some(abs_time) = laid_cell.abs_time else {
            continue;
        };
        if !abs_time.is_finite() {
            continue;
        }
        times.push(abs_time);
        if laid_cell.cell.kind == TrajectoryCellKind::Tool {
            if let Some(seconds) = laid_cell.cell.time_seconds {
                if seconds.is_finite() {
                    times.push(abs_time + seconds * 1_000.0);
                }
            }
        }
    }
    if times.len() >= 2 {
        let min = times.iter().copied().fold(f64::INFINITY, f64::min);
        let max = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = format_elapsed_seconds(Some((max - min) / 1_000.0), t);
        parts.push(span);
    } else if times.len() == 1 {
        let own = laid
            .iter()
            .find(|laid_cell| laid_cell.abs_time == Some(times[0]))
            .and_then(|laid_cell| laid_cell.cell.time_seconds);
        if let Some(own) = own {
            if own.is_finite() {
                parts.push(format_elapsed_seconds(Some(own), t));
            }
        }
    }
    let mut tools: IndexMap<&str, usize> = IndexMap::new();
    for laid_cell in laid {
        let Some(tool_name) = &laid_cell.tool_name else {
            continue;
        };
        if laid_cell.cell.kind != TrajectoryCellKind::Tool {
            continue;
        }
        *tools.entry(tool_name.as_str()).or_insert(0) += 1;
    }
    for (name, count) in tools {
        parts.push(if count > 1 {
            format!("{name}×{count}")
        } else {
            name.to_string()
        });
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

fn to_turn_model(turn: Option<u32>, entry: TurnBucket, t: &Translator) -> TrajectoryTurnModel {
    TrajectoryTurnModel {
        turn,
        groups: entry
            .groups
            .into_iter()
            .map(|group| {
                let description = group_description(&group.laid, t);
                TrajectoryGroupModel {
                    title: group.title,
                    description,
                    cells: group.laid.into_iter().map(|laid| laid.cell).collect(),
                }
            })
            .collect(),
    }
}

/// Chronological section position from the fold's monotonically assigned cell
/// indexes.
fn first_cell_index(turn: &TrajectoryTurnModel) -> u32 {
    turn.groups
        .iter()
        .flat_map(|group| group.cells.iter().map(|cell| cell.index))
        .min()
        .unwrap_or(u32::MAX)
}

struct FoldState<'a> {
    turns: IndexMap<u32, TurnBucket>,
    t: &'a Translator,
}

impl FoldState<'_> {
    fn bucket(&mut self, turn: u32) -> &mut TurnBucket {
        self.turns.entry(turn).or_default()
    }

    fn push_message(&mut self, turn: u32, laid: LaidCell) {
        let title = self.t.t("group.message", &[]);
        let bucket = self.bucket(turn);
        if let Some(last) = bucket.groups.last_mut() {
            if last.title == title {
                last.laid.push(laid);
                return;
            }
        }
        bucket.groups.push(LaidGroup {
            title,
            laid: vec![laid],
        });
    }

    fn push_step(&mut self, turn: u32, step: u32, laid: Vec<LaidCell>) {
        if laid.is_empty() {
            return;
        }
        let title = self.t.t("group.step", &[("step", &step.to_string())]);
        let bucket = self.bucket(turn);
        if let Some(existing) = bucket.groups.iter_mut().find(|group| group.title == title) {
            existing.laid.extend(laid);
            return;
        }
        bucket.groups.push(LaidGroup { title, laid });
    }

    fn push_step_input(&mut self, turn: u32, step: u32, laid: Vec<LaidCell>) {
        if laid.is_empty() {
            return;
        }
        let title = self.t.t("group.step", &[("step", &step.to_string())]);
        let bucket = self.bucket(turn);
        match bucket.groups.iter_mut().find(|group| group.title == title) {
            None => bucket.groups.push(LaidGroup { title, laid }),
            Some(existing) => {
                let request = existing
                    .laid
                    .iter()
                    .position(|entry| entry.cell.request_only);
                match request {
                    None => existing.laid.extend(laid),
                    Some(position) => {
                        for (offset, cell) in laid.into_iter().enumerate() {
                            existing.laid.insert(position + offset, cell);
                        }
                    }
                }
            }
        }
    }
}

/// Fold a snapshot into turn → Message/Step groups with expanded cells.
/// Inputs admitted to the same Step retain log order before its response.
pub fn derive_trajectory_layout(
    input: &TrajectoryLayoutInput,
    t: &Translator,
) -> Vec<TrajectoryTurnModel> {
    let nodes = &input.nodes;
    let partial = input.partial.as_ref();
    let running_calls = &input.running_calls;
    let requests = &input.requests;

    let mut result_by_call: HashMap<String, ToolResultNode> = HashMap::new();
    for node in nodes {
        if let ConversationNode::ToolResult(result) = node {
            result_by_call.insert(result.call_id.clone(), result.clone());
        }
    }
    let mut running_by_id: HashMap<String, super::facade::RunningToolCall> = HashMap::new();
    for call in running_calls {
        running_by_id.insert(call.call_id.clone(), call.clone());
    }
    let mut emitted_call_ids: HashSet<String> = HashSet::new();
    for node in nodes {
        if let ConversationNode::Assistant(assistant) = node {
            for block in &assistant.blocks {
                if let AssistantBlock::ToolCall { call_id, .. } = block {
                    emitted_call_ids.insert(call_id.clone());
                }
            }
        }
    }
    let following_assistants = index_following_assistants(nodes);
    let mut call_start_by_id: HashMap<String, f64> = HashMap::new();
    for result in result_by_call.values() {
        if let Some(started_at) = finite_time(result.call_time) {
            call_start_by_id.insert(result.call_id.clone(), started_at);
        }
    }
    for call in running_calls {
        if call.phase == RunningToolCallPhase::Preparing {
            continue;
        }
        if let Some(started_at) = finite_time(Some(call.time)) {
            call_start_by_id.insert(call.call_id.clone(), started_at);
        }
    }

    let mut state = FoldState {
        turns: IndexMap::new(),
        t,
    };
    let mut standalone_compactions: Vec<TurnBucket> = Vec::new();
    let mut index: u32 = 0;
    let mut prev_abs_time: Option<f64> = None;
    let mut last_assistant_turn: Option<u32> = None;

    let mut represented_requests: HashSet<String> = HashSet::new();
    for node in nodes {
        if let ConversationNode::Assistant(assistant) = node {
            if assistant.step > 0 {
                represented_requests.insert(format!("{}\u{0}{}", assistant.turn, assistant.step));
            }
        }
    }
    if let Some(partial) = partial {
        if partial.step > 0 {
            represented_requests.insert(format!("{}\u{0}{}", partial.turn, partial.step));
        }
    }
    for call in running_calls {
        if call.step > 0 {
            represented_requests.insert(format!("{}\u{0}{}", call.turn, call.step));
        }
    }

    let mut entries: Vec<OrderedLayoutEntry> = Vec::new();
    for (prompt_index, prompt) in input.system_prompts.iter().enumerate() {
        entries.push(OrderedLayoutEntry::System {
            seq: prompt.seq,
            request_index: None,
            system_prompt_index: Some(prompt_index),
            change: RequestPromptChange {
                seq: prompt.seq,
                time: prompt.time,
                kind: if prompt.update {
                    RequestPromptChangeKind::System
                } else {
                    RequestPromptChangeKind::Initial
                },
                previous: None,
            },
        });
    }
    for (node_index, node) in nodes.iter().enumerate() {
        entries.push(OrderedLayoutEntry::Node {
            seq: node.seq(),
            node_index,
        });
    }
    for (request_index, request) in requests.iter().enumerate() {
        if request.purpose == RequestPurpose::Compaction {
            entries.push(OrderedLayoutEntry::Compaction {
                seq: request.start_seq,
                request_index,
            });
        }
    }
    for (request_index, request) in requests.iter().enumerate() {
        if request.purpose != RequestPurpose::Assistant
            || request.prompt_change.is_none()
            || request.prompt.is_none()
        {
            continue;
        }
        if let Some(change) = &request.prompt_change {
            entries.push(OrderedLayoutEntry::System {
                seq: change.seq,
                request_index: Some(request_index),
                system_prompt_index: None,
                change: change.clone(),
            });
        }
    }
    for (request_index, request) in requests.iter().enumerate() {
        if request.purpose != RequestPurpose::Assistant {
            continue;
        }
        let key = format!("{}\u{0}{}", request.turn.unwrap_or(0), request.step);
        if !represented_requests.contains(&key) {
            entries.push(OrderedLayoutEntry::Request {
                seq: request.start_seq,
                request_index,
            });
        }
    }
    entries.sort_by(|left, right| {
        left.order()
            .partial_cmp(&right.order())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    for entry in &entries {
        match entry {
            OrderedLayoutEntry::Request { request_index, .. } => {
                let request = &requests[*request_index];
                index += 1;
                let mut cell =
                    TrajectoryCellProps::new(index, TrajectoryCellKind::Message, String::new());
                cell.source_seq = Some(request.start_seq);
                cell.request_only = true;
                cell.time_seconds = request
                    .completed_at
                    .and_then(|completed| duration_seconds(completed, Some(request.started_at)));
                cell.started_at = finite_time(Some(request.started_at));
                cell.is_error = request.status == RequestStatus::Error;
                let laid = LaidCell {
                    abs_time: finite_time(Some(request.started_at)),
                    cell,
                    tool_name: None,
                    call_id: None,
                    sub_calls: Vec::new(),
                };
                state.push_step(request.turn.unwrap_or(0), request.step, vec![laid]);
                prev_abs_time = finite_time(request.completed_at)
                    .or(finite_time(Some(request.started_at)))
                    .or(prev_abs_time);
            }
            OrderedLayoutEntry::System {
                request_index,
                system_prompt_index,
                change,
                ..
            } => {
                let request = request_index.map(|index| &requests[index]);
                index += 1;
                let mut cell = TrajectoryCellProps::new(
                    index,
                    TrajectoryCellKind::System,
                    prompt_change_label(change, t),
                );
                cell.source_seq = Some(change.seq);
                if let Some(request) = request {
                    if let Some(prompt) = &request.prompt {
                        cell.prompt_detail = Some(prompt.clone());
                    }
                }
                if let Some(prompt_index) = system_prompt_index {
                    cell.system_prompt_detail =
                        Some(input.system_prompts[*prompt_index].text.clone());
                }
                if let Some(previous) = &change.previous {
                    cell.previous_prompt_detail = Some(previous.clone());
                }
                cell.time_seconds = Some(0.0);
                cell.started_at = finite_time(Some(change.time));
                let laid = LaidCell {
                    abs_time: finite_time(Some(change.time)),
                    cell,
                    tool_name: None,
                    call_id: None,
                    sub_calls: Vec::new(),
                };
                if let Some(request) = request {
                    state.push_step_input(request.turn.unwrap_or(0), request.step, vec![laid]);
                } else {
                    let turn = if change.kind == RequestPromptChangeKind::Initial {
                        first_visible_turn(nodes, partial)
                    } else {
                        enclosing_prompt_turn(nodes, change.seq, partial)
                    };
                    state.push_message(turn, laid);
                }
                prev_abs_time = finite_time(Some(change.time)).or(prev_abs_time);
            }
            OrderedLayoutEntry::Compaction { request_index, .. } => {
                let request = &requests[*request_index];
                let raw_output = request.raw_output.as_ref().or(request.summary.as_ref());
                let thinking_detail = raw_output
                    .map(|blocks| detail_reasoning(blocks))
                    .unwrap_or_default();
                index += 1;
                let text = match request.status {
                    RequestStatus::Running => t.t("layout.compacting", &[]),
                    RequestStatus::Error => {
                        if request.error.as_deref() == Some(COMPACTION_INTERRUPTED_ERROR) {
                            t.t("layout.compactionInterrupted", &[])
                        } else {
                            request
                                .error
                                .clone()
                                .unwrap_or_else(|| t.t("layout.compactionFailed", &[]))
                        }
                    }
                    RequestStatus::Complete => {
                        if request.summary.is_none() {
                            t.t("layout.compacted", &[])
                        } else {
                            String::new()
                        }
                    }
                };
                let mut cell = TrajectoryCellProps::new(index, TrajectoryCellKind::Compacted, text);
                if request.status == RequestStatus::Complete {
                    if let Some(summary) = &request.summary {
                        cell.preview_markdown = preview_content(summary);
                    }
                }
                cell.source_seq = Some(request.start_seq);
                if let Some(summary) = &request.summary {
                    cell.output_detail = Some(detail_content(summary));
                    cell.output_blocks = Some(summary.iter().map(source_block).collect());
                }
                if !thinking_detail.is_empty() {
                    cell.thinking_detail = Some(thinking_detail);
                }
                if let Some(raw_output) = raw_output {
                    cell.source_blocks = Some(raw_output.iter().map(source_block).collect());
                }
                cell.is_error = request.status == RequestStatus::Error;
                cell.time_seconds = request
                    .completed_at
                    .and_then(|completed| duration_seconds(completed, Some(request.started_at)));
                cell.started_at = finite_time(Some(request.started_at));
                attach_usage(&mut cell, &request.usage);
                let group = LaidGroup {
                    title: t.t(
                        "group.compaction",
                        &[("seq", &request.start_seq.to_string())],
                    ),
                    laid: vec![LaidCell {
                        abs_time: finite_time(Some(request.started_at)),
                        cell,
                        tool_name: None,
                        call_id: None,
                        sub_calls: Vec::new(),
                    }],
                };
                match request.turn {
                    None => standalone_compactions.push(TurnBucket {
                        groups: vec![group],
                    }),
                    Some(turn) => state.bucket(turn).groups.push(group),
                }
                prev_abs_time = finite_time(request.completed_at)
                    .or(finite_time(Some(request.started_at)))
                    .or(prev_abs_time);
            }
            OrderedLayoutEntry::Node { node_index, .. } => {
                let node = &nodes[*node_index];
                let i = *node_index;
                match node {
                    ConversationNode::Input(input_node) => {
                        // Without request location, steering stays in the
                        // preceding turn; other inputs open the next.
                        let following = following_assistants[i].map(|assistant_index| match &nodes
                            [assistant_index]
                        {
                            ConversationNode::Assistant(assistant) => assistant,
                            _ => unreachable!("following index always names an assistant"),
                        });
                        let fallback = if input_node.kind == InputNodeKind::Steering {
                            last_assistant_turn.unwrap_or(1)
                        } else {
                            last_assistant_turn.unwrap_or(0) + 1
                        };
                        let placement = input_placement(
                            following,
                            partial,
                            input.event_locations.get(&input_node.seq).copied(),
                            fallback,
                        );
                        let detail = input_cell_detail(input_node, t);
                        index += 1;
                        let mut cell = TrajectoryCellProps::new(
                            index,
                            if input_node.kind == InputNodeKind::Context {
                                TrajectoryCellKind::Context
                            } else {
                                TrajectoryCellKind::User
                            },
                            detail.text,
                        );
                        cell.preview_markdown = detail.preview_markdown;
                        cell.source_seq = Some(input_node.seq);
                        if detail.message_source {
                            cell.message_source = input_node.source.clone();
                        }
                        cell.input_detail = detail.input_detail;
                        cell.source_blocks = Some(detail.source_blocks);
                        cell.time_seconds = Some(0.0);
                        cell.started_at = finite_time(Some(input_node.time));
                        cell.opens_turn = input_node.kind == InputNodeKind::User;
                        let laid = LaidCell {
                            abs_time: finite_time(Some(input_node.time)),
                            cell,
                            tool_name: None,
                            call_id: None,
                            sub_calls: Vec::new(),
                        };
                        match placement.step {
                            None => state.push_message(placement.turn, laid),
                            Some(step) => state.push_step_input(placement.turn, step, vec![laid]),
                        }
                        prev_abs_time = finite_time(Some(input_node.time)).or(prev_abs_time);
                    }
                    ConversationNode::Assistant(assistant) => {
                        let laid_list = with_sub_calls(
                            expand_assistant(
                                assistant,
                                index + 1,
                                prev_abs_time,
                                &result_by_call,
                                &call_start_by_id,
                                &running_by_id,
                                t,
                                ExpandOptions {
                                    streaming: false,
                                    timing: None,
                                },
                            ),
                            t,
                        );
                        if assistant.step > 0 {
                            state.push_step(
                                assistant.turn,
                                assistant.step,
                                laid_list.clone_for_push(),
                            );
                        } else {
                            for laid in laid_list.clone_for_push() {
                                state.push_message(assistant.turn, laid);
                            }
                        }
                        if let Some(last) = laid_list.last() {
                            index = last.cell.index;
                        }
                        prev_abs_time = finite_time(Some(assistant.time)).or(prev_abs_time);
                        last_assistant_turn = Some(assistant.turn);
                    }
                    ConversationNode::Compaction { time, .. } => {
                        // Chat owns the human-facing compaction marker. It
                        // contributes no duplicate trajectory cell, but still
                        // advances the duration cursor.
                        prev_abs_time = finite_time(Some(*time)).or(prev_abs_time);
                    }
                    ConversationNode::ToolResult(result) => {
                        if !emitted_call_ids.contains(&result.call_id) {
                            let result_preview = summarize_result(result, t);
                            index += 1;
                            let (text, preview_markdown, tool_name) = match &result.call {
                                Some(call) => summarize_call(&call.name, &call.args_raw),
                                None => (
                                    result_preview.0.clone().unwrap_or_default(),
                                    result_preview.1.clone(),
                                    None,
                                ),
                            };
                            let mut cell =
                                TrajectoryCellProps::new(index, TrajectoryCellKind::Tool, text);
                            cell.preview_markdown = preview_markdown;
                            cell.tool_name = tool_name
                                .or_else(|| result.call.as_ref().map(|call| call.name.clone()));
                            cell.source_seq = Some(result.seq);
                            if let Some(call) = &result.call {
                                cell.input_detail = Some(call.args_raw.clone());
                            }
                            cell.output_detail = Some(detail_result(result, t));
                            cell.result_seq = Some(result.seq);
                            cell.output_blocks =
                                Some(result.content.iter().map(source_block).collect());
                            cell.result = result_preview.0;
                            cell.result_preview_markdown = result_preview.1;
                            cell.call_id = Some(result.call_id.clone());
                            cell.is_error = result.is_error;
                            cell.time_seconds = duration_seconds(result.time, result.call_time);
                            cell.started_at = finite_time(result.call_time);
                            let mut laid_list = vec![LaidCell {
                                abs_time: finite_time(Some(
                                    result.call_time.unwrap_or(result.time),
                                )),
                                tool_name: result.call.as_ref().map(|call| call.name.clone()),
                                call_id: Some(result.call_id.clone()),
                                sub_calls: result.sub_calls.clone(),
                                cell,
                            }];
                            for laid in expand_sub_calls(&result.sub_calls, index, t) {
                                index = laid.cell.index;
                                laid_list.push(laid);
                            }
                            state.push_step(0, 1, laid_list);
                        }
                        prev_abs_time = finite_time(Some(result.time)).or(prev_abs_time);
                    }
                }
            }
        }
    }

    if let Some(partial) = partial {
        let fake = AssistantMessageNode {
            seq: u64::MAX,
            time: 0.0,
            turn: partial.turn,
            step: partial.step,
            blocks: partial.blocks.clone(),
            usage: None,
            timing: partial.timing,
            interrupted: false,
        };
        let laid_list = with_sub_calls(
            expand_assistant(
                &fake,
                index + 1,
                prev_abs_time,
                &result_by_call,
                &call_start_by_id,
                &running_by_id,
                t,
                ExpandOptions {
                    streaming: true,
                    timing: partial.timing.as_ref(),
                },
            ),
            t,
        );
        let laid_vec = laid_list;
        if partial.step > 0 {
            state.push_step(partial.turn, partial.step, clone_laid(&laid_vec));
        } else {
            for laid in clone_laid(&laid_vec) {
                state.push_message(partial.turn, laid);
            }
        }
        if let Some(last) = laid_vec.last() {
            index = last.cell.index;
        }
    }

    let mut seen_calls: HashSet<String> = HashSet::new();
    for entry in state.turns.values() {
        for group in &entry.groups {
            for laid in &group.laid {
                if let Some(call_id) = &laid.call_id {
                    seen_calls.insert(call_id.clone());
                }
            }
        }
    }
    for call in running_calls {
        if call.phase == RunningToolCallPhase::Preparing || seen_calls.contains(&call.call_id) {
            continue;
        }
        let (text, preview_markdown, tool_name) = summarize_call(&call.name, &call.args_raw);
        index += 1;
        let mut cell = TrajectoryCellProps::new(index, TrajectoryCellKind::Tool, text);
        cell.preview_markdown = preview_markdown;
        cell.tool_name = tool_name;
        cell.input_detail = Some(call.args_raw.clone());
        cell.call_id = Some(call.call_id.clone());
        cell.time_seconds = None;
        cell.started_at = finite_time(Some(call.time));
        let mut laid_list = vec![LaidCell {
            abs_time: None,
            tool_name: Some(call.name.clone()),
            call_id: Some(call.call_id.clone()),
            sub_calls: call.sub_calls.clone(),
            cell,
        }];
        for laid in expand_sub_calls(&call.sub_calls, index, t) {
            index = laid.cell.index;
            laid_list.push(laid);
        }
        if call.step > 0 {
            state.push_step(call.turn, call.step, laid_list);
        } else {
            for laid in laid_list {
                state.push_message(call.turn, laid);
            }
        }
    }

    // Orphan turn-0 cells (orphaned tools) fold into Turn 1.
    if let Some(prologue) = state.turns.shift_remove(&0) {
        let mut prologue_groups = prologue.groups;
        let first = state.turns.entry(1).or_default();
        prologue_groups.extend(std::mem::take(&mut first.groups));
        first.groups = prologue_groups;
    }

    // Attach call-time schemas.
    for entry in state
        .turns
        .values_mut()
        .chain(standalone_compactions.iter_mut())
    {
        for group in &mut entry.groups {
            for laid in &mut group.laid {
                if let Some(call_id) = &laid.call_id {
                    if let Some(schema) = input.call_schemas.get(call_id) {
                        laid.cell.schema_detail = Some(
                            dsh_prelude::serde_json::to_string_pretty(schema).unwrap_or_default(),
                        );
                    }
                }
            }
        }
    }

    let mut turns: Vec<TrajectoryTurnModel> = state
        .turns
        .into_iter()
        .map(|(turn, entry)| to_turn_model(Some(turn), entry, t))
        .chain(
            standalone_compactions
                .into_iter()
                .map(|entry| to_turn_model(None, entry, t)),
        )
        .collect();
    turns.sort_by_key(first_cell_index);
    turns
}

// `LaidCell` is not `Clone` because folding moves cells; the push sites that
// hand ownership to one of two branches need a duplicate only when the TS
// original reused the same array. Cell data is cheap enough to clone here.
trait CloneForPush {
    fn clone_for_push(&self) -> Vec<LaidCell>;
}

fn clone_laid(laid: &[LaidCell]) -> Vec<LaidCell> {
    laid.iter()
        .map(|laid| LaidCell {
            cell: laid.cell.clone(),
            abs_time: laid.abs_time,
            tool_name: laid.tool_name.clone(),
            call_id: laid.call_id.clone(),
            sub_calls: laid.sub_calls.clone(),
        })
        .collect()
}

impl CloneForPush for Vec<LaidCell> {
    fn clone_for_push(&self) -> Vec<LaidCell> {
        clone_laid(self)
    }
}

/// Append the changing in-flight assistant cells to a stable finalized
/// layout, sharing every unaffected turn.
pub fn append_trajectory_partial_layout(
    turns: &[TrajectoryTurnModel],
    partial: Option<&PartialAssistant>,
    last_index: u32,
    t: &Translator,
) -> Vec<TrajectoryTurnModel> {
    let Some(partial) = partial else {
        return turns.to_vec();
    };
    let input = TrajectoryLayoutInput {
        system_prompts: Vec::new(),
        nodes: Vec::new(),
        event_locations: HashMap::new(),
        partial: Some(partial.clone()),
        running_calls: Vec::new(),
        requests: Vec::new(),
        call_schemas: HashMap::new(),
    };
    let derived = derive_trajectory_layout(&input, t);
    let Some(partial_turn) = derived.into_iter().next() else {
        return turns.to_vec();
    };
    let mut streamed = partial_turn;
    for group in &mut streamed.groups {
        for cell in &mut group.cells {
            cell.index += last_index;
        }
    }
    let turn_index = turns.iter().position(|turn| turn.turn == streamed.turn);
    let Some(turn_index) = turn_index else {
        let mut out = turns.to_vec();
        out.push(streamed);
        return out;
    };
    let current = &turns[turn_index];
    let mut groups = current.groups.clone();
    for streamed_group in &streamed.groups {
        let group_index = groups
            .iter()
            .position(|group| group.title == streamed_group.title);
        let Some(group_index) = group_index else {
            groups.push(streamed_group.clone());
            continue;
        };
        let group = &groups[group_index];
        let streamed_call_ids: HashSet<&str> = streamed_group
            .cells
            .iter()
            .filter_map(|cell| cell.call_id.as_deref())
            .collect();
        let mut cells: Vec<TrajectoryCellProps> = group
            .cells
            .iter()
            .filter(|cell| {
                !cell.request_only
                    && (cell.call_id.is_none()
                        || !streamed_call_ids.contains(cell.call_id.as_deref().unwrap_or("")))
            })
            .cloned()
            .collect();
        cells.extend(streamed_group.cells.iter().cloned());
        groups[group_index] = TrajectoryGroupModel {
            cells,
            ..streamed_group.clone()
        };
    }
    let mut updated = turns.to_vec();
    updated[turn_index] = TrajectoryTurnModel {
        turn: current.turn,
        groups,
    };
    updated
}
