//! Pure row-model derivation for tool summary rows.

use dsh_prelude::serde_json::{self, Map, Value};

use crate::units::u127a::types::{
    ToolArgs, ToolCallBlock, ToolResultNode, abbreviate_home_path, display_workspace_path,
    is_absolute_workspace_path, recorded_absolute_path, relativize_to_cwd,
};

/// Tool-call row variants selected by the generic atomic renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRowVariant {
    Search,
    Read,
    Bash,
    Write,
    Edit,
    Code,
    Others,
}

impl ToolRowVariant {
    /// Source wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Read => "read",
            Self::Bash => "bash",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Code => "code",
            Self::Others => "others",
        }
    }
}

/// Row lifecycle state used by summary styling and accessible status text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRowState {
    Preparing,
    Running,
    Ok,
    Error,
    Stopped,
}

impl ToolRowState {
    /// Source wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Stopped => "stopped",
        }
    }
}

/// Locale-neutral structured fact consumed only by the user-facing Tool row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoReviewDenial {
    /// Raw persisted reviewer reason; display normalization happens at render time.
    pub reason: Option<String>,
}

/// Locale key per generic row variant.
pub fn variant_title_key(variant: ToolRowVariant) -> &'static str {
    match variant {
        ToolRowVariant::Search => "tool.title.search",
        ToolRowVariant::Read => "tool.title.read",
        ToolRowVariant::Bash => "tool.title.bash",
        ToolRowVariant::Write => "tool.title.write",
        ToolRowVariant::Edit => "tool.title.edit",
        ToolRowVariant::Code => "tool.title.code",
        ToolRowVariant::Others => "tool.title.generic",
    }
}

/// Classify a tool name into its row family.
pub fn classify_tool(tool_name: &str) -> ToolRowVariant {
    match tool_name {
        "bash" | "pwsh" => ToolRowVariant::Bash,
        "read"
        | "read_image"
        | "web_fetch"
        | "cordis_package_inspect"
        | "cordis_runtime_inspect" => ToolRowVariant::Read,
        "web_search" | "grep" | "glob" => ToolRowVariant::Search,
        "write" => ToolRowVariant::Write,
        "edit" | "apply_patch" => ToolRowVariant::Edit,
        "run_code" | "cua_run_code" => ToolRowVariant::Code,
        _ => ToolRowVariant::Others,
    }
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
        _ => variant_title_key(classify_tool(tool_name)),
    }
}

/// Text between two files a patch row names.
pub const FILE_TARGET_SEPARATOR: &str = ", ";
/// Text between a moved file's source and destination.
pub const FILE_TARGET_MOVE: &str = " → ";

/// One file a patch row names, rendered as its own link when `file_path` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRowFileTarget {
    /// One-based patch line of the file header.
    pub id: usize,
    /// Display path of a moved file's source.
    pub from: Option<String>,
    /// Display path of the file, or of a move's destination.
    pub label: String,
    /// Path to open; absent for a deletion or unavailable relative path.
    pub file_path: Option<String>,
}

/// Everything ToolRow needs, derived once from the frozen slice.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRowModel {
    pub variant: ToolRowVariant,
    pub title_key: String,
    pub summary: String,
    pub file_path: Option<String>,
    pub file_targets: Option<Vec<ToolRowFileTarget>>,
    pub body_raw: Option<String>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub auto_review_denial: Option<AutoReviewDenial>,
    pub state: ToolRowState,
}

fn derive_auto_review_denial(block: &ToolCallBlock) -> Option<AutoReviewDenial> {
    let result = block.result()?;
    if !result.is_error {
        return None;
    }
    let error = result.error.as_ref()?;
    if error.name != "AutoReviewDeniedError" || error.code != "AUTO_REVIEW_DENIED" {
        return None;
    }
    Some(AutoReviewDenial {
        reason: error.reason(),
    })
}

/// Flatten a settled result's content blocks to display text.
pub fn result_text(
    node: &ToolResultNode,
    format_image: Option<&dyn Fn(&Value) -> Option<String>>,
) -> String {
    let mut parts = Vec::new();
    for block in &node.content {
        if block.kind == "text" {
            if let Some(text) = &block.text {
                parts.push(text.clone());
            }
        } else {
            let image = if block.kind == "image" {
                block
                    .attachment
                    .as_ref()
                    .and_then(|attachment| format_image.and_then(|format| format(attachment)))
            } else {
                None
            };
            parts.push(image.unwrap_or_else(|| {
                serde_json::to_string_pretty(&block.to_value())
                    .unwrap_or_else(|_| "null".to_string())
            }));
        }
    }
    if parts.is_empty() {
        if let Some(error) = &node.error {
            parts.push(format!("{}: {}", error.name, error.code));
        }
    }
    let mut text = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(part);
    }
    text
}

fn parse_args(args_raw: &str) -> Option<Value> {
    serde_json::from_str(args_raw).ok()
}

fn first_line(text: &str) -> String {
    text.split_once('\n')
        .map(|(first, _)| first)
        .unwrap_or(text)
        .to_string()
}

fn pick_string(args: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        args.get(*key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    })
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
        return first_line(args_raw);
    };
    let Some(args) = parsed.as_object() else {
        return first_line(args_raw);
    };
    if variant == ToolRowVariant::Search {
        if let Some(queries) = args.get("queries").and_then(Value::as_array) {
            let queries: Vec<String> = queries
                .iter()
                .filter_map(Value::as_str)
                .filter(|query| !query.is_empty())
                .map(first_line)
                .collect();
            if !queries.is_empty() {
                return queries.join(", ");
            }
        }
    }
    if let Some(picked) = pick_string(args, summary_keys(variant)) {
        return first_line(&picked);
    }
    for value in args.values() {
        if let Some(value) = value.as_str().filter(|value| !value.is_empty()) {
            return first_line(value);
        }
    }
    first_line(args_raw)
}

const FILE_PATH_KEYS: [&str; 2] = ["path", "file_path"];

fn is_file_path_variant(variant: ToolRowVariant) -> bool {
    matches!(
        variant,
        ToolRowVariant::Read | ToolRowVariant::Write | ToolRowVariant::Edit
    )
}

fn complete_text(args: &ToolArgs, key: &str) -> Option<String> {
    let value = args.complete(key).then(|| args.text(key)).flatten()?;
    (!value.is_empty() && args.complete(key)).then(|| first_line(&value))
}

fn argument_summary(
    variant: ToolRowVariant,
    args: &ToolArgs,
    cwd: Option<&str>,
    home: Option<&str>,
) -> (String, Option<String>) {
    if is_file_path_variant(variant) {
        let file_path = complete_text(args, "file_path");
        return match file_path {
            Some(path) => (display_workspace_path(&path, cwd, home), Some(path)),
            None => (String::new(), None),
        };
    }
    let description = args.text("description");
    (
        description.as_deref().map(first_line).unwrap_or_default(),
        None,
    )
}

/// One ordered file operation in a Codex-style patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchOperationKind {
    Add,
    Delete,
    Update,
}

/// Minimal patch operation surface used by the row summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchOperation {
    pub kind: PatchOperationKind,
    pub path: String,
    pub line_number: usize,
    pub move_to: Option<String>,
}

fn trim_unicode(value: &str) -> &str {
    value.trim_matches(char::is_whitespace)
}

fn trim_end_unicode(value: &str) -> &str {
    value.trim_end_matches(char::is_whitespace)
}

/// Parse file headers and move destinations from a complete Codex-style patch.
///
/// Returns `None` for malformed input, matching `parsePatch` failure behavior.
pub fn parse_patch_operations(patch: &str) -> Option<Vec<PatchOperation>> {
    let trimmed = trim_unicode(patch);
    let mut lines: Vec<&str> = trimmed.split('\n').collect();
    if lines.len() >= 4
        && matches!(
            lines.first().copied(),
            Some("<<EOF" | "<<'EOF'" | "<<\"EOF\"")
        )
        && lines.last().is_some_and(|line| line.ends_with("EOF"))
    {
        lines = lines[1..lines.len() - 1].to_vec();
    }
    if trim_unicode(lines.first()?) != "*** Begin Patch"
        || trim_unicode(lines.last()?) != "*** End Patch"
    {
        return None;
    }
    let mut operations = Vec::new();
    let mut open_update = false;
    let mut update_has_content = false;
    for (index, raw) in lines.iter().enumerate().skip(1) {
        let line_number = index + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let header = if open_update && index != lines.len() - 1 {
            trim_end_unicode(line)
        } else {
            trim_unicode(line)
        };
        if header == "*** End Patch" {
            if open_update && !update_has_content {
                return None;
            }
            break;
        }
        if let Some(path) = header.strip_prefix("*** Add File: ") {
            if open_update && !update_has_content {
                return None;
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Add,
                path: path.to_string(),
                line_number,
                move_to: None,
            });
            open_update = false;
        } else if let Some(path) = header.strip_prefix("*** Delete File: ") {
            if open_update && !update_has_content {
                return None;
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Delete,
                path: path.to_string(),
                line_number,
                move_to: None,
            });
            open_update = false;
        } else if let Some(path) = header.strip_prefix("*** Update File: ") {
            if open_update && !update_has_content {
                return None;
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Update,
                path: path.to_string(),
                line_number,
                move_to: None,
            });
            open_update = true;
            update_has_content = false;
        } else if open_update {
            if let Some(move_to) = header.strip_prefix("*** Move to: ") {
                if update_has_content {
                    return None;
                }
                operations.last_mut()?.move_to = Some(move_to.to_string());
            } else if header == "@@" || header.starts_with("@@ ") {
                update_has_content = true;
            } else if line.starts_with('+')
                && operations
                    .last()
                    .is_some_and(|op| op.kind == PatchOperationKind::Add)
            {
                // Added content belongs to the preceding add operation.
            } else if line.is_empty()
                || line.starts_with(' ')
                || line.starts_with('+')
                || line.starts_with('-')
                || header == "*** End of File"
            {
                update_has_content = true;
            } else {
                return None;
            }
        } else if operations
            .last()
            .is_some_and(|op| op.kind == PatchOperationKind::Add)
            && line.starts_with('+')
        {
            // Added lines are not part of the row summary.
        } else if operations.is_empty() && header.starts_with("*** Environment ID:") {
            return None;
        } else {
            return None;
        }
    }
    Some(operations)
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
        .and_then(parse_patch_operations)
        .unwrap_or_default();
    let display = |path: &str| display_workspace_path(path, cwd, home);
    let targets: Vec<ToolRowFileTarget> = operations
        .iter()
        .map(|operation| match &operation.move_to {
            None => ToolRowFileTarget {
                id: operation.line_number,
                from: None,
                label: display(&operation.path),
                file_path: (operation.kind != PatchOperationKind::Delete)
                    .then(|| operation.path.clone()),
            },
            Some(move_to) => ToolRowFileTarget {
                id: operation.line_number,
                from: Some(display(&operation.path)),
                label: display(move_to),
                file_path: Some(move_to.clone()),
            },
        })
        .collect();
    let summary = targets
        .iter()
        .map(|target| match &target.from {
            None => target.label.clone(),
            Some(from) => format!("{from}{FILE_TARGET_MOVE}{}", target.label),
        })
        .collect::<Vec<_>>()
        .join(FILE_TARGET_SEPARATOR);
    let file_path = if operations.len() == 1 {
        let only = &operations[0];
        ((only.kind == PatchOperationKind::Add)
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
    if !is_file_path_variant(variant) {
        return None;
    }
    let parsed = parse_args(args_raw)?;
    let picked = pick_string(parsed.as_object()?, &FILE_PATH_KEYS)?;
    Some(first_line(&picked))
}

/// Format one argument payload when its generic input body becomes visible.
pub fn format_tool_body(variant: ToolRowVariant, args_raw: &str) -> Option<String> {
    if args_raw.is_empty() {
        return None;
    }
    let Some(parsed) = parse_args(args_raw) else {
        return Some(args_raw.to_string());
    };
    if variant == ToolRowVariant::Code {
        if let Some(code) = parsed
            .as_object()
            .and_then(|args| args.get("code"))
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
        {
            return Some(code.to_string());
        }
    }
    Some(serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| args_raw.to_string()))
}

/// Derive the full row model from a frozen call slice.
pub fn tool_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    format_image: Option<&dyn Fn(&Value) -> Option<String>>,
) -> ToolRowModel {
    let variant = classify_tool(tool_name);
    let title_key = tool_title_key(tool_name);
    let done = block.result();
    let args_raw = match block {
        ToolCallBlock::Result(result) => Some(
            result
                .call
                .as_ref()
                .map_or("", |call| call.args_raw.as_str()),
        ),
        ToolCallBlock::Running(running)
            if running.phase == crate::units::u127a::types::RunningPhase::Start =>
        {
            running.args_raw.as_deref()
        }
        ToolCallBlock::Running(_) => None,
    };
    let stopped = done.is_some_and(|result| {
        result
            .meta
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|meta| meta.get("stopped"))
            .and_then(Value::as_bool)
            == Some(true)
    });
    let patch = (tool_name == "apply_patch").then(|| patch_summary(block.args(), cwd, home));
    let primary = patch.as_ref().map_or_else(
        || {
            let (summary, file_path) = argument_summary(variant, block.args(), cwd, home);
            (summary, file_path, Vec::new())
        },
        |patch| {
            (
                patch.summary.clone(),
                patch.file_path.clone(),
                patch.targets.clone(),
            )
        },
    );
    let argument_path = primary
        .1
        .or_else(|| args_raw.and_then(|raw| derive_file_path(variant, raw)));
    let recorded_path =
        done.and_then(|result| recorded_absolute_path(result.meta.as_ref(), "path"));
    let usable_argument_path = |path: &str| {
        is_absolute_workspace_path(path)
            || done.is_some_and(|result| !result.is_error && result.parent_call_id.is_none())
    };
    let can_use_argument_path = argument_path.as_deref().is_some_and(usable_argument_path);
    let file_targets = patch.as_ref().and_then(|patch| {
        (patch.targets.len() > 1 || patch.targets.iter().any(|target| target.from.is_some())).then(
            || {
                patch
                    .targets
                    .iter()
                    .map(|target| {
                        let mut target = target.clone();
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
    let file_path = argument_path.and_then(|path| {
        recorded_path
            .clone()
            .or(can_use_argument_path.then_some(path))
    });
    let state = match block {
        ToolCallBlock::Running(running) => match running.phase {
            crate::units::u127a::types::RunningPhase::Preparing => ToolRowState::Preparing,
            crate::units::u127a::types::RunningPhase::Start => ToolRowState::Running,
        },
        ToolCallBlock::Result(result) => {
            if result
                .error
                .as_ref()
                .is_some_and(|error| error.code == "interrupted")
            {
                ToolRowState::Stopped
            } else if result.is_error || stopped {
                ToolRowState::Error
            } else {
                ToolRowState::Ok
            }
        }
    };
    let base = if tool_name == "apply_patch" || !primary.0.is_empty() || args_raw.is_none() {
        primary.0.clone()
    } else if args_raw == Some("") {
        block.call_id().to_string()
    } else {
        let derived = derive_summary(variant, args_raw.unwrap_or_default());
        abbreviate_home_path(&relativize_to_cwd(&derived, cwd), home)
    };
    let summary = [
        if title_key == "tool.title.generic" {
            tool_name
        } else {
            ""
        },
        &base,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let output = done.and_then(|result| {
        let text = result_text(result, format_image);
        (!text.is_empty()).then_some(text)
    });
    let error_summary = if state == ToolRowState::Error {
        output.as_deref().map(first_line)
    } else {
        None
    };
    let body_raw = args_raw
        .filter(|raw| !raw.is_empty())
        .map(ToOwned::to_owned);
    ToolRowModel {
        variant,
        title_key: title_key.to_string(),
        summary,
        file_path,
        file_targets,
        body_raw,
        output,
        error_summary,
        auto_review_denial: derive_auto_review_denial(block),
        state,
    }
}

/// Normalize only the user-visible copy; the durable error keeps the raw reason.
pub fn normalize_auto_review_reason(reason: Option<&str>) -> Option<String> {
    let reason = reason?;
    let normalized = reason
        .split(|ch| matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}'))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    (!normalized.is_empty()).then_some(normalized)
}

/// Localized copy that replaces ordinary failed-call output for an Auto denial.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoReviewDenialPresentation {
    pub summary: String,
    pub output: String,
}

/// Resolve the collapsed identity and the single expanded OUT line.
pub fn localize_auto_review_denial(
    denial: &AutoReviewDenial,
    t: &crate::units::u127a::types::TranslateFn<'_>,
) -> AutoReviewDenialPresentation {
    let reason = normalize_auto_review_reason(denial.reason.as_deref())
        .unwrap_or_else(|| crate::units::u127a::types::tr(t, "tool.autoReviewReasonFallback"));
    AutoReviewDenialPresentation {
        summary: crate::units::u127a::types::tr(t, "tool.autoReviewRejected"),
        output: crate::units::u127a::types::trp(
            t,
            "tool.autoReviewNotExecuted",
            &[("reason", reason)],
        ),
    }
}
