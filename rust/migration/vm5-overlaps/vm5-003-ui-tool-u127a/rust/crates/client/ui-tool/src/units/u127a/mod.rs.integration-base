//! Native tool-call presentation models and tree projection.
//!
//! This unit ports the replay-critical behavior of the tool card layer: raw
//! call narrowing, streaming argument reads, row classification and summaries,
//! patch file targets, result flattening, terminal/read/search/web card
//! validation, path display, and recursive tool-tree projection. All derivation
//! is pure over frozen call slices so replay and live rendering agree.

pub mod row;

use std::collections::BTreeMap;
use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

/// Content block of a settled tool result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ContentBlock {
    /// Text payload.
    Text {
        /// Verbatim text.
        text: String,
    },
    /// Image attachment payload retained as structured JSON.
    Image {
        /// Attachment value.
        attachment: Value,
    },
    /// Any structured block unknown to this presenter.
    #[serde(untagged)]
    Other(Value),
}

/// Structured tool error.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ToolError {
    /// Error class.
    pub name: String,
    /// Stable error code.
    pub code: String,
    /// Optional reviewer reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Lazily scanned top-level argument view. Complete calls are sealed; preparing
/// calls may append text. Readers are total and never throw for absent or
/// differently typed fields.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ToolArgs {
    raw: String,
    sealed: bool,
}

impl ToolArgs {
    /// Empty argument view.
    pub fn empty() -> Self {
        Self {
            raw: "{}".into(),
            sealed: true,
        }
    }

    /// View finished argument text.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            raw: text.into(),
            sealed: true,
        }
    }

    /// View an already parsed object.
    pub fn from_object(value: &Value) -> Self {
        Self {
            raw: serde_json::to_string(value).unwrap_or_else(|_| "{}".into()),
            sealed: true,
        }
    }

    /// View streaming argument text.
    pub fn streaming() -> Self {
        Self::default()
    }

    /// Append streamed argument text.
    pub fn append(&mut self, fragment: &str) {
        if !self.sealed {
            self.raw.push_str(fragment);
        }
    }

    /// Seal the view at its current text.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Whether this view rejects further appends.
    pub fn is_sealed(&self) -> bool {
        self.sealed
    }

    /// Raw accumulated text.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    fn parsed(&self) -> Option<Value> {
        serde_json::from_str(&self.raw).ok()
    }

    fn object(&self) -> Option<serde_json::Map<String, Value>> {
        self.parsed()?.as_object().cloned()
    }

    /// Whether a field exists and its value is complete. For malformed streaming
    /// text this is conservative: only fields whose string terminator was seen count.
    pub fn complete(&self, key: &str) -> bool {
        if let Some(object) = self.object() {
            return object.contains_key(key);
        }
        self.field_span(key).is_some_and(|span| span.complete)
    }

    /// Read a string field, including the valid prefix of a still-open streaming string.
    pub fn text(&self, key: &str) -> Option<String> {
        if let Some(object) = self.object() {
            return object.get(key)?.as_str().map(str::to_string);
        }
        let span = self.field_span(key)?;
        if span.kind != FieldKind::String {
            return None;
        }
        decode_json_string_prefix(&self.raw[span.start..span.end])
    }

    /// Read a string prefix bounded by character count.
    pub fn text_prefix(&self, key: &str, max_chars: usize) -> Option<String> {
        self.text(key)
            .map(|text| text.chars().take(max_chars).collect())
    }

    /// Read a string length in Unicode scalar values.
    pub fn length(&self, key: &str) -> Option<usize> {
        self.text(key).map(|text| text.chars().count())
    }

    /// Read a parsed non-string value once it closed.
    pub fn value(&self, key: &str) -> Option<Value> {
        self.object()?
            .get(key)
            .filter(|value| !value.is_string())
            .cloned()
    }

    /// Keys in source order for complete objects.
    pub fn keys(&self) -> Vec<String> {
        self.object()
            .map_or_else(Vec::new, |object| object.keys().cloned().collect())
    }

    fn field_span(&self, key: &str) -> Option<FieldSpan> {
        find_field_span(&self.raw, key)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FieldKind {
    String,
    Value,
}

#[derive(Clone, Copy, Debug)]
struct FieldSpan {
    start: usize,
    end: usize,
    complete: bool,
    kind: FieldKind,
}

fn decode_json_string_literal(text: &str) -> Option<String> {
    serde_json::from_str::<String>(text).ok()
}

fn decode_json_string_prefix(raw: &str) -> Option<String> {
    // Fast path: no escapes or control characters.
    if !raw.contains('\\') {
        return Some(raw.to_string());
    }
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            if ch.is_control() {
                break;
            }
            out.push(ch);
            continue;
        }
        let Some(kind) = chars.next() else { break };
        match kind {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                if hex.len() < 4 {
                    break;
                }
                let Ok(code) = u32::from_str_radix(&hex, 16) else {
                    break;
                };
                let Some(decoded) = char::from_u32(code) else {
                    break;
                };
                out.push(decoded);
            }
            _ => break,
        }
    }
    Some(out)
}

/// Locate one top-level field in an object prefix without materializing nested values.
fn find_field_span(raw: &str, wanted: &str) -> Option<FieldSpan> {
    let bytes = raw.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    if bytes.get(at) != Some(&b'{') {
        return None;
    }
    at += 1;
    loop {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes.get(at) == Some(&b'}') || at >= bytes.len() {
            return None;
        }
        if bytes.get(at) != Some(&b'"') {
            return None;
        }
        let key_start = at;
        at += 1;
        let mut escaped = false;
        while at < bytes.len() {
            match bytes[at] {
                b'\\' if !escaped => escaped = true,
                b'"' if !escaped => break,
                _ => escaped = false,
            }
            if escaped && bytes[at] != b'\\' {
                escaped = false;
            }
            at += 1;
        }
        if at >= bytes.len() {
            return None;
        }
        let key_end = at;
        at += 1;
        let key = decode_json_string_literal(&raw[key_start..=key_end])?;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes.get(at) != Some(&b':') {
            return None;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() {
            return None;
        }
        let span = if bytes[at] == b'"' {
            at += 1;
            let start = at;
            let mut slash_count = 0usize;
            let mut end = None;
            while at < bytes.len() {
                if bytes[at] == b'\\' {
                    slash_count += 1;
                } else {
                    if bytes[at] == b'"' && slash_count % 2 == 0 {
                        end = Some(at);
                        break;
                    }
                    slash_count = 0;
                }
                at += 1;
            }
            match end {
                Some(end) => FieldSpan {
                    start,
                    end,
                    complete: true,
                    kind: FieldKind::String,
                },
                None => FieldSpan {
                    start,
                    end: bytes.len(),
                    complete: false,
                    kind: FieldKind::String,
                },
            }
        } else {
            let start = at;
            let mut depth = 0usize;
            let mut in_string = false;
            let mut escaped = false;
            let mut end = None;
            while at < bytes.len() {
                let byte = bytes[at];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if byte == b'\\' {
                        escaped = true;
                    } else if byte == b'"' {
                        in_string = false;
                    }
                } else if byte == b'"' {
                    in_string = true;
                } else if byte == b'{' || byte == b'[' {
                    depth += 1;
                } else if byte == b'}' || byte == b']' {
                    if depth == 0 {
                        end = Some(at);
                        break;
                    }
                    depth -= 1;
                    if depth == 0 {
                        end = Some(at + 1);
                        break;
                    }
                } else if byte == b',' && depth == 0 {
                    end = Some(at);
                    break;
                }
                at += 1;
            }
            let (end, complete) = match end {
                Some(end) => (end, true),
                None => (bytes.len(), false),
            };
            FieldSpan {
                start,
                end,
                complete,
                kind: FieldKind::Value,
            }
        };
        if key == wanted {
            return Some(span);
        }
        at = span.end;
        if span.kind == FieldKind::String && span.complete {
            at += 1;
        }
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes.get(at) == Some(&b',') {
            at += 1;
            continue;
        }
        return None;
    }
}

/// A parsed, in-window tool call whose arguments are a JSON object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedToolCall {
    /// Wire tool name.
    pub name: String,
    /// Object arguments.
    pub args: serde_json::Map<String, Value>,
}

/// Call head paired with an in-window result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ToolCallHead {
    /// Wire tool name.
    pub name: String,
    /// Raw argument JSON.
    pub args_raw: String,
}

/// A tool result paired when possible with its call head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolResultNode {
    /// Event sequence.
    pub seq: u64,
    /// Unix epoch ms.
    pub time: u64,
    /// Tool call id.
    pub call_id: String,
    /// Parent call for PTC dispatch results.
    pub parent_call_id: Option<String>,
    /// Wire tool name; empty when truncation removed its call.
    pub name: String,
    /// Lazy argument view of the paired call.
    pub args: ToolArgs,
    /// In-window call head, absent outside the loaded window.
    pub call: Option<ToolCallHead>,
    /// Unix epoch ms of paired call.
    pub call_time: Option<u64>,
    /// Result content blocks.
    pub content: Vec<ContentBlock>,
    /// Error settlement flag.
    pub is_error: bool,
    /// Structured error.
    pub error: Option<ToolError>,
    /// Persisted presenter metadata.
    pub meta: Option<Value>,
    /// Child calls in dispatch order.
    pub sub_calls: Vec<ToolCallBlock>,
}

/// Identity/placement shared by preparing and dispatched calls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunningToolCall {
    /// Tool call id.
    pub call_id: String,
    /// Parent call for PTC dispatch.
    pub parent_call_id: Option<String>,
    /// Wire tool name.
    pub name: String,
    /// Turn number.
    pub turn: u32,
    /// Step number.
    pub step: u32,
    /// Unix epoch ms when this stage began.
    pub time: u64,
    /// Child calls in dispatch order.
    pub sub_calls: Vec<ToolCallBlock>,
    /// Lazy argument view.
    pub args: ToolArgs,
    /// Whether the model is still preparing arguments.
    pub preparing: bool,
    /// Complete raw argument JSON for dispatched calls.
    pub args_raw: Option<String>,
}

/// One preparing, dispatched, or settled call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToolCallBlock {
    /// Running call.
    Running(RunningToolCall),
    /// Settled result.
    Result(ToolResultNode),
}

impl ToolCallBlock {
    /// Stable call id.
    pub fn call_id(&self) -> &str {
        match self {
            Self::Running(call) => &call.call_id,
            Self::Result(result) => &result.call_id,
        }
    }

    /// Parent call id.
    pub fn parent_call_id(&self) -> Option<&str> {
        match self {
            Self::Running(call) => call.parent_call_id.as_deref(),
            Self::Result(result) => result.parent_call_id.as_deref(),
        }
    }

    /// Lazy argument view.
    pub fn args(&self) -> &ToolArgs {
        match self {
            Self::Running(call) => &call.args,
            Self::Result(result) => &result.args,
        }
    }

    /// Child calls.
    pub fn sub_calls(&self) -> &[ToolCallBlock] {
        match self {
            Self::Running(call) => &call.sub_calls,
            Self::Result(result) => &result.sub_calls,
        }
    }

    /// Whether this is a settled result.
    pub fn is_result(&self) -> bool {
        matches!(self, Self::Result(_))
    }
}

/// Parse the call head paired with one immutable block.
pub fn parsed_tool_call(block: &ToolCallBlock) -> Option<ParsedToolCall> {
    let (name, raw) = match block {
        ToolCallBlock::Running(call) if call.preparing => return None,
        ToolCallBlock::Running(call) => (call.name.clone(), call.args_raw.clone()?),
        ToolCallBlock::Result(result) => (
            result.call.as_ref()?.name.clone(),
            result.call.as_ref()?.args_raw.clone(),
        ),
    };
    let value: Value = serde_json::from_str(&raw).ok()?;
    let args = value.as_object()?.clone();
    Some(ParsedToolCall { name, args })
}

/// Read the exact single text block consumed by first-party derivations.
pub fn single_result_text(block: &ToolResultNode) -> Option<&str> {
    if block.content.len() != 1 {
        return None;
    }
    match &block.content[0] {
        ContentBlock::Text { text } => Some(text),
        _ => None,
    }
}

/// Row variants selected by the generic atomic renderer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ToolRowVariant {
    /// Search family.
    Search,
    /// Read/fetch family.
    Read,
    /// Shell family.
    Bash,
    /// Whole-file write.
    Write,
    /// File edit/patch.
    Edit,
    /// Program execution.
    Code,
    /// Generic fallback.
    Others,
}

/// Row lifecycle state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolRowState {
    /// Arguments preparing.
    Preparing,
    /// Call running.
    Running,
    /// Successful settlement.
    Ok,
    /// Error settlement.
    Error,
    /// Interrupted/stopped settlement.
    Stopped,
}

/// Structured auto-review denial.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutoReviewDenial {
    /// Raw persisted reviewer reason.
    pub reason: Option<String>,
}

/// Classify a tool name into its row variant.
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

/// Select the conversation locale key for a tool title.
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

/// Text between files a patch row names.
pub const FILE_TARGET_SEPARATOR: &str = ", ";
/// Text between a moved file's source and destination.
pub const FILE_TARGET_MOVE: &str = " → ";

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

/// Everything a tool summary row needs, derived once from the frozen slice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolRowModel {
    /// Variant.
    pub variant: ToolRowVariant,
    /// Locale title key.
    pub title_key: &'static str,
    /// Summary text after the title separator.
    pub summary: String,
    /// Openable result/argument path.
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

fn first_line(text: &str) -> &str {
    text.split_once('\n').map_or(text, |(first, _)| first)
}

fn parse_args(raw: &str) -> Option<Value> {
    serde_json::from_str(raw).ok()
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
    let Some(args) = parsed.as_object() else {
        return first_line(args_raw).to_string();
    };
    if variant == ToolRowVariant::Search
        && let Some(queries) = args.get("queries").and_then(Value::as_array)
    {
        let queries: Vec<_> = queries
            .iter()
            .filter_map(Value::as_str)
            .filter(|query| !query.is_empty())
            .collect();
        if !queries.is_empty() {
            return queries
                .iter()
                .map(|query| first_line(query))
                .collect::<Vec<_>>()
                .join(", ");
        }
    }
    if let Some(picked) = pick_string(args, summary_keys(variant)) {
        return first_line(picked).to_string();
    }
    for value in args.values() {
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            return first_line(text).to_string();
        }
    }
    first_line(args_raw).to_string()
}

fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with("\\\\")
        || path.len() >= 3
            && path.as_bytes()[1] == b':'
            && matches!(path.as_bytes()[2], b'/' | b'\\')
}

fn normalize_separators(path: &str) -> &str {
    path
}

fn relativize_to_cwd(path: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_string();
    };
    let cwd = cwd.trim_end_matches(['/', '\\']);
    if path == cwd {
        return ".".into();
    }
    for separator in ["/", "\\"] {
        let prefix = format!("{cwd}{separator}");
        if let Some(rest) = path.strip_prefix(&prefix) {
            return rest.to_string();
        }
    }
    path.to_string()
}

fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_string();
    };
    let home = home.trim_end_matches(['/', '\\']);
    if path == home {
        "~".into()
    } else if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
        format!("~/{rest}")
    } else {
        path.to_string()
    }
}

fn display_path(path: &str, cwd: Option<&str>, home: Option<&str>) -> String {
    abbreviate_home_path(&relativize_to_cwd(normalize_separators(path), cwd), home)
}

fn argument_summary(
    variant: ToolRowVariant,
    args: &ToolArgs,
    cwd: Option<&str>,
    home: Option<&str>,
) -> (String, Option<String>) {
    if matches!(
        variant,
        ToolRowVariant::Read | ToolRowVariant::Write | ToolRowVariant::Edit
    ) {
        let file_path = if args.complete("file_path") {
            args.text("file_path")
        } else {
            None
        };
        let file_path = file_path
            .filter(|path| !path.is_empty())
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PatchOperationKind {
    Add,
    Update,
    Delete,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatchOperation {
    kind: PatchOperationKind,
    path: String,
    move_to: Option<String>,
    line_number: usize,
}

/// Parse the file headers of an apply-patch payload. This intentionally accepts
/// the executor grammar's operation envelope and ignores hunk contents.
pub fn parse_patch_operations(patch: &str) -> Result<Vec<PatchOperation>, String> {
    let mut operations = Vec::<PatchOperation>::new();
    for (index, line) in patch.lines().enumerate() {
        let line_number = index + 1;
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            if path.trim().is_empty() {
                return Err(format!("patch add file at line {line_number} has no path"));
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Add,
                path: path.trim().into(),
                move_to: None,
                line_number,
            });
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            if path.trim().is_empty() {
                return Err(format!(
                    "patch update file at line {line_number} has no path"
                ));
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Update,
                path: path.trim().into(),
                move_to: None,
                line_number,
            });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            if path.trim().is_empty() {
                return Err(format!(
                    "patch delete file at line {line_number} has no path"
                ));
            }
            operations.push(PatchOperation {
                kind: PatchOperationKind::Delete,
                path: path.trim().into(),
                move_to: None,
                line_number,
            });
        } else if let Some(path) = line.strip_prefix("*** Move to: ") {
            let Some(last) = operations
                .last_mut()
                .filter(|operation| operation.kind == PatchOperationKind::Update)
            else {
                return Err(format!(
                    "patch move at line {line_number} has no update file"
                ));
            };
            if path.trim().is_empty() {
                return Err(format!(
                    "patch move at line {line_number} has no destination"
                ));
            }
            last.move_to = Some(path.trim().into());
        }
    }
    Ok(operations)
}

fn patch_summary(
    args: &ToolArgs,
    cwd: Option<&str>,
    home: Option<&str>,
) -> (String, Option<String>, Vec<ToolRowFileTarget>) {
    let Some(patch) = (if args.complete("input") {
        args.text("input")
    } else {
        None
    }) else {
        return (String::new(), None, Vec::new());
    };
    let operations = parse_patch_operations(&patch).unwrap_or_default();
    let mut targets = Vec::new();
    for operation in &operations {
        let target = match &operation.move_to {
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
        };
        targets.push(target);
    }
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
    (summary, file_path, targets)
}

fn derive_file_path(variant: ToolRowVariant, args_raw: &str) -> Option<String> {
    if !matches!(
        variant,
        ToolRowVariant::Read | ToolRowVariant::Write | ToolRowVariant::Edit
    ) {
        return None;
    }
    let args = parse_args(args_raw)?.as_object()?.clone();
    pick_string(&args, &["path", "file_path"]).map(|path| first_line(path).to_string())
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

/// Flatten a settled result's content blocks to display text. Text blocks are
/// verbatim, structured blocks pretty JSON, and empty failure content falls back
/// to `name: code`.
pub fn result_text(node: &ToolResultNode) -> String {
    let mut parts = Vec::new();
    for block in &node.content {
        match block {
            ContentBlock::Text { text } => parts.push(text.clone()),
            ContentBlock::Image { .. } | ContentBlock::Other(_) => {
                parts.push(serde_json::to_string_pretty(block).unwrap_or_default())
            }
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

fn recorded_absolute_path(meta: Option<&Value>, key: &str) -> Option<String> {
    let value = meta?.get(key)?.as_str()?;
    is_absolute_workspace_path(value).then(|| value.to_string())
}

fn derive_auto_review_denial(block: &ToolCallBlock) -> Option<AutoReviewDenial> {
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

/// Derive the full row model from a frozen call slice.
pub fn tool_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
) -> ToolRowModel {
    let variant = classify_tool(tool_name);
    let title_key = tool_title_key(tool_name);
    let args_raw = match block {
        ToolCallBlock::Running(call) if call.preparing => None,
        ToolCallBlock::Running(call) => call.args_raw.clone(),
        ToolCallBlock::Result(result) => result.call.as_ref().map(|call| call.args_raw.clone()),
    };
    let stopped = matches!(block, ToolCallBlock::Result(result) if result.meta.as_ref().and_then(|meta| meta.get("stopped")) == Some(&Value::Bool(true)));
    let patch = if tool_name == "apply_patch" {
        Some(patch_summary(block.args(), cwd, home))
    } else {
        None
    };
    let primary = patch.clone().map_or_else(
        || argument_summary(variant, block.args(), cwd, home),
        |(summary, file_path, _)| (summary, file_path),
    );
    let argument_path = primary.1.clone().or_else(|| {
        args_raw
            .as_deref()
            .and_then(|raw| derive_file_path(variant, raw))
    });
    let result = match block {
        ToolCallBlock::Result(result) => Some(result),
        _ => None,
    };
    let recorded_path =
        result.and_then(|result| recorded_absolute_path(result.meta.as_ref(), "path"));
    let usable_argument_path = |path: &str| {
        is_absolute_workspace_path(path)
            || result.is_some_and(|result| !result.is_error && result.parent_call_id.is_none())
    };
    let file_targets = patch.and_then(|(_, _, targets)| {
        (targets.len() > 1 || targets.iter().any(|target| target.from.is_some())).then(|| {
            targets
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
        })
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
            Some(raw) => display_path(&derive_summary(variant, raw), cwd, home),
            None => unreachable!(),
        }
    };
    let summary = if title_key == "tool.title.generic" && !base.is_empty() {
        format!("{tool_name} · {base}")
    } else if title_key == "tool.title.generic" {
        tool_name.to_string()
    } else {
        base
    };
    let output = result
        .map(|result| result_text(result))
        .filter(|text| !text.is_empty());
    let error_summary = (state == ToolRowState::Error)
        .then(|| {
            output
                .as_deref()
                .map(first_line)
                .unwrap_or_default()
                .to_string()
        })
        .filter(|text| !text.is_empty());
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

/// Locale-neutral terminal card copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalCopy {
    /// Verbatim shell command and optional description.
    Shell {
        /// Command text.
        command: String,
        /// Model-authored description.
        description: Option<String>,
    },
    /// Input sent to a persistent terminal session.
    TerminalSend {
        /// Input text.
        text: String,
        /// Terminal session id.
        session_id: String,
    },
}

/// Terminal card props owned by this derivation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCardModel {
    /// Working directory display label.
    pub cwd: Option<String>,
    /// Output without the terminal status marker.
    pub output: Option<String>,
    /// Exit code; `Some(None)` represents an explicit null code.
    pub exit_code: Option<Option<i32>>,
    /// Terminating signal.
    pub signal: Option<String>,
    /// Whether still running.
    pub running: bool,
    /// Background job launch.
    pub background: bool,
    /// Verbatim or semantic input copy.
    pub copy: TerminalCopy,
}

fn json_string<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key)?.as_str()
}

fn shell_call(
    name: &str,
    args: &serde_json::Map<String, Value>,
) -> Option<(String, Option<String>, Option<String>, bool, bool)> {
    if name != "bash" && name != "pwsh" {
        return None;
    }
    let command = json_string(args, "command")?;
    if command.trim().is_empty() {
        return None;
    }
    if let Some(timeout) = args.get("timeoutMs")
        && !timeout
            .as_f64()
            .is_some_and(|value| value.is_finite() && value > 0.0)
    {
        return None;
    }
    if args.contains_key("workdir") && !args.get("workdir").is_some_and(Value::is_string) {
        return None;
    }
    if args.contains_key("run_in_background")
        && !args.get("run_in_background").is_some_and(Value::is_boolean)
    {
        return None;
    }
    let background = args.get("run_in_background").and_then(Value::as_bool) == Some(true);
    let workdir = json_string(args, "workdir").map(str::to_string);
    if !args.contains_key("description") {
        return Some((command.into(), None, None, true, false));
    }
    let description = json_string(args, "description")?;
    if description.trim().is_empty() {
        return None;
    }
    Some((
        command.into(),
        Some(description.into()),
        workdir,
        false,
        background,
    ))
}

fn collapse_path_body(body: &str, rooted: bool, separator: &str) -> String {
    let mut kept = Vec::<&str>::new();
    for segment in body.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if kept.last().is_some_and(|last| *last != "..") {
                kept.pop();
            } else if !rooted {
                kept.push(segment);
            }
            continue;
        }
        kept.push(segment);
    }
    kept.join(separator)
}

/// Collapse `.` and `..` segments while preserving the path's separator style.
pub fn normalize_segments(path: &str) -> String {
    if !path
        .split(['/', '\\'])
        .any(|segment| segment == "." || segment == "..")
    {
        return path.to_string();
    }
    if path.starts_with("\\\\") {
        let parts: Vec<_> = path
            .trim_start_matches(['\\', '/'])
            .split(['\\', '/'])
            .collect();
        if parts.len() >= 2 {
            let root = format!("\\\\{}\\{}", parts[0], parts[1]);
            let rest = collapse_path_body(&parts[2..].join("\\"), true, "\\");
            return if rest.is_empty() {
                root
            } else {
                format!("{root}\\{rest}")
            };
        }
    }
    let backslashed = path.contains('\\') && !path.contains('/');
    let separator = if backslashed { "\\" } else { "/" };
    let rooted = path.starts_with(['/', '\\']);
    let drive = if path.len() >= 2 && path.as_bytes()[1] == b':' {
        &path[..2]
    } else {
        ""
    };
    let body = collapse_path_body(&path[drive.len()..], rooted || !drive.is_empty(), separator);
    let leading = if rooted { separator } else { "" };
    if drive.is_empty() {
        format!("{leading}{body}")
    } else {
        format!("{drive}{}{body}", if rooted { leading } else { separator })
    }
}

fn resolve_workspace_path(cwd: &str, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        path.to_string()
    } else {
        format!("{}/{}", cwd.trim_end_matches(['/', '\\']), path)
    }
}

fn resolve_terminal_cwd(workdir: Option<&str>, session_cwd: Option<&str>) -> Option<String> {
    match workdir.filter(|path| !path.is_empty()) {
        None => session_cwd.map(str::to_string),
        Some(workdir) => match session_cwd.filter(|cwd| !cwd.is_empty()) {
            None => Some(normalize_segments(workdir)),
            Some(cwd) => Some(normalize_segments(&resolve_workspace_path(cwd, workdir))),
        },
    }
}

fn parse_exit_status(text: &str) -> (String, Option<Option<i32>>, Option<String>) {
    if let Some(index) = text.rfind("\n[killed by signal: ")
        && text.ends_with(']')
    {
        let start = index + "\n[killed by signal: ".len();
        let signal = text[start..text.len() - 1].to_string();
        return (text[..index].to_string(), None, Some(signal));
    }
    if let Some(index) = text.rfind("\n[exit code: ")
        && text.ends_with(']')
    {
        let start = index + "\n[exit code: ".len();
        let raw = &text[start..text.len() - 1];
        let code = if raw == "null" {
            None
        } else {
            raw.parse::<i32>().ok()
        };
        return (text[..index].to_string(), Some(code), None);
    }
    (text.to_string(), Some(Some(0)), None)
}

/// Whether a settled terminal card reports a failing exit.
pub fn terminal_failed(model: &TerminalCardModel) -> bool {
    !model.running
        && (model.exit_code.is_some_and(|code| code != Some(0)) || model.signal.is_some())
}

/// Derive terminal props for supported shell and terminal-send calls.
pub fn terminal_card_model(
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
) -> Option<TerminalCardModel> {
    let parsed = parsed_tool_call(block)?;
    let shell = shell_call(&parsed.name, &parsed.args);
    let terminal_send = if parsed.name == "terminal_send" {
        let session_id = json_string(&parsed.args, "sessionId")?.to_string();
        let text = json_string(&parsed.args, "text")?.to_string();
        let background = parsed
            .args
            .get("run_in_background")
            .and_then(Value::as_bool)
            == Some(true);
        Some((session_id, text, background))
    } else {
        None
    };
    if shell.is_none() && terminal_send.is_none() {
        return None;
    }
    if terminal_send
        .as_ref()
        .is_some_and(|(_, _, background)| *background)
    {
        return None;
    }
    let (copy, workdir, persistent, background) =
        if let Some((command, description, workdir, persistent, background)) = shell {
            (
                TerminalCopy::Shell {
                    command,
                    description,
                },
                workdir,
                persistent,
                background,
            )
        } else {
            let (session_id, text, _) = terminal_send.expect("checked above");
            (
                TerminalCopy::TerminalSend { text, session_id },
                None,
                false,
                false,
            )
        };
    let absolute_request_cwd = workdir
        .as_deref()
        .filter(|path| is_absolute_workspace_path(path))
        .map(normalize_segments);
    let cwd = match block {
        ToolCallBlock::Result(result) => recorded_absolute_path(result.meta.as_ref(), "cwd")
            .or_else(|| {
                if result.parent_call_id.is_none() {
                    resolve_terminal_cwd(workdir.as_deref(), session_cwd)
                } else {
                    absolute_request_cwd.clone()
                }
            }),
        _ => absolute_request_cwd.clone(),
    };
    if !block.is_result() {
        return Some(TerminalCardModel {
            cwd,
            output: None,
            exit_code: None,
            signal: None,
            running: true,
            background,
            copy,
        });
    }
    let ToolCallBlock::Result(result) = block else {
        unreachable!()
    };
    if result.is_error || persistent || background {
        return if background && !result.is_error {
            Some(TerminalCardModel {
                cwd,
                output: None,
                exit_code: None,
                signal: None,
                running: false,
                background,
                copy,
            })
        } else {
            None
        };
    }
    let output = single_result_text(result)?;
    let (output, exit_code, signal) = if matches!(copy, TerminalCopy::TerminalSend { .. }) {
        (output.to_string(), None, None)
    } else {
        parse_exit_status(output)
    };
    Some(TerminalCardModel {
        cwd,
        output: Some(output),
        exit_code,
        signal,
        running: false,
        background: false,
        copy,
    })
}

/// One numbered line of a read result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReadBlockLine {
    /// One-based line number.
    pub number: usize,
    /// Verbatim line text.
    pub text: String,
}

/// Read-card props owned by derivation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadCardModel {
    /// Display path label.
    pub label: String,
    /// Numbered lines.
    pub lines: Vec<ReadBlockLine>,
    /// Total file lines.
    pub total_lines: usize,
    /// Language token.
    pub lang: Option<String>,
}

fn positive_integer(value: Option<&Value>) -> Option<usize> {
    value?
        .as_u64()
        .filter(|value| *value >= 1)
        .map(|value| value as usize)
}

fn valid_read_call(block: &ToolCallBlock) -> Option<serde_json::Map<String, Value>> {
    let call = parsed_tool_call(block)?;
    if call.name != "read" {
        return None;
    }
    let path = json_string(&call.args, "file_path")?;
    if path.trim().is_empty() {
        return None;
    }
    if call.args.contains_key("offset") && positive_integer(call.args.get("offset")).is_none() {
        return None;
    }
    if call.args.contains_key("limit") && positive_integer(call.args.get("limit")).is_none() {
        return None;
    }
    Some(call.args)
}

/// The 1-based line one read call was about.
pub fn read_call_line(block: &ToolCallBlock) -> Option<usize> {
    let args = valid_read_call(block)?;
    positive_integer(args.get("offset"))
}

/// Derive a settled root read card after validating metadata and the model-facing envelope.
pub fn read_card_model(
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
    home: Option<&str>,
) -> Option<ReadCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.parent_call_id.is_some() || result.is_error || valid_read_call(block).is_none() {
        return None;
    }
    let meta = result.meta.as_ref()?;
    let path = meta.get("path")?.as_str()?;
    let offset = positive_integer(meta.get("offset"))?;
    let total_lines = meta.get("totalLines")?.as_u64()? as usize;
    let lines_value = meta.get("lines")?.as_array()?;
    let mut lines = Vec::new();
    let mut previous = offset.saturating_sub(1);
    for line in lines_value {
        let number = line.get("number")?.as_u64()? as usize;
        let text = line.get("text")?.as_str()?.to_string();
        if number == 0 || number <= previous || number > total_lines {
            return None;
        }
        previous = number;
        lines.push(ReadBlockLine { number, text });
    }
    let lang = match meta.get("lang") {
        None => None,
        Some(value) => Some(value.as_str()?.to_string()),
    };
    let text = single_result_text(result)?;
    let prefix = format!("<path>{path}</path>\n<type>file</type>\n<content>\n");
    let body = text.strip_prefix(&prefix)?.strip_suffix("\n</content>")?;
    let _ = body;
    Some(ReadCardModel {
        label: display_path(path, session_cwd, home),
        lines,
        total_lines,
        lang,
    })
}

/// One grouped grep match.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SearchMatch {
    /// One-based line number.
    pub line_number: usize,
    /// Verbatim line.
    pub line: String,
}

/// One file's grep matches.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SearchFileGroup {
    /// File path.
    pub path: String,
    /// Ordered matches.
    pub matches: Vec<SearchMatch>,
}

/// Search card payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchCardPayload {
    /// Grouped content matches.
    Matches {
        /// File groups.
        files: Vec<SearchFileGroup>,
        /// Whether middle collapsed.
        truncated: bool,
        /// Total matches.
        total: usize,
    },
    /// Path list.
    Paths {
        /// Paths.
        paths: Vec<String>,
        /// Whether middle collapsed.
        truncated: bool,
        /// Total paths.
        total: usize,
    },
}

/// Search-card model plus full-result recovery locator.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchCardModel {
    /// Card payload.
    pub card: SearchCardPayload,
    /// Raw result text when the result was capped.
    pub recovery: Option<String>,
}

fn valid_include(include: &str) -> bool {
    if include.trim().is_empty() || include.starts_with('!') {
        return false;
    }
    let mut brace_depth = 0usize;
    for character in include.chars() {
        if character == '{' {
            brace_depth += 1;
        } else if character == '}' {
            brace_depth = brace_depth.saturating_sub(1);
        } else if character == ',' && brace_depth == 0 {
            return false;
        }
    }
    true
}

fn flatten_content_text(content: &[ContentBlock]) -> Option<String> {
    let text = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

/// Derive a settled root grep/glob card from persisted metadata.
pub fn search_card_model(block: &ToolCallBlock) -> Option<SearchCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.parent_call_id.is_some() || result.is_error {
        return None;
    }
    let call = parsed_tool_call(block)?;
    if call.name != "grep" && call.name != "glob" {
        return None;
    }
    let pattern = json_string(&call.args, "pattern")?;
    if (call.name == "grep" && pattern.is_empty())
        || (call.name == "glob" && pattern.trim().is_empty())
    {
        return None;
    }
    if let Some(path) = call.args.get("path")
        && path.as_str().is_none_or(|path| path.trim().is_empty())
    {
        return None;
    }
    if call.name == "grep"
        && let Some(include) = call.args.get("include")
        && include
            .as_str()
            .is_none_or(|include| !valid_include(include))
    {
        return None;
    }
    let meta = result.meta.as_ref()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    let total = meta.get("total")?.as_u64()? as usize;
    let recovery = truncated
        .then(|| flatten_content_text(&result.content))
        .flatten();
    match meta.get("shape")?.as_str()? {
        "matches" if call.name == "grep" => {
            let files_value = meta.get("files")?.as_array()?;
            let mut files = Vec::new();
            for file in files_value {
                let path = file.get("path")?.as_str()?.to_string();
                let mut matches = Vec::new();
                for item in file.get("matches")?.as_array()? {
                    let line_number = item.get("lineNumber")?.as_u64()? as usize;
                    if line_number == 0 {
                        return None;
                    }
                    matches.push(SearchMatch {
                        line_number,
                        line: item.get("line")?.as_str()?.to_string(),
                    });
                }
                files.push(SearchFileGroup { path, matches });
            }
            Some(SearchCardModel {
                card: SearchCardPayload::Matches {
                    files,
                    truncated,
                    total,
                },
                recovery,
            })
        }
        "paths" if call.name == "glob" => {
            let paths = meta
                .get("paths")?
                .as_array()?
                .iter()
                .map(|path| path.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()?;
            Some(SearchCardModel {
                card: SearchCardPayload::Paths {
                    paths,
                    truncated,
                    total,
                },
                recovery,
            })
        }
        _ => None,
    }
}

/// One web source row.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WebSource {
    /// Source URL.
    pub url: String,
    /// Optional title.
    pub title: Option<String>,
    /// Optional snippet.
    pub snippet: Option<String>,
    /// Optional publication timestamp.
    pub published_at: Option<String>,
}

/// Web-card payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebCardModel {
    /// Search answer and citations.
    Search {
        /// Optional synthesized answer.
        answer: Option<String>,
        /// Sources.
        sources: Vec<WebSource>,
        /// Whether output was truncated.
        truncated: bool,
    },
    /// Fetch status.
    Fetch {
        /// Final URL.
        url: String,
        /// HTTP status.
        status_code: u16,
        /// Whether output was truncated.
        truncated: bool,
    },
}

/// Derive a settled root web-search or web-fetch card.
pub fn web_card_model(block: &ToolCallBlock) -> Option<WebCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.parent_call_id.is_some() || result.is_error {
        return None;
    }
    let call = parsed_tool_call(block)?;
    let meta = result.meta.as_ref()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    if call.name == "web_search" {
        let queries = call.args.get("queries")?.as_array()?;
        if queries.is_empty()
            || !queries
                .iter()
                .all(|query| query.as_str().is_some_and(|query| !query.trim().is_empty()))
        {
            return None;
        }
        let mut sources = Vec::new();
        for source in meta.get("sources")?.as_array()? {
            sources.push(WebSource {
                url: source.get("url")?.as_str()?.to_string(),
                title: source
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                snippet: source
                    .get("snippet")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                published_at: source
                    .get("publishedAt")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
        let answer = match meta.get("answer") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        return Some(WebCardModel::Search {
            answer,
            sources,
            truncated,
        });
    }
    if call.name == "web_fetch" {
        let url_arg = json_string(&call.args, "url")?;
        if url_arg.trim().is_empty() {
            return None;
        }
        let status_code = meta.get("statusCode")?.as_u64()?;
        return Some(WebCardModel::Fetch {
            url: meta.get("url")?.as_str()?.to_string(),
            status_code: u16::try_from(status_code).ok()?,
            truncated,
        });
    }
    None
}

/// Read the openable URL of a web-fetch call.
pub fn web_fetch_href(block: &ToolCallBlock) -> Option<String> {
    let call = parsed_tool_call(block)?;
    if call.name != "web_fetch" {
        return None;
    }
    let url = json_string(&call.args, "url")?;
    (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_string())
}

/// One file replacement hunk retained for the diff card.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DiffHunk {
    /// File path.
    pub path: String,
    /// Removed content; null for creation.
    #[serde(rename = "oldText")]
    pub old_text: Option<String>,
    /// Added content.
    #[serde(rename = "newText")]
    pub new_text: String,
}

/// Diff-card data owned by derivation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffCardModel {
    /// Hunks in recorded order.
    pub diffs: Vec<DiffHunk>,
}

fn narrow_diffs(value: &Value) -> Option<Vec<DiffHunk>> {
    let array = value.as_array()?;
    if array.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for hunk in array {
        let object = hunk.as_object()?;
        let path = object.get("path")?.as_str()?.to_string();
        let old_text = match object.get("oldText") {
            None => return None,
            Some(Value::Null) => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        let new_text = object.get("newText")?.as_str()?.to_string();
        out.push(DiffHunk {
            path,
            old_text,
            new_text,
        });
    }
    Some(out)
}

fn intended_diff(block: &ToolCallBlock) -> Option<(&'static str, DiffHunk)> {
    let parsed = parsed_tool_call(block)?;
    if parsed.name == "str_replace_editor" {
        let path = json_string(&parsed.args, "path")?;
        if path.trim().is_empty() {
            return None;
        }
        match json_string(&parsed.args, "command")? {
            "create" => {
                if parsed.args.contains_key("file_text")
                    && !parsed.args.get("file_text").is_some_and(Value::is_string)
                {
                    return None;
                }
                return Some((
                    "str_replace_editor",
                    DiffHunk {
                        path: path.into(),
                        old_text: None,
                        new_text: json_string(&parsed.args, "file_text").unwrap_or("").into(),
                    },
                ));
            }
            "str_replace" => {
                for key in ["old_str", "new_str"] {
                    if parsed.args.contains_key(key)
                        && !parsed.args.get(key).is_some_and(Value::is_string)
                    {
                        return None;
                    }
                }
                return Some((
                    "str_replace_editor",
                    DiffHunk {
                        path: path.into(),
                        old_text: json_string(&parsed.args, "old_str").map(str::to_string),
                        new_text: json_string(&parsed.args, "new_str").unwrap_or("").into(),
                    },
                ));
            }
            _ => return None,
        }
    }
    let path = json_string(&parsed.args, "file_path")?;
    if path.trim().is_empty() {
        return None;
    }
    if parsed.name == "write" {
        let content = json_string(&parsed.args, "content")?;
        return Some((
            "write",
            DiffHunk {
                path: path.into(),
                old_text: None,
                new_text: content.into(),
            },
        ));
    }
    if parsed.name != "edit" {
        return None;
    }
    let old_text = json_string(&parsed.args, "old_string")?;
    let new_text = json_string(&parsed.args, "new_string")?;
    if parsed.args.contains_key("replace_all")
        && !parsed
            .args
            .get("replace_all")
            .is_some_and(Value::is_boolean)
    {
        return None;
    }
    Some((
        "edit",
        DiffHunk {
            path: path.into(),
            old_text: (!old_text.is_empty()).then(|| old_text.to_string()),
            new_text: new_text.into(),
        },
    ))
}

enum AppliedDiffs {
    Valid(Vec<DiffHunk>),
    Empty,
    Invalid,
}

fn applied_diffs(meta: Option<&Value>) -> AppliedDiffs {
    let Some(meta) = meta else {
        return AppliedDiffs::Invalid;
    };
    let Some(diffs) = meta.get("diffs").and_then(Value::as_array) else {
        return AppliedDiffs::Invalid;
    };
    if diffs.is_empty() {
        return AppliedDiffs::Empty;
    }
    narrow_diffs(&Value::Array(diffs.clone())).map_or(AppliedDiffs::Invalid, AppliedDiffs::Valid)
}

/// Derive running intended diffs and settled applied file-mutation diffs.
pub fn diff_card_model(block: &ToolCallBlock) -> Option<DiffCardModel> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let intended = intended_diff(block);
    let Some((tool, intended)) = intended else {
        let ToolCallBlock::Result(result) = block else {
            return None;
        };
        if result.is_error {
            return None;
        }
        return match applied_diffs(result.meta.as_ref()) {
            AppliedDiffs::Valid(diffs) => Some(DiffCardModel { diffs }),
            _ => None,
        };
    };
    if !block.is_result() {
        return Some(DiffCardModel {
            diffs: vec![intended],
        });
    }
    if tool == "str_replace_editor" {
        return None;
    }
    let ToolCallBlock::Result(result) = block else {
        unreachable!()
    };
    if result.is_error {
        return None;
    }
    let applied = match applied_diffs(result.meta.as_ref()) {
        AppliedDiffs::Valid(diffs) => diffs,
        AppliedDiffs::Empty | AppliedDiffs::Invalid => {
            return (tool == "write").then(|| DiffCardModel {
                diffs: vec![intended],
            });
        }
    };
    let recorded = recorded_absolute_path(result.meta.as_ref(), "path");
    Some(DiffCardModel {
        diffs: applied
            .into_iter()
            .map(|mut diff| {
                if recorded.as_ref() == Some(&diff.path) {
                    diff.path = intended.path.clone();
                }
                diff
            })
            .collect(),
    })
}

/// Pixel dimensions of an original image before normalization.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ImageDimensions {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
}

/// Durable image attachment reference. The UI resolves the opaque id to a
/// Gateway-authorized URL at render time; this model never parses it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ImageAttachmentRef {
    /// Opaque provider-owned attachment id.
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    /// Image media type.
    #[serde(rename = "mediaType")]
    pub media_type: String,
    /// Byte size.
    pub bytes: usize,
    /// Pixel width.
    pub width: usize,
    /// Pixel height.
    pub height: usize,
    /// Optional original filename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Original input dimensions when normalization downsampled the image.
    #[serde(
        default,
        rename = "originalDimensions",
        skip_serializing_if = "Option::is_none"
    )]
    pub original_dimensions: Option<ImageDimensions>,
}

/// Image-card material for a settled read_image result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageCardModel {
    /// Recorded resolved path, unshortened.
    pub path: String,
    /// Durable image references in result order.
    pub images: Vec<ImageAttachmentRef>,
    /// Text blocks other than the image envelope, joined in order.
    pub extra_text: Option<String>,
}

fn image_positive(value: Option<&Value>) -> Option<usize> {
    value?
        .as_u64()
        .filter(|value| *value > 0)
        .map(|value| value as usize)
}

fn is_image_media_type(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

fn image_envelope(text: &str) -> bool {
    text.starts_with("<path>")
        && text.contains("\n<type>image</type>\n<content>\n")
        && text.ends_with("\n</content>")
}

fn image_reference(attachment: &Value) -> Option<ImageAttachmentRef> {
    let object = attachment.as_object()?;
    let attachment_id = object.get("attachmentId")?.as_str()?;
    let media_type = object.get("mediaType")?.as_str()?;
    if attachment_id.is_empty() || !is_image_media_type(media_type) {
        return None;
    }
    let original_dimensions = match object.get("originalDimensions") {
        None => None,
        Some(value) => {
            let width = image_positive(value.get("width"))?;
            let height = image_positive(value.get("height"))?;
            Some(ImageDimensions { width, height })
        }
    };
    Some(ImageAttachmentRef {
        attachment_id: attachment_id.into(),
        media_type: media_type.into(),
        bytes: image_positive(object.get("bytes"))?,
        width: image_positive(object.get("width"))?,
        height: image_positive(object.get("height"))?,
        name: match object.get("name") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        },
        original_dimensions,
    })
}

fn image_references(content: &[ContentBlock]) -> Option<Vec<ImageAttachmentRef>> {
    let mut refs = Vec::new();
    for block in content {
        match block {
            ContentBlock::Text { .. } => {}
            ContentBlock::Image { attachment } => refs.push(image_reference(attachment)?),
            ContentBlock::Other(_) => return None,
        }
    }
    (!refs.is_empty()).then_some(refs)
}

/// Derive a settled image card after validating the call head, persisted path,
/// content envelope, and complete attachment references.
pub fn image_card_model(block: &ToolCallBlock) -> Option<ImageCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let call = parsed_tool_call(block)?;
    if call.name != "read_image" {
        return None;
    }
    let file_path = json_string(&call.args, "file_path")?;
    if file_path.trim().is_empty() {
        return None;
    }
    let meta_path = result
        .meta
        .as_ref()
        .and_then(|meta| meta.get("path"))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty());
    let path = meta_path.or(if result.parent_call_id.is_some() {
        Some(file_path)
    } else {
        None
    })?;
    let images = image_references(&result.content)?;
    let mut has_envelope = false;
    let mut extras = Vec::new();
    for block in &result.content {
        let ContentBlock::Text { text } = block else {
            continue;
        };
        if image_envelope(text) {
            has_envelope = true;
        } else {
            extras.push(text.as_str());
        }
    }
    if !has_envelope {
        return None;
    }
    Some(ImageCardModel {
        path: path.into(),
        images,
        extra_text: (!extras.is_empty()).then(|| extras.join("\n")),
    })
}

/// Translator facade supplied by the conversation locale owner. Arguments use
/// named interpolation keys; implementations own plural/select formatting.
pub type DetailTranslate = Rc<dyn Fn(&str, &BTreeMap<String, String>) -> String>;

fn tr(t: &DetailTranslate, key: &str) -> String {
    t(key, &BTreeMap::new())
}

fn tr_count(t: &DetailTranslate, key: &str, count: usize) -> String {
    let mut args = BTreeMap::new();
    args.insert("count".into(), count.to_string());
    t(key, &args)
}

/// Semantic tone of a detail badge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DetailTone {
    /// Neutral recorded value.
    Neutral,
    /// Successful terminal value.
    Success,
    /// Failed terminal value.
    Error,
    /// Warning/blocked/inactive value.
    Warning,
    /// Running/informational value.
    Info,
}

/// One localized badge on a detail row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetailBadge {
    /// Label.
    pub label: String,
    /// Tone.
    pub tone: DetailTone,
}

/// Localize a recorded status without implying a live subscription.
pub fn detail_badge(status: &str, t: &DetailTranslate) -> DetailBadge {
    let key = match status {
        "corrupt" => Some("detail.status.corrupt"),
        "unsupported" => Some("detail.status.unsupported"),
        "unavailable" => Some("detail.status.unavailable"),
        "running" => Some("detail.status.running"),
        "idle" => Some("detail.status.idle"),
        "ready" => Some("detail.status.ready"),
        "inactive" => Some("detail.status.inactive"),
        "provisioning" => Some("detail.status.provisioning"),
        "failed" | "error" => Some("detail.status.failed"),
        "completed" | "complete" | "done" => Some("detail.status.completed"),
        "pending" => Some("detail.todo.pending"),
        "in_progress" => Some("detail.todo.in_progress"),
        "deleted" => Some("detail.status.deleted"),
        "killed" => Some("detail.status.killed"),
        "blocked" => Some("detail.goal.blocked"),
        "accepted" => Some("detail.status.accepted"),
        "queued" => Some("detail.status.queued"),
        _ => None,
    };
    let tone = match status {
        "completed" | "complete" | "done" | "accepted" => DetailTone::Success,
        "failed" | "error" => DetailTone::Error,
        "blocked" | "killed" | "pending" | "queued" | "inactive" => DetailTone::Warning,
        "running" | "in_progress" | "provisioning" => DetailTone::Info,
        _ => DetailTone::Neutral,
    };
    DetailBadge {
        label: key.map_or_else(|| status.to_string(), |key| tr(t, key)),
        tone,
    }
}

/// One scalar detail field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailField {
    /// Label.
    pub label: String,
    /// Value.
    pub value: String,
}

/// One code payload in a detail row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailCode {
    /// Verbatim text.
    pub text: String,
    /// Language token.
    pub language: Option<String>,
}

/// One nested disclosure group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailGroup {
    /// Group label.
    pub label: String,
    /// Rows.
    pub items: Vec<ToolDetailItem>,
}

/// One compact detail row derived from durable tool output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailItem {
    /// Optional title.
    pub title: Option<String>,
    /// Optional description.
    pub description: Option<String>,
    /// Semantic badge.
    pub badge: Option<DetailBadge>,
    /// Todo status value and localized label.
    pub status: Option<(String, String)>,
    /// Previous todo status label for an update.
    pub previous_status: Option<String>,
    /// Todo change value and localized label.
    pub change: Option<(String, String)>,
    /// Scalar fields.
    pub fields: Vec<ToolDetailField>,
    /// Nested groups.
    pub groups: Vec<ToolDetailGroup>,
    /// Code payload.
    pub code: Option<ToolDetailCode>,
}

impl ToolDetailItem {
    /// Construct an empty row.
    pub fn new() -> Self {
        Self {
            title: None,
            description: None,
            badge: None,
            status: None,
            previous_status: None,
            change: None,
            fields: Vec::new(),
            groups: Vec::new(),
            code: None,
        }
    }
}

impl Default for ToolDetailItem {
    fn default() -> Self {
        Self::new()
    }
}

/// A compact details card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailsModel {
    /// Rows in recorded order.
    pub items: Vec<ToolDetailItem>,
    /// Optional summary.
    pub summary: Option<String>,
    /// Optional caption.
    pub caption: Option<String>,
    /// Empty-state text.
    pub empty: Option<String>,
    /// Collapsed unchanged rows in a todo diff.
    pub unchanged: Option<(String, Vec<ToolDetailItem>)>,
}

/// Decode a complete JSON result.
pub fn detail_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

fn nonempty_json(value: Option<&Value>) -> Option<&str> {
    value?.as_str().filter(|value| !value.trim().is_empty())
}

fn nonnegative_count(value: Option<&Value>) -> Option<usize> {
    value?.as_u64().map(|value| value as usize)
}

/// Derive the compact todo list from a todo_write call.
pub fn todos_detail(
    args: &serde_json::Map<String, Value>,
    t: &DetailTranslate,
) -> Option<ToolDetailsModel> {
    let todos = args.get("todos")?.as_array()?;
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for todo in todos {
        let object = todo.as_object()?;
        let content = nonempty_json(object.get("content"))?.trim().to_string();
        let status = object.get("status")?.as_str()?;
        if !matches!(status, "completed" | "in_progress" | "pending")
            || !seen.insert(content.clone())
        {
            return None;
        }
        let key = match status {
            "completed" => "detail.todo.completed",
            "in_progress" => "detail.todo.in_progress",
            _ => "detail.todo.pending",
        };
        let mut item = ToolDetailItem::new();
        item.title = Some(content);
        item.status = Some((status.into(), tr(t, key)));
        items.push(item);
    }
    Some(ToolDetailsModel {
        items,
        summary: None,
        caption: None,
        empty: Some(tr(t, "detail.todo.empty")),
        unchanged: None,
    })
}

/// Derive a recorded goal detail.
pub fn goal_detail(value: &Value, t: &DetailTranslate) -> Option<ToolDetailsModel> {
    let object = value.as_object()?;
    if object.get("goal") == Some(&Value::Null) {
        return Some(ToolDetailsModel {
            items: Vec::new(),
            summary: None,
            caption: None,
            empty: Some(tr(t, "detail.goal.empty")),
            unchanged: None,
        });
    }
    let goal = object.get("goal")?.as_object()?;
    nonempty_json(goal.get("id"))?;
    let objective = nonempty_json(goal.get("objective"))?;
    nonnegative_count(goal.get("revision"))?;
    let rounds_started = nonnegative_count(goal.get("roundsStarted"))?;
    let max_rounds = nonnegative_count(goal.get("maxGoalRounds"))?;
    let phase = goal.get("phase")?.as_str()?;
    if !matches!(phase, "active" | "paused" | "blocked" | "complete") {
        return None;
    }
    let activation = object.get("activation")?.as_str()?;
    if !matches!(activation, "armed" | "disarmed") {
        return None;
    }
    let state_key = if phase == "active" && activation == "disarmed" {
        "detail.goal.disarmed"
    } else {
        match phase {
            "active" => "detail.goal.active",
            "paused" => "detail.goal.paused",
            "blocked" => "detail.goal.blocked",
            _ => "detail.goal.complete",
        }
    };
    let mut fields = vec![
        ToolDetailField {
            label: tr(t, "detail.state"),
            value: tr(t, state_key),
        },
        ToolDetailField {
            label: tr(t, "detail.goal.rounds"),
            value: format!("{rounds_started} / {max_rounds}"),
        },
    ];
    if let Some(reason) = goal.get("blockedReason") {
        let reason = reason.as_object()?;
        nonempty_json(reason.get("code"))?;
        let message = nonempty_json(reason.get("message"))?;
        fields.push(ToolDetailField {
            label: tr(t, "detail.goal.reason"),
            value: message.into(),
        });
    }
    let mut item = ToolDetailItem::new();
    item.title = Some(objective.into());
    item.fields = fields;
    Some(ToolDetailsModel {
        items: vec![item],
        summary: None,
        caption: None,
        empty: None,
        unchanged: None,
    })
}

/// Baseline of one prior todo_write. `todos: None` means the start of that
/// list is unavailable in the loaded window, distinct from a valid empty list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodoBaseline {
    /// Recorded todos, or absent when unavailable.
    pub todos: Option<Vec<TodoBaselineItem>>,
}

/// One todo list item recorded before another write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodoBaselineItem {
    /// Todo content/title.
    pub content: String,
    /// Todo status.
    pub status: String,
}

/// Compare a todo_write result with its preceding recorded write.
pub fn todo_diff_model(
    block: &ToolCallBlock,
    baseline: Option<&TodoBaseline>,
    has_more: bool,
    t: &DetailTranslate,
) -> Option<(ToolDetailsModel, Option<String>)> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let call = parsed_tool_call(block)?;
    if call.name != "todo_write" {
        return None;
    }
    let current = todos_detail(&call.args, t)?;
    let previous = baseline
        .and_then(|baseline| baseline.todos.as_ref())
        .map(|todos| {
            todos
                .iter()
                .map(|todo| {
                    let mut item = ToolDetailItem::new();
                    item.title = Some(todo.content.clone());
                    let key = match todo.status.as_str() {
                        "completed" => "detail.todo.completed",
                        "in_progress" => "detail.todo.in_progress",
                        _ => "detail.todo.pending",
                    };
                    item.status = Some((todo.status.clone(), tr(t, key)));
                    item
                })
                .collect::<Vec<_>>()
        });
    let baseline_items_unavailable = baseline.is_some_and(|baseline| baseline.todos.is_none());
    if baseline.is_none() || (baseline_items_unavailable && has_more) {
        let mut details = current;
        details.caption = Some(tr(t, "todo.diff.unavailable"));
        return Some((details, None));
    }
    let previous = previous.unwrap_or_default();
    let mut previous_by_title: Vec<(String, ToolDetailItem)> = previous
        .iter()
        .cloned()
        .map(|item| (item.title.clone().unwrap_or_default(), item))
        .collect();
    let current_titles: std::collections::HashSet<_> = current
        .items
        .iter()
        .filter_map(|item| item.title.clone())
        .collect();
    let mut retained_positions = BTreeMap::new();
    let mut retained_index = 0usize;
    for item in &previous {
        if let Some(title) = &item.title
            && current_titles.contains(title)
        {
            retained_positions.insert(title.clone(), retained_index);
            retained_index += 1;
        }
    }
    let mut retained_index = 0usize;
    let mut items = Vec::new();
    let mut unchanged = Vec::new();
    let mut added = 0usize;
    let mut updated = 0usize;
    for item in &current.items {
        let title = item.title.clone().unwrap_or_default();
        let before = previous_by_title
            .iter()
            .position(|(before_title, _)| *before_title == title)
            .map(|index| previous_by_title.remove(index).1);
        let Some(before) = before else {
            added += 1;
            let mut row = item.clone();
            row.change = Some(("added".into(), tr(t, "todo.diff.addedItem")));
            items.push(row);
            continue;
        };
        let moved = retained_positions.get(&title).copied() != Some(retained_index);
        retained_index += 1;
        let status_changed = before.status.as_ref().map(|status| &status.0)
            != item.status.as_ref().map(|status| &status.0);
        if status_changed || moved {
            updated += 1;
            let mut row = item.clone();
            if status_changed && let Some((_, label)) = &before.status {
                row.previous_status = Some(label.clone());
            }
            row.change = Some((
                "updated".into(),
                tr(
                    t,
                    if status_changed {
                        "todo.diff.updatedItem"
                    } else {
                        "todo.diff.movedItem"
                    },
                ),
            ));
            items.push(row);
        } else {
            unchanged.push(item.clone());
        }
    }
    let removed = previous_by_title.len();
    for (_, item) in previous_by_title {
        let mut row = item;
        row.change = Some(("removed".into(), tr(t, "todo.diff.removedItem")));
        items.push(row);
    }
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(tr_count(t, "todo.diff.added", added));
    }
    if updated > 0 {
        parts.push(tr_count(t, "todo.diff.updated", updated));
    }
    if removed > 0 {
        parts.push(tr_count(t, "todo.diff.removed", removed));
    }
    let summary = if parts.is_empty() {
        tr(t, "todo.diff.noChanges")
    } else {
        parts.join(" · ")
    };
    let details = ToolDetailsModel {
        items,
        summary: None,
        caption: Some(tr(
            t,
            if previous.is_empty() {
                "todo.diff.initial"
            } else {
                "todo.diff.compare"
            },
        )),
        empty: Some(if current.items.is_empty() && previous.is_empty() {
            tr(t, "detail.todo.empty")
        } else {
            tr(t, "todo.diff.noChanges")
        }),
        unchanged: (!unchanged.is_empty()).then(|| {
            (
                tr_count(t, "todo.diff.unchanged", unchanged.len()),
                unchanged,
            )
        }),
    };
    Some((details, Some(summary)))
}

/// Phase projected for one atomic call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolCallPhase {
    /// Arguments preparing.
    Preparing,
    /// Dispatched and running.
    Started,
    /// Settled result.
    Result,
}

/// One atomic node in the recursive tool tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolTreeNode {
    /// Stable call id.
    pub call_id: String,
    /// Wire name at the current stage.
    pub tool_name: String,
    /// Current phase.
    pub phase: ToolCallPhase,
    /// Generic row model used as fallback and for auto-review detection.
    pub row: ToolRowModel,
    /// Recursive child calls.
    pub children: Vec<ToolTreeNode>,
}

/// Project one root/subcall tree through the same atomic dispatch data the
/// keyed slot consumes. Call names survive windowless results by using the
/// result's paired name field.
pub fn project_tool_tree(
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
) -> ToolTreeNode {
    let (phase, tool_name) = match block {
        ToolCallBlock::Running(call) if call.preparing => {
            (ToolCallPhase::Preparing, call.name.clone())
        }
        ToolCallBlock::Running(call) => (ToolCallPhase::Started, call.name.clone()),
        ToolCallBlock::Result(result) => (
            ToolCallPhase::Result,
            result
                .call
                .as_ref()
                .map_or_else(|| result.name.clone(), |call| call.name.clone()),
        ),
    };
    ToolTreeNode {
        call_id: block.call_id().to_string(),
        row: tool_row_model(&tool_name, block, cwd, home),
        tool_name,
        phase,
        children: block
            .sub_calls()
            .iter()
            .map(|child| project_tool_tree(child, cwd, home))
            .collect(),
    }
}

/// One key/value row in a details card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetailField {
    /// Display label.
    pub label: String,
    /// Display value.
    pub value: String,
}

/// Validate a primitive string record used by details cards.
pub fn string_record(value: &Value) -> Option<BTreeMap<String, String>> {
    let object = value.as_object()?;
    let mut out = BTreeMap::new();
    for (key, value) in object {
        out.insert(key.clone(), value.as_str()?.to_string());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(name: &str, args: &str) -> ToolCallBlock {
        ToolCallBlock::Running(RunningToolCall {
            call_id: "c1".into(),
            parent_call_id: None,
            name: name.into(),
            turn: 1,
            step: 1,
            time: 0,
            sub_calls: vec![],
            args: ToolArgs::from_text(args),
            preparing: false,
            args_raw: Some(args.into()),
        })
    }

    fn result_for(call: ToolCallBlock, text: &str, is_error: bool) -> ToolCallBlock {
        let ToolCallBlock::Running(call) = call else {
            panic!()
        };
        ToolCallBlock::Result(ToolResultNode {
            seq: 2,
            time: 2,
            call_id: call.call_id,
            parent_call_id: None,
            name: call.name.clone(),
            args: ToolArgs::from_text(call.args_raw.clone().unwrap()),
            call: Some(ToolCallHead {
                name: call.name,
                args_raw: call.args_raw.unwrap(),
            }),
            call_time: Some(1),
            content: vec![ContentBlock::Text { text: text.into() }],
            is_error,
            error: is_error.then(|| ToolError {
                name: "Error".into(),
                code: "failed".into(),
                reason: None,
            }),
            meta: None,
            sub_calls: vec![],
        })
    }

    #[test]
    fn partial_arguments_read_complete_and_streaming_strings() {
        let mut args = ToolArgs::streaming();
        args.append(r#"{"file_path":"src/mai"#);
        assert!(!args.complete("file_path"));
        assert_eq!(args.text("file_path").as_deref(), Some("src/mai"));
        args.append(r#"n.rs","description":"x"}"#);
        args.seal();
        assert!(args.complete("file_path"));
        assert_eq!(args.text("file_path").as_deref(), Some("src/main.rs"));
    }

    #[test]
    fn row_model_summarizes_bash_description_and_result() {
        let call = started(
            "bash",
            r#"{"command":"cargo test","description":"Run tests"}"#,
        );
        let row = tool_row_model("bash", &call, None, None);
        assert_eq!(row.variant, ToolRowVariant::Bash);
        assert_eq!(row.summary, "Run tests");
        assert_eq!(row.state, ToolRowState::Running);
        let result = result_for(call, "ok\n", false);
        let row = tool_row_model("bash", &result, None, None);
        assert_eq!(row.state, ToolRowState::Ok);
        assert_eq!(row.output.as_deref(), Some("ok\n"));
    }

    #[test]
    fn patch_summary_tracks_moves_and_multiple_targets() {
        let patch = "*** Begin Patch\n*** Update File: a.rs\n*** Move to: b.rs\n*** Delete File: c.rs\n*** End Patch\n";
        let json = serde_json::json!({"input": patch}).to_string();
        let call = started("apply_patch", &json);
        let row = tool_row_model("apply_patch", &call, Some("/w"), None);
        assert_eq!(row.file_targets.as_ref().unwrap().len(), 2);
        assert!(row.summary.contains("a.rs → b.rs"));
        assert!(row.summary.contains("c.rs"));
    }

    #[test]
    fn terminal_status_marker_is_extracted() {
        let call = started("bash", r#"{"command":"false","description":"fail"}"#);
        let result = result_for(call, "output\n[exit code: 1]", false);
        let model = terminal_card_model(&result, Some("/w")).unwrap();
        assert_eq!(model.output.as_deref(), Some("output"));
        assert_eq!(model.exit_code, Some(Some(1)));
        assert!(terminal_failed(&model));
    }

    #[test]
    fn normalize_segments_collapses_parent_references() {
        assert_eq!(normalize_segments("/w/app/.."), "/w");
        assert_eq!(normalize_segments("a/./b/../c"), "a/c");
    }

    #[test]
    fn tree_projection_is_recursive() {
        let child = started("read", r#"{"file_path":"a.rs"}"#);
        let mut parent = started("subagent", r#"{"task":"x"}"#);
        if let ToolCallBlock::Running(call) = &mut parent {
            call.sub_calls.push(child);
        }
        let tree = project_tool_tree(&parent, None, None);
        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].tool_name, "read");
    }

    #[test]
    fn write_running_uses_intended_whole_file_diff() {
        let call = started(
            "write",
            r#"{"file_path":"/w/a.rs","content":"fn main() {}\n"}"#,
        );
        let diff = diff_card_model(&call).unwrap();
        assert_eq!(diff.diffs[0].path, "/w/a.rs");
        assert_eq!(diff.diffs[0].old_text, None);
        assert_eq!(diff.diffs[0].new_text, "fn main() {}\n");
    }

    #[test]
    fn image_card_validates_envelope_and_references() {
        let call = started("read_image", r#"{"file_path":"shot.png"}"#);
        let mut result = result_for(
            call,
            "<path>/w/shot.png</path>\n<type>image</type>\n<content>\nimage\n</content>",
            false,
        );
        let ToolCallBlock::Result(node) = &mut result else {
            panic!()
        };
        node.parent_call_id = Some("parent".into());
        node.content.push(ContentBlock::Image {
            attachment: serde_json::json!({
                "attachmentId":"a1",
                "mediaType":"image/png",
                "bytes":4,
                "width":2,
                "height":2
            }),
        });
        let card = image_card_model(&result).unwrap();
        assert_eq!(card.path, "shot.png");
        assert_eq!(card.images.len(), 1);
        assert_eq!(card.images[0].attachment_id, "a1");
    }

    #[test]
    fn todo_diff_marks_added_updated_removed_and_unchanged() {
        let translate: DetailTranslate = Rc::new(|key, args| {
            if args.is_empty() {
                key.to_string()
            } else {
                format!("{key}:{}", args.get("count").unwrap())
            }
        });
        let args = serde_json::json!({"todos":[
            {"content":"keep","status":"pending"},
            {"content":"change","status":"completed"},
            {"content":"new","status":"pending"}
        ]})
        .to_string();
        let call = started("todo_write", &args);
        let result = result_for(call, "ok", false);
        let baseline = TodoBaseline {
            todos: Some(vec![
                TodoBaselineItem {
                    content: "keep".into(),
                    status: "pending".into(),
                },
                TodoBaselineItem {
                    content: "remove".into(),
                    status: "pending".into(),
                },
                TodoBaselineItem {
                    content: "change".into(),
                    status: "pending".into(),
                },
            ]),
        };
        let (details, summary) =
            todo_diff_model(&result, Some(&baseline), false, &translate).unwrap();
        assert_eq!(
            summary.as_deref(),
            Some("todo.diff.added:1 · todo.diff.updated:1 · todo.diff.removed:1")
        );
        assert_eq!(details.unchanged.as_ref().unwrap().1.len(), 1);
        assert_eq!(details.items.len(), 3);
    }
}
