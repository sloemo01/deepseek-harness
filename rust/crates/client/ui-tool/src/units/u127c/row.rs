//! Pure row-model derivation for generic tool summary rows.

use std::rc::Rc;

use serde_json::Value;

use crate::units::u127a::{
    self, AutoReviewDenial, ContentBlock, ToolArgs, ToolCallBlock, ToolResultNode, ToolRowState,
    ToolRowVariant,
};
use crate::units::u127b::{
    abbreviate_home_path, display_path, is_absolute_workspace_path, recorded_absolute_path,
    relativize_to_cwd,
};

/// Text between two files a patch row names.
pub const FILE_TARGET_SEPARATOR: &str = ", ";
/// Text between a moved file's source and destination.
pub const FILE_TARGET_MOVE: &str = " → ";

/// Optional image attachment formatter used while flattening output.
pub type ImageFormatter = Rc<dyn Fn(&Value) -> Option<String>>;

/// One file a patch row names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolRowFileTarget {
    /// One-based patch line of the file header.
    pub id: usize,
    /// Display path of a moved file's source.
    pub from: Option<String>,
    /// Display path or destination label.
    pub label: String,
    /// Openable path; absent for deletion or unsafe fallback.
    pub file_path: Option<String>,
}

/// Everything the generic row needs, derived once from the frozen slice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolRowModel {
    /// Variant.
    pub variant: ToolRowVariant,
    /// Locale title key.
    pub title_key: &'static str,
    /// Summary text after the title separator.
    pub summary: String,
    /// Openable operation-time path.
    pub file_path: Option<String>,
    /// Per-file patch links.
    pub file_targets: Option<Vec<ToolRowFileTarget>>,
    /// Original argument JSON retained for expansion.
    pub body_raw: Option<String>,
    /// Flattened result text.
    pub output: Option<String>,
    /// First result line on an error row.
    pub error_summary: Option<String>,
    /// Auto-review denial identity.
    pub auto_review_denial: Option<AutoReviewDenial>,
    /// Lifecycle state.
    pub state: ToolRowState,
}

/// Classify a tool name into its row variant.
pub fn classify_tool(tool_name: &str) -> ToolRowVariant {
    u127a::classify_tool(tool_name)
}

/// Select a tool-owned or generic title without reading arguments.
pub fn tool_title_key(tool_name: &str) -> &'static str {
    match tool_name {
        "apply_patch" => "tool.title.applyPatch",
        "cordis_package_inspect" | "cordis_runtime_inspect" | "cordis_inspect" => {
            "tool.title.inspect"
        }
        "cordis_run" => "tool.title.runCordis",
        "cordis_stop" => "tool.title.stopCordis",
        "cordis_undefine" => "tool.title.removeCordis",
        "pwsh" => "tool.title.pwsh",
        "read_image" => "tool.title.readImage",
        "todo_write" => "todo.rowTitle",
        "ask_user_question" => "ask.rowTitle",
        "create_goal" => "tool.title.createGoal",
        "get_goal" => "tool.title.getGoal",
        "update_goal" => "tool.title.updateGoal",
        "schedule_create" => "tool.title.createSchedule",
        "schedule_list" => "tool.title.listSchedules",
        "schedule_view" => "tool.title.viewSchedule",
        "schedule_edit" => "tool.title.editSchedule",
        "schedule_delete" => "tool.title.deleteSchedule",
        "schedule_update" => "tool.title.updateSchedule",
        "cordis_inspect_list" => "tool.title.inspectProviders",
        "cordis_inspect_query" => "tool.title.queryRuntime",
        "cordis_inspect_self" => "tool.title.inspectPlugins",
        "workflow" => "tool.title.workflow",
        "ralph" => "tool.title.ralph",
        "session_event_read" => "tool.title.readEvent",
        "session_event_search" => "tool.title.searchEvents",
        "session_event_trace" => "tool.title.traceEvent",
        "session_search" => "tool.title.searchSessions",
        "session_trace" => "tool.title.traceSession",
        "list_subagent_models" => "tool.title.listModels",
        "subagent" => "tool.title.subagent",
        "subagent_fork" => "tool.title.subagentFork",
        "list_agents" => "tool.title.listAgents",
        "send_message" | "session_send_message" => "tool.title.sendMessage",
        "interrupt_agent" => "tool.title.interruptAgent",
        "job_list" => "tool.title.listJobs",
        "job_output" => "tool.title.readJob",
        "job_kill" => "tool.title.killJob",
        "terminal_open" => "tool.title.openTerminal",
        "terminal_read" => "tool.title.readTerminal",
        "terminal_list" => "tool.title.listTerminals",
        "terminal_signal" => "tool.title.signalTerminal",
        "terminal_close" => "tool.title.closeTerminal",
        "lsp" => "tool.title.lsp",
        "spawn_teammate" => "tool.title.spawnTeammate",
        "team_task_create" => "tool.title.createTeamTask",
        "team_task_get" => "tool.title.getTeamTask",
        "team_task_update" => "tool.title.updateTeamTask",
        "team_task_list" => "tool.title.listTeamTasks",
        "wait_agent" => "tool.title.waitAgent",
        _ => match classify_tool(tool_name) {
            ToolRowVariant::Search => "tool.title.search",
            ToolRowVariant::Read => "tool.title.read",
            ToolRowVariant::Bash => "tool.title.bash",
            ToolRowVariant::Write => "tool.title.write",
            ToolRowVariant::Edit => "tool.title.edit",
            ToolRowVariant::Code => "tool.title.code",
            ToolRowVariant::Others => "tool.title.generic",
        },
    }
}

pub fn derive_auto_review_denial(block: &ToolCallBlock) -> Option<AutoReviewDenial> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if !result.is_error {
        return None;
    }
    let error = result.error.as_ref()?;
    (error.name == "AutoReviewDeniedError" && error.code == "AUTO_REVIEW_DENIED").then(|| {
        AutoReviewDenial {
            reason: error.reason.clone(),
        }
    })
}

fn serialize_block(block: &ContentBlock) -> String {
    serde_json::to_string_pretty(block).unwrap_or_default()
}

/// Flatten a settled result's content blocks to display text.
pub fn result_text(node: &ToolResultNode, format_image: Option<&ImageFormatter>) -> String {
    let mut parts = Vec::new();
    for block in &node.content {
        match block {
            ContentBlock::Text { text } => parts.push(text.clone()),
            ContentBlock::Image { attachment } => {
                if let Some(formatted) = format_image.and_then(|format| format(attachment)) {
                    parts.push(formatted);
                } else {
                    parts.push(serialize_block(block));
                }
            }
            ContentBlock::Other(_) => parts.push(serialize_block(block)),
        }
    }
    if parts.is_empty()
        && let Some(error) = &node.error
    {
        parts.push(format!("{}: {}", error.name, error.code));
    }
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(part);
    }
    out
}

fn parse_args(raw: &str) -> Option<Value> {
    serde_json::from_str(raw).ok()
}

fn first_line(text: &str) -> &str {
    text.split_once('\n').map_or(text, |(first, _)| first)
}

fn pick_string<'a>(args: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| args.get(*key)?.as_str().filter(|value| !value.is_empty()))
}

fn summary_keys(variant: ToolRowVariant) -> &'static [&'static str] {
    match variant {
        ToolRowVariant::Bash => &["description", "command"],
        ToolRowVariant::Read => &["path", "file_path", "url"],
        ToolRowVariant::Search => &["query", "pattern", "url"],
        ToolRowVariant::Write | ToolRowVariant::Edit => &["path", "file_path"],
        ToolRowVariant::Code => &["description"],
        ToolRowVariant::Others => &[],
    }
}

fn derive_summary(variant: ToolRowVariant, args_raw: &str) -> String {
    let Some(parsed) = parse_args(args_raw) else {
        return first_line(args_raw).to_string();
    };
    if !parsed.is_object() && !parsed.is_array() {
        return first_line(args_raw).to_string();
    }
    if variant == ToolRowVariant::Search
        && let Some(queries) = parsed.get("queries").and_then(Value::as_array)
    {
        let queries = queries
            .iter()
            .filter_map(Value::as_str)
            .filter(|query| !query.is_empty())
            .collect::<Vec<_>>();
        if !queries.is_empty() {
            return queries
                .iter()
                .map(|query| first_line(query))
                .collect::<Vec<_>>()
                .join(", ");
        }
    }
    if let Some(args) = parsed.as_object()
        && let Some(picked) = pick_string(args, summary_keys(variant))
    {
        return first_line(picked).to_string();
    }
    let values: Box<dyn Iterator<Item = &Value> + '_> = if let Some(object) = parsed.as_object() {
        Box::new(object.values())
    } else if let Some(array) = parsed.as_array() {
        Box::new(array.iter())
    } else {
        Box::new(std::iter::empty())
    };
    for value in values {
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            return first_line(text).to_string();
        }
    }
    first_line(args_raw).to_string()
}

fn file_path_variant(variant: ToolRowVariant) -> bool {
    matches!(
        variant,
        ToolRowVariant::Read | ToolRowVariant::Write | ToolRowVariant::Edit
    )
}

fn argument_summary(
    variant: ToolRowVariant,
    args: &ToolArgs,
    cwd: Option<&str>,
    home: Option<&str>,
) -> (String, Option<String>) {
    if file_path_variant(variant) {
        let path = if args.complete("file_path") {
            args.text("file_path")
        } else {
            None
        };
        let file_path = path
            .filter(|path| !path.is_empty() && args.complete("file_path"))
            .map(|path| first_line(&path).to_string());
        return (
            file_path
                .as_deref()
                .map(|path| display_path(path, cwd, home))
                .unwrap_or_default(),
            file_path,
        );
    }
    (
        args.text("description")
            .as_deref()
            .map(first_line)
            .unwrap_or_default()
            .to_string(),
        None,
    )
}

/// Patch operation kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PatchOperationKind {
    /// Add file.
    Add,
    /// Update file.
    Update,
    /// Delete file.
    Delete,
}

/// One patch operation header and move target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatchOperation {
    /// Kind.
    pub kind: PatchOperationKind,
    /// Path.
    pub path: String,
    /// Move destination.
    pub move_to: Option<String>,
    /// One-based header line.
    pub line_number: usize,
}

#[derive(Clone, Debug)]
struct HunkState {
    old: usize,
    new: usize,
    eof: bool,
}

impl HunkState {
    fn empty(&self) -> bool {
        self.old == 0 && self.new == 0
    }
}

#[derive(Clone, Debug)]
struct UpdateState {
    operation_index: usize,
    hunks: Vec<HunkState>,
}

fn trim_line(text: &str) -> &str {
    text.trim()
}

fn trim_end_line(text: &str) -> &str {
    text.trim_end()
}

fn parse_error() -> String {
    "invalid patch".into()
}

/// Parse the file operations of a complete Codex-style patch using the same
/// grammar decisions as the executor parser.
pub fn parse_patch_operations(patch: &str) -> Result<Vec<PatchOperation>, String> {
    let trimmed = patch.trim();
    let leading_len = patch.len() - patch.trim_start().len();
    let offset = patch[..leading_len].matches('\n').count();
    let split = regex::Regex::new(r"\r?\n").expect("static regex");
    let mut lines: Vec<(&str, usize)> = split
        .split(trimmed)
        .enumerate()
        .map(|(index, text)| (text, offset + index + 1))
        .collect();
    if lines.len() >= 4
        && matches!(
            lines.first().map(|line| line.0),
            Some("<<EOF" | "<<'EOF'" | "<<\"EOF\"")
        )
        && lines.last().is_some_and(|line| line.0.ends_with("EOF"))
    {
        lines = lines[1..lines.len() - 1].to_vec();
    }
    if lines.first().map(|line| trim_line(line.0)) != Some("*** Begin Patch") {
        return Err(parse_error());
    }
    if lines.last().map(|line| trim_line(line.0)) != Some("*** End Patch") {
        return Err(parse_error());
    }
    let mut operations = Vec::<PatchOperation>::new();
    let mut update: Option<UpdateState> = None;
    let mut ended = false;

    fn ensure_update(
        update: &mut Option<UpdateState>,
        operations: &[PatchOperation],
    ) -> Result<(), String> {
        if let Some(state) = update {
            if state.hunks.last().is_none_or(HunkState::empty) {
                return Err(parse_error());
            }
            let _ = operations.get(state.operation_index);
        }
        Ok(())
    }

    for index in 1..lines.len() {
        let (text, line_number) = lines[index];
        let raw = if index + 1 == lines.len() {
            text
        } else {
            text.strip_suffix('\r').unwrap_or(text)
        };
        let last = index + 1 == lines.len();
        let header = if update.is_some() && !last {
            trim_end_line(raw)
        } else {
            trim_line(raw)
        };
        if ended && !last {
            if !trim_line(raw).is_empty() {
                return Err(parse_error());
            }
            continue;
        }
        if header == "*** End Patch" {
            ensure_update(&mut update, &operations)?;
            ended = true;
        } else if let Some(path) = header.strip_prefix("*** Add File: ") {
            ensure_update(&mut update, &operations)?;
            update = None;
            operations.push(PatchOperation {
                kind: PatchOperationKind::Add,
                path: path.to_string(),
                move_to: None,
                line_number,
            });
        } else if let Some(path) = header.strip_prefix("*** Delete File: ") {
            ensure_update(&mut update, &operations)?;
            update = None;
            operations.push(PatchOperation {
                kind: PatchOperationKind::Delete,
                path: path.to_string(),
                move_to: None,
                line_number,
            });
        } else if let Some(path) = header.strip_prefix("*** Update File: ") {
            ensure_update(&mut update, &operations)?;
            operations.push(PatchOperation {
                kind: PatchOperationKind::Update,
                path: path.to_string(),
                move_to: None,
                line_number,
            });
            update = Some(UpdateState {
                operation_index: operations.len() - 1,
                hunks: Vec::new(),
            });
        } else if operations.is_empty() && header.starts_with("*** Environment ID:") {
            return Err(parse_error());
        } else if update.is_none()
            && operations
                .last()
                .is_some_and(|operation| operation.kind == PatchOperationKind::Add)
            && raw.starts_with('+')
        {
            // Add content belongs to the preceding add operation.
        } else if let Some(state) = update.as_mut() {
            let text = trim_end_line(raw);
            let previous_empty = state.hunks.last().is_some_and(HunkState::empty);
            let marker = text == "@@" || text.starts_with("@@ ");
            if state.hunks.last().is_some_and(|hunk| hunk.eof) {
                if text.is_empty() {
                    continue;
                }
                if !marker {
                    return Err(parse_error());
                }
            }
            if state.hunks.is_empty()
                && operations[state.operation_index].move_to.is_none()
                && let Some(path) = text.strip_prefix("*** Move to: ")
            {
                operations[state.operation_index].move_to = Some(path.to_string());
                continue;
            }
            if marker {
                if previous_empty {
                    return Err(parse_error());
                }
                state.hunks.push(HunkState {
                    old: 0,
                    new: 0,
                    eof: false,
                });
                continue;
            }
            if text == "*** End of File" {
                if let Some(hunk) = state.hunks.last_mut() {
                    if hunk.empty() {
                        return Err(parse_error());
                    }
                    hunk.eof = true;
                }
                continue;
            }
            let prefix = raw.chars().next();
            if !raw.is_empty() && !matches!(prefix, Some(' ' | '+' | '-')) {
                return Err(parse_error());
            }
            if state.hunks.is_empty() {
                state.hunks.push(HunkState {
                    old: 0,
                    new: 0,
                    eof: false,
                });
            }
            let hunk = state.hunks.last_mut().expect("hunk");
            match prefix {
                Some('+') => hunk.new += 1,
                Some('-') => hunk.old += 1,
                _ => {
                    hunk.old += 1;
                    hunk.new += 1;
                }
            }
        } else {
            return Err(parse_error());
        }
    }
    Ok(operations)
}

struct PatchSummary {
    summary: String,
    file_path: Option<String>,
    targets: Vec<ToolRowFileTarget>,
}

fn patch_summary(args: &ToolArgs, cwd: Option<&str>, home: Option<&str>) -> PatchSummary {
    let patch = if args.complete("input") {
        args.text("input")
    } else {
        None
    };
    let operations = patch
        .as_deref()
        .and_then(|patch| parse_patch_operations(patch).ok())
        .unwrap_or_default();
    let targets = operations
        .iter()
        .map(|operation| match &operation.move_to {
            Some(move_to) => ToolRowFileTarget {
                id: operation.line_number,
                from: Some(display_path(&operation.path, cwd, home)),
                label: display_path(move_to, cwd, home),
                file_path: Some(move_to.clone()),
            },
            None => ToolRowFileTarget {
                id: operation.line_number,
                from: None,
                label: display_path(&operation.path, cwd, home),
                file_path: (operation.kind != PatchOperationKind::Delete)
                    .then(|| operation.path.clone()),
            },
        })
        .collect::<Vec<_>>();
    let summary = targets
        .iter()
        .map(|target| match &target.from {
            Some(from) => format!("{from}{FILE_TARGET_MOVE}{}", target.label),
            None => target.label.clone(),
        })
        .collect::<Vec<_>>()
        .join(FILE_TARGET_SEPARATOR);
    let file_path = if operations.len() == 1 {
        let only = &operations[0];
        (only.kind == PatchOperationKind::Add
            || (only.kind == PatchOperationKind::Update && only.move_to.is_none()))
        .then(|| only.path.clone())
    } else {
        None
    };
    PatchSummary {
        summary,
        file_path,
        targets,
    }
}

fn derive_file_path(variant: ToolRowVariant, args_raw: &str) -> Option<String> {
    if !file_path_variant(variant) {
        return None;
    }
    let parsed = parse_args(args_raw)?;
    let args = parsed.as_object()?;
    pick_string(args, &["path", "file_path"]).map(|path| first_line(path).to_string())
}

/// Format one argument payload when its generic input body becomes visible.
pub fn format_tool_body(variant: ToolRowVariant, args_raw: &str) -> Option<String> {
    if args_raw.is_empty() {
        return None;
    }
    let Some(parsed) = parse_args(args_raw) else {
        return Some(args_raw.to_string());
    };
    if variant == ToolRowVariant::Code
        && let Some(code) = parsed
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
    {
        return Some(code.to_string());
    }
    Some(serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| args_raw.to_string()))
}

/// Derive the full row model from a frozen call slice.
pub fn tool_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    format_image: Option<&ImageFormatter>,
) -> ToolRowModel {
    let variant = classify_tool(tool_name);
    let title_key = tool_title_key(tool_name);
    let args_raw = match block {
        ToolCallBlock::Running(call) if call.preparing => None,
        ToolCallBlock::Running(call) => call.args_raw.clone(),
        ToolCallBlock::Result(result) => Some(
            result
                .call
                .as_ref()
                .map_or("", |call| call.args_raw.as_str())
                .to_string(),
        ),
    };
    let result = match block {
        ToolCallBlock::Result(result) => Some(result),
        _ => None,
    };
    let stopped = result
        .and_then(|result| result.meta.as_ref())
        .and_then(|meta| meta.get("stopped"))
        == Some(&Value::Bool(true));
    let patch = (tool_name == "apply_patch").then(|| patch_summary(block.args(), cwd, home));
    let primary = patch.as_ref().map_or_else(
        || argument_summary(variant, block.args(), cwd, home),
        |patch| (patch.summary.clone(), patch.file_path.clone()),
    );
    let argument_path = primary.1.clone().or_else(|| {
        args_raw
            .as_deref()
            .and_then(|raw| derive_file_path(variant, raw))
    });
    let recorded_path =
        result.and_then(|result| recorded_absolute_path(result.meta.as_ref(), "path"));
    let usable_argument_path = |path: &str| {
        is_absolute_workspace_path(path)
            || result.is_some_and(|result| !result.is_error && result.parent_call_id.is_none())
    };
    let file_targets = patch.and_then(|patch| {
        (patch.targets.len() > 1 || patch.targets.iter().any(|target| target.from.is_some())).then(
            || {
                patch
                    .targets
                    .into_iter()
                    .map(|mut target| {
                        if target
                            .file_path
                            .as_deref()
                            .is_some_and(|path| !usable_argument_path(path))
                        {
                            target.file_path = None;
                        }
                        target
                    })
                    .collect::<Vec<_>>()
            },
        )
    });
    let file_path = argument_path
        .and_then(|path| recorded_path.or_else(|| usable_argument_path(&path).then_some(path)));
    let state = match block {
        ToolCallBlock::Running(call) if call.preparing => ToolRowState::Preparing,
        ToolCallBlock::Running(_) => ToolRowState::Running,
        ToolCallBlock::Result(result)
            if result
                .error
                .as_ref()
                .is_some_and(|error| error.code == "interrupted") =>
        {
            ToolRowState::Stopped
        }
        ToolCallBlock::Result(result) if result.is_error || stopped => ToolRowState::Error,
        ToolCallBlock::Result(_) => ToolRowState::Ok,
    };
    let base = if tool_name == "apply_patch" || !primary.0.is_empty() || args_raw.is_none() {
        primary.0.clone()
    } else {
        match args_raw.as_deref() {
            Some("") => block.call_id().to_string(),
            Some(raw) => {
                abbreviate_home_path(&relativize_to_cwd(&derive_summary(variant, raw), cwd), home)
            }
            None => unreachable!(),
        }
    };
    let summary = if title_key == "tool.title.generic" {
        [tool_name, base.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        base
    };
    let output = result
        .map(|result| result_text(result, format_image))
        .filter(|text| !text.is_empty());
    let error_summary = if state == ToolRowState::Error {
        output.as_deref().map(|text| first_line(text).to_string())
    } else {
        None
    };
    ToolRowModel {
        variant,
        title_key,
        summary,
        file_path,
        file_targets,
        body_raw: args_raw.filter(|raw| !raw.is_empty()),
        output,
        error_summary,
        auto_review_denial: derive_auto_review_denial(block),
        state,
    }
}

pub use crate::units::u127a::{ToolRowState as RowState, ToolRowVariant as RowVariant};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::units::u127a::{ContentBlock, ToolCallHead, ToolResultNode};

    use super::*;

    fn result(name: &str, args_raw: &str, text: &str, meta: Option<Value>) -> ToolCallBlock {
        ToolCallBlock::Result(ToolResultNode {
            seq: 10,
            time: 2_000,
            call_id: "c1".into(),
            parent_call_id: None,
            name: name.into(),
            args: ToolArgs::from_text(args_raw),
            call: Some(ToolCallHead {
                name: name.into(),
                args_raw: args_raw.into(),
            }),
            call_time: Some(1_000),
            content: vec![ContentBlock::Text { text: text.into() }],
            is_error: false,
            error: None,
            meta,
            sub_calls: Vec::new(),
        })
    }

    #[test]
    fn classifies_titles_and_formats_generic_bodies() {
        assert_eq!(classify_tool("pwsh"), ToolRowVariant::Bash);
        assert_eq!(
            tool_title_key("cordis_inspect_self"),
            "tool.title.inspectPlugins"
        );
        assert_eq!(
            format_tool_body(ToolRowVariant::Code, r#"{"code":"print(1)","other":true}"#)
                .as_deref(),
            Some("print(1)")
        );
        assert_eq!(
            format_tool_body(ToolRowVariant::Others, r#"{"b":1,"a":2}"#),
            serde_json::to_string_pretty(&json!({"b":1,"a":2})).ok()
        );
    }

    #[test]
    fn flattens_result_text_without_inserting_after_newlines() {
        let mut block = result("read", r#"{"file_path":"/a"}"#, "one\n", None);
        let ToolCallBlock::Result(node) = &mut block else {
            panic!("result")
        };
        node.content.push(ContentBlock::Text { text: "two".into() });
        assert_eq!(result_text(node, None), "one\ntwo");
    }

    #[test]
    fn summarizes_patch_files_and_moves() {
        let input = [
            "*** Begin Patch",
            "*** Add File: /w/app/docs/new.md",
            "+hello",
            "*** Update File: src/a.ts",
            "*** Move to: src/b.ts",
            "@@",
            "-old",
            "+new",
            "*** Delete File: old.txt  ",
            "*** End Patch",
        ]
        .join("\n");
        let args_raw = serde_json::to_string(&json!({"input": input})).expect("json");
        let block = result("apply_patch", &args_raw, "", None);
        let model = tool_row_model("apply_patch", &block, Some("/w/app"), None, None);
        assert_eq!(model.summary, "docs/new.md, src/a.ts → src/b.ts, old.txt");
        assert_eq!(model.file_path, None);
        let targets = model.file_targets.expect("targets");
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].label, "docs/new.md");
        assert_eq!(targets[1].from.as_deref(), Some("src/a.ts"));
        assert_eq!(targets[2].file_path, None);
    }

    #[test]
    fn malformed_patch_names_no_files() {
        let input = "*** Begin Patch\n*** Update File: a.ts\n@@\n-old\n+new\n*** Move to: b.ts\n*** End Patch";
        let args_raw = serde_json::to_string(&json!({"input": input})).expect("json");
        let model = tool_row_model(
            "apply_patch",
            &result("apply_patch", &args_raw, "", None),
            Some("/w/app"),
            None,
            None,
        );
        assert_eq!(model.summary, "");
        assert_eq!(model.file_targets, None);
    }
}
