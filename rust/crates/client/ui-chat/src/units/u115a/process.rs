//! Step-process grouping (`conversation-nodes/process-activity.ts`, `chat/step-process.ts`).
//!
//! Consecutive tool calls in one assistant step collapse into a process group
//! whose title summarizes the activity kinds, most frequent first.

use dsh_client_ui_conversation::units::u117a::records::{ToolCallBlock, ToolPhase};
use dsh_ui_prelude::serde_json::Value;

use super::l10n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProcessActivity {
    Read,
    ReadImage,
    Search,
    Write,
    Edit,
    Commands,
    Code,
    WebSearch,
    WebFetch,
    Subagents,
    Plan,
    Questions,
    Tools,
    Context,
}

impl ProcessActivity {
    pub fn key(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadImage => "readImage",
            Self::Search => "search",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Commands => "commands",
            Self::Code => "code",
            Self::WebSearch => "webSearch",
            Self::WebFetch => "webFetch",
            Self::Subagents => "subagents",
            Self::Plan => "plan",
            Self::Questions => "questions",
            Self::Tools => "tools",
            Self::Context => "context",
        }
    }
}

/// Activity kind for a tool name.
pub fn activity(name: &str) -> ProcessActivity {
    use ProcessActivity::*;
    match name {
        "read" => Read,
        "read_image" => ReadImage,
        "grep" | "glob" => Search,
        n if n.ends_with("_inspect") => Search,
        "write" => Write,
        "edit" | "apply_patch" => Edit,
        "bash" | "pwsh" | "exec_command" | "write_stdin" => Commands,
        n if n.starts_with("terminal_") => Commands,
        "run_code" | "cua_run_code" => Code,
        "web_search" => WebSearch,
        "web_fetch" => WebFetch,
        n if n == "subagent" || n.starts_with("subagent_") => Subagents,
        "todo_write" | "create_goal" | "update_goal" | "get_goal" => Plan,
        "ask_user_question" | "request_user_input" => Questions,
        _ => Tools,
    }
}

const LIVE_TOOL_DETAIL_MAX_CHARS: usize = 160;
const LIVE_TOOL_DETAIL_KEYS: &[&str] = &[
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

/// Collapse whitespace and cap at 160 characters with a trailing ellipsis.
pub fn normalize_live_text(text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= LIVE_TOOL_DETAIL_MAX_CHARS {
        return normalized;
    }
    let head: String = normalized
        .chars()
        .take(LIVE_TOOL_DETAIL_MAX_CHARS - 1)
        .collect();
    format!("{}…", head.trim_end())
}

fn detail_value(key: &str, value: &Value) -> String {
    match value {
        Value::String(s) => normalize_live_text(s),
        Value::Array(items) if key == "questions" => items
            .iter()
            .filter_map(|i| i.get("question").and_then(Value::as_str))
            .map(normalize_live_text)
            .find(|d| !d.is_empty())
            .unwrap_or_default(),
        Value::Array(items) if items.iter().all(Value::is_string) => normalize_live_text(
            &items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => String::new(),
    }
}

/// First non-empty detail from the (possibly partial) arguments, in key priority order.
pub fn live_tool_detail(call: &ToolCallBlock) -> String {
    let Some(args) =
        dsh_client_ui_conversation::units::u117a::records::partial_json_object(&call.args_raw)
    else {
        return String::new();
    };
    LIVE_TOOL_DETAIL_KEYS
        .iter()
        .filter_map(|k| args.get(*k).map(|v| detail_value(k, v)))
        .find(|d| !d.is_empty())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcessActivitySummary {
    pub counts: Vec<(ProcessActivity, usize)>,
    pub running: Option<ProcessActivity>,
    pub running_detail: String,
    pub preparing: bool,
}

/// Summarize calls (and nested PTC calls) of one process group.
pub fn summarize(calls: &[&ToolCallBlock], context_items: usize) -> ProcessActivitySummary {
    let mut summary = ProcessActivitySummary::default();
    fn bump(counts: &mut Vec<(ProcessActivity, usize)>, kind: ProcessActivity) {
        match counts.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, c)) => *c += 1,
            None => counts.push((kind, 1)),
        }
    }
    fn walk(c: &ToolCallBlock, s: &mut ProcessActivitySummary) {
        let kind = activity(&c.name);
        bump(&mut s.counts, kind);
        if c.is_running() {
            s.running = Some(kind);
            s.preparing = matches!(c.phase, ToolPhase::Preparing);
            s.running_detail = live_tool_detail(c);
        }
        c.sub_calls.iter().for_each(|sub| walk(sub, s));
    }
    calls.iter().for_each(|c| walk(c, &mut summary));
    for _ in 0..context_items {
        bump(&mut summary.counts, ProcessActivity::Context);
    }
    // Stable sort keeps first-seen order among equal counts.
    summary.counts.sort_by(|a, b| b.1.cmp(&a.1));
    summary
}

/// Settled group title (`processTitle`).
pub fn process_title(summary: &ProcessActivitySummary, lang: &str) -> String {
    let labels: Vec<String> = summary
        .counts
        .iter()
        .take(3)
        .map(|(k, _)| t(lang, &format!("message.stepProcess.done.{}", k.key()), &[]))
        .collect();
    let Some(first) = labels.first() else {
        return t(lang, "message.stepProcess.done.thinking", &[]);
    };
    let continuation = |label: &str| {
        let mut chars = label.chars();
        chars
            .next()
            .map(|c| c.to_lowercase().collect::<String>() + chars.as_str())
            .unwrap_or_default()
    };
    let Some(second) = labels.get(1) else {
        return first.clone();
    };
    if labels.len() == 2 {
        let prefix = t(lang, "message.stepProcess.sharedPrefix", &[]);
        let shared =
            !prefix.is_empty() && first.starts_with(&prefix) && second.starts_with(&prefix);
        let second = if shared {
            &second[prefix.len()..]
        } else {
            second.as_str()
        };
        return t(
            lang,
            "message.stepProcess.joinTwo",
            &[("first", first), ("second", &continuation(second))],
        );
    }
    let rest: Vec<String> = labels[1..].iter().map(|l| continuation(l)).collect();
    let title = std::iter::once(first.clone())
        .chain(rest)
        .collect::<Vec<_>>()
        .join(&t(lang, "message.stepProcess.comma", &[]));
    if summary.counts.len() > 3 {
        t(lang, "message.stepProcess.more", &[("title", &title)])
    } else {
        title
    }
}

/// Live title while a call runs: `prepare.<kind>` while arguments stream, else `<kind>`.
pub fn running_title(summary: &ProcessActivitySummary, lang: &str) -> Option<String> {
    let kind = summary.running?;
    let key = if summary.preparing {
        format!("message.stepProcess.prepare.{}", kind.key())
    } else {
        format!("message.stepProcess.{}", kind.key())
    };
    Some(t(lang, &key, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, running: bool) -> ToolCallBlock {
        ToolCallBlock {
            call_id: name.into(),
            parent_call_id: None,
            name: name.into(),
            turn: 1,
            step: 1,
            time: 0,
            args_raw: r#"{"command":"cargo   test --all"#.into(),
            phase: if running {
                ToolPhase::Started
            } else {
                ToolPhase::Preparing
            },
            sub_calls: vec![],
        }
    }

    #[test]
    fn titles_follow_typescript_joining_rules() {
        let (a, b, c) = (call("read", true), call("read", true), call("bash", true));
        let s = summarize(&[&a, &b, &c], 0);
        assert_eq!(s.counts[0], (ProcessActivity::Read, 2));
        assert_eq!(process_title(&s, "zh"), "已读取文件并执行了命令");
        assert_eq!(
            process_title(&ProcessActivitySummary::default(), "zh"),
            "已完成分析"
        );
        assert_eq!(s.running_detail, "cargo test --all");
    }

    #[test]
    fn truncates_long_details() {
        let long = "x".repeat(200);
        let d = normalize_live_text(&long);
        assert_eq!(d.chars().count(), 160);
        assert!(d.ends_with('…'));
    }
}
