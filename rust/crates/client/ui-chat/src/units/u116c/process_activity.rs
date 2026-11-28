//! Tool-category and live-detail interpretation owned by Chat grouping.

use std::collections::HashSet;

use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

use crate::units::u115a::format::reasoning_text;
use crate::units::u115a::model::{
    AssistantStatus, ProcessActivity, ProcessActivityCount, ProcessActivitySummary, ToolArgs,
    ToolCallBlock, is_running_tool,
};

use super::chat_nodes::{ChatNode, ChatNodeData};

/// Activity kind for a tool name.
pub fn activity(name: &str) -> ProcessActivity {
    if name == "read" {
        ProcessActivity::Read
    } else if name == "read_image" {
        ProcessActivity::ReadImage
    } else if name == "grep" || name == "glob" || name.ends_with("_inspect") {
        ProcessActivity::Search
    } else if name == "write" {
        ProcessActivity::Write
    } else if name == "edit" || name == "apply_patch" {
        ProcessActivity::Edit
    } else if ["bash", "pwsh", "exec_command", "write_stdin"].contains(&name)
        || name.starts_with("terminal_")
    {
        ProcessActivity::Commands
    } else if name == "run_code" || name == "cua_run_code" {
        ProcessActivity::Code
    } else if name == "web_search" {
        ProcessActivity::WebSearch
    } else if name == "web_fetch" {
        ProcessActivity::WebFetch
    } else if name == "subagent" || name.starts_with("subagent_") {
        ProcessActivity::Subagents
    } else if ["todo_write", "create_goal", "update_goal", "get_goal"].contains(&name) {
        ProcessActivity::Plan
    } else if name == "ask_user_question" || name == "request_user_input" {
        ProcessActivity::Questions
    } else {
        ProcessActivity::Tools
    }
}

pub const LIVE_TOOL_DETAIL_MAX_CHARS: usize = 160;
pub const LIVE_TOOL_DETAIL_PREFIX_CHARS: usize = 512;
pub const LIVE_TOOL_DETAIL_KEYS: [&str; 22] = [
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

/// Whitespace-normalized detail and whether it had to be clipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedDetail {
    pub text: String,
    pub truncated: bool,
}

/// Collapse whitespace and cap at 160 grapheme clusters with a trailing ellipsis.
pub fn normalize_live_tool_text(text: &str) -> NormalizedDetail {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.graphemes(true).count() <= LIVE_TOOL_DETAIL_MAX_CHARS {
        return NormalizedDetail {
            text: normalized,
            truncated: false,
        };
    }
    let head = normalized
        .graphemes(true)
        .take(LIVE_TOOL_DETAIL_MAX_CHARS - 1)
        .collect::<String>();
    NormalizedDetail {
        text: format!("{}…", head.trim_end()),
        truncated: true,
    }
}

/// Normalize a string, an all-string array joined with commas, or nothing.
pub fn normalize_live_tool_detail(value: Option<&Value>) -> String {
    let text = match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    };
    normalize_live_tool_text(&text).text
}

/// Bounded text detail of one potentially streaming argument field.
pub fn argument_text_detail(args: &ToolArgs, key: &str) -> Option<String> {
    let mut limit = LIVE_TOOL_DETAIL_PREFIX_CHARS;
    loop {
        let prefix = args.text_prefix(key, limit)?;
        // Rust strings cannot end in an unpaired UTF-16 surrogate. The source's
        // surrogate-pair guard is therefore representationally unnecessary here;
        // complete Unicode scalar values already arrive atomically.
        let detail = normalize_live_tool_text(&prefix);
        if detail.truncated || !args.string_exceeds(key, limit) {
            return Some(detail.text);
        }
        limit = limit.saturating_mul(2);
        if limit == usize::MAX {
            return Some(detail.text);
        }
    }
}

/// First non-empty `question` field inside a questions array.
pub fn question_detail(value: Option<&Value>) -> String {
    let Some(items) = value.and_then(Value::as_array) else {
        return String::new();
    };
    for item in items {
        if !item.is_object() {
            continue;
        }
        let detail = normalize_live_tool_detail(item.get("question"));
        if !detail.is_empty() {
            return detail;
        }
    }
    String::new()
}

/// Latest visible paragraph of the latest running reasoning block.
pub fn live_reasoning_detail(nodes: &[&ChatNode]) -> String {
    for node in nodes.iter().rev() {
        let ChatNodeData::AssistantStep(data) = &node.data else {
            continue;
        };
        if data.status != AssistantStatus::Running {
            continue;
        }
        for block in data.blocks.iter().rev() {
            let crate::units::u115a::model::AssistantBlock::Reasoning { text } = block else {
                continue;
            };
            let paragraphs: Vec<&str> = reasoning_text(text)
                .split("\n\n")
                .flat_map(|part| part.split("\r\n\r\n"))
                .collect();
            for paragraph in paragraphs.iter().rev() {
                let detail =
                    normalize_live_tool_detail(Some(&Value::String(paragraph.replace("**", ""))));
                if !detail.is_empty() {
                    return detail;
                }
            }
        }
    }
    String::new()
}

/// One-line task detail from the argument view, read identically while arguments
/// stream and after dispatch. A still-absent detail field is not named early.
pub fn live_tool_detail(name: &str, args: &ToolArgs) -> String {
    for key in LIVE_TOOL_DETAIL_KEYS {
        if !args.has(key) {
            continue;
        }
        let detail = if key == "questions" {
            question_detail(args.field(key))
        } else {
            argument_text_detail(args, key)
                .filter(|detail| !detail.is_empty())
                .unwrap_or_else(|| normalize_live_tool_detail(args.field(key)))
        };
        if !detail.is_empty() {
            return detail;
        }
    }
    if args.closed() {
        normalize_live_tool_detail(Some(&Value::String(name.to_owned())))
    } else {
        String::new()
    }
}

fn call_id(tool: &ToolCallBlock) -> &str {
    match tool {
        ToolCallBlock::Preparing(call) => &call.head.call_id,
        ToolCallBlock::Start(call) => &call.head.call_id,
        ToolCallBlock::Result(result) => &result.call_id,
    }
}

fn call_time(tool: &ToolCallBlock) -> u64 {
    match tool {
        ToolCallBlock::Preparing(call) => call.head.time,
        ToolCallBlock::Start(call) => call.head.time,
        ToolCallBlock::Result(result) => result.call_time.unwrap_or(result.time),
    }
}

/// Rank categories by distinct call count, breaking ties by first appearance.
/// A group whose members are all Context reports one `context` category counting
/// those members; Context beside other members adds no count.
pub fn process_activity(nodes: &[&ChatNode]) -> ProcessActivitySummary {
    let mut counts: Vec<ProcessActivityCount> = Vec::new();
    let mut seen = HashSet::<String>::new();
    let mut running = None;
    let mut running_detail = String::new();
    let mut running_time = None::<u64>;
    let mut preparing = false;

    fn increment(counts: &mut Vec<ProcessActivityCount>, kind: ProcessActivity) {
        if let Some(entry) = counts.iter_mut().find(|entry| entry.kind == kind) {
            entry.count += 1;
        } else {
            counts.push(ProcessActivityCount { kind, count: 1 });
        }
    }

    fn visit(
        tool: &ToolCallBlock,
        counts: &mut Vec<ProcessActivityCount>,
        seen: &mut HashSet<String>,
        running: &mut Option<ProcessActivity>,
        running_detail: &mut String,
        running_time: &mut Option<u64>,
        preparing: &mut bool,
    ) {
        if !seen.insert(call_id(tool).to_owned()) {
            return;
        }
        let running_call = is_running_tool(tool);
        let call_identity = if running_call {
            Some((tool.name().to_owned(), true))
        } else if let ToolCallBlock::Result(result) = tool {
            result.call.as_ref().map(|call| (call.name.clone(), false))
        } else {
            None
        };
        if let Some((name, _)) = call_identity {
            let kind = activity(&name);
            if running_call && running_time.is_none_or(|time| call_time(tool) >= time) {
                *running = Some(kind);
                *preparing = tool.is_preparing();
                *running_detail = live_tool_detail(tool.name(), tool.args());
                *running_time = Some(call_time(tool));
            }
            increment(counts, kind);
        }
        for child in tool.sub_calls() {
            visit(
                child,
                counts,
                seen,
                running,
                running_detail,
                running_time,
                preparing,
            );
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
                &mut running_time,
                &mut preparing,
            );
        }
    }
    if running.is_none() {
        running_detail = live_reasoning_detail(nodes);
    }
    if !nodes.is_empty() && nodes.iter().all(|node| node.kind == "context") {
        counts.push(ProcessActivityCount {
            kind: ProcessActivity::Context,
            count: nodes.len() as u32,
        });
    }
    counts.sort_by(|left, right| right.count.cmp(&left.count));
    ProcessActivitySummary {
        counts,
        running,
        running_detail,
        preparing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{StartedToolCall, ToolCallHead};
    use serde_json::json;

    #[test]
    fn normalizes_unicode_graphemes_not_bytes() {
        let detail = normalize_live_tool_text(&"👩‍💻".repeat(200));
        assert!(detail.truncated);
        assert!(detail.text.ends_with('…'));
        assert!(detail.text.graphemes(true).count() <= LIVE_TOOL_DETAIL_MAX_CHARS);
    }

    #[test]
    fn string_arrays_join_and_objects_are_empty() {
        assert_eq!(
            normalize_live_tool_detail(Some(&json!([" a\n b ", "c"]))),
            "a b, c"
        );
        assert_eq!(normalize_live_tool_detail(Some(&json!({"x":1}))), "");
    }

    #[test]
    fn detail_keys_have_source_priority() {
        let args = ToolArgs::sealed(r#"{"command":"echo no","title":"  Build\napp "}"#);
        assert_eq!(live_tool_detail("bash", &args), "Build app");
    }

    #[test]
    fn sealed_tool_without_detail_falls_back_to_name() {
        let args = ToolArgs::sealed("{}");
        assert_eq!(live_tool_detail("bash", &args), "bash");
        let open = ToolArgs::preparing("{}");
        assert_eq!(live_tool_detail("bash", &open), "");
    }

    #[test]
    fn activity_categories_match_source_names() {
        assert_eq!(activity("read_image"), ProcessActivity::ReadImage);
        assert_eq!(activity("terminal_open"), ProcessActivity::Commands);
        assert_eq!(activity("subagent_research"), ProcessActivity::Subagents);
        assert_eq!(activity("unknown"), ProcessActivity::Tools);
    }
}
