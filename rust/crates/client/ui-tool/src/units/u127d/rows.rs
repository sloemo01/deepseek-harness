//! Platform-neutral specialized tool-row composition.
//!
//! The TypeScript files in this unit are mostly exact assemblies over the shared
//! row and card models. Rust keeps that seam explicit: these functions produce a
//! complete [`ToolRowSpec`] over frozen call slices, while a renderer adapter
//! (or the integrated rich card renderer owned by neighboring migration units)
//! consumes the spec. No React-shaped props or subscription hooks are modeled.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::{self, Value};

use crate::units::u127a::{
    DiffCardModel, ImageCardModel, ReadCardModel, SearchCardModel, TerminalCardModel, TodoBaseline,
    ToolCallBlock, ToolDetailsModel, ToolRowFileTarget, ToolRowModel, ToolRowState, ToolRowVariant,
    WebCardModel, diff_card_model, image_card_model, parsed_tool_call, read_call_line,
    read_card_model, search_card_model, terminal_card_model, terminal_failed, todo_diff_model,
    tool_row_model, web_card_model, web_fetch_href,
};

use super::ask::{
    AskQuestionCardModel, AskQuestionProjectionSnapshot, AskRowAction, ConversationTranslate,
    ask_question_row_model, translate,
};
use super::plan::{PlanItemLike, plan_summary};
use super::terminal::{
    is_background_shell_call, is_settled_persistent_shell_call, is_spilled_shell_call,
    localize_terminal_card_model, terminal_exit_label,
};

fn tr(t: &ConversationTranslate, key: &str) -> String {
    translate(t, key)
}

fn tr_args(t: &ConversationTranslate, key: &str, entries: &[(&str, String)]) -> String {
    let args = entries
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    t(key, &args)
}

/// Rich card material carried by a specialized row. Variants are exactly the
/// card seams of the TypeScript `ToolRow` props.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToolCardMaterial {
    /// Terminal execution card.
    Terminal(TerminalCardModel),
    /// File mutation diff.
    Diff(DiffCardModel),
    /// Numbered read result.
    Read(ReadCardModel),
    /// Search/glob result.
    Search(SearchCardModel),
    /// Web search/fetch result.
    Web(WebCardModel),
    /// read_image attachments.
    Image(ImageCardModel),
    /// Compact details rows.
    Details(Box<ToolDetailsModel>),
    /// ask_user_question transcript.
    AskQuestion(AskQuestionCardModel),
}

/// Complete platform-neutral assembly consumed by a native row renderer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolRowSpec {
    /// Base row derivation.
    pub model: ToolRowModel,
    /// Effective lifecycle state after specialized result-data mapping.
    pub state: ToolRowState,
    /// Wire tool name.
    pub tool_name: String,
    /// Exact leading glyph token.
    pub icon: &'static str,
    /// Locale-resolved title.
    pub title: String,
    /// Locale/model summary after specialization.
    pub summary: String,
    /// Non-truncating suffix parts joined with ` · ` by the renderer.
    pub summary_suffix: Option<String>,
    /// Generic input body; specialized cards often suppress it.
    pub body_raw: Option<String>,
    /// Generic output body.
    pub output: Option<String>,
    /// Error summary after specialization.
    pub error_summary: Option<String>,
    /// Openable single file path.
    pub file_path: Option<String>,
    /// Whether activating that path invokes the host file opener. Generic
    /// single-file rows and the file-bearing keyed rows set this; rows without
    /// an openable path ignore it.
    pub open_file: bool,
    /// Openable multi-file patch targets.
    pub file_targets: Option<Vec<ToolRowFileTarget>>,
    /// One-based read line used by context binding.
    pub file_path_line: Option<usize>,
    /// Openable web-fetch URL.
    pub href: Option<String>,
    /// Rich result card material.
    pub card: Option<ToolCardMaterial>,
    /// ask_user_question panel action selected by the row state machine.
    pub row_action: Option<AskRowAction>,
    /// Locale-resolved label for that action.
    pub row_action_label: Option<String>,
}

impl ToolRowSpec {
    fn from_model(
        model: ToolRowModel,
        tool_name: &str,
        icon: &'static str,
        title: String,
        t: &ConversationTranslate,
    ) -> Self {
        Self {
            state: model.state,
            tool_name: tool_name.to_string(),
            icon,
            title,
            summary: model.summary.clone(),
            summary_suffix: None,
            body_raw: model.body_raw.clone(),
            output: model.output.clone(),
            error_summary: model.error_summary.clone(),
            file_path: model.file_path.clone(),
            open_file: false,
            file_targets: model.file_targets.clone(),
            file_path_line: None,
            href: None,
            card: None,
            row_action: None,
            row_action_label: None,
            model,
        }
        .with_default_title(t)
    }

    fn with_default_title(mut self, t: &ConversationTranslate) -> Self {
        if self.title.is_empty() {
            self.title = tr(t, self.model.title_key);
        }
        self
    }
}

/// Normalize only user-visible auto-review reason copy.
pub fn normalize_auto_review_reason(reason: Option<&str>) -> Option<String> {
    let normalized = reason?
        .trim()
        .split(|ch| matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!normalized.is_empty()).then_some(normalized)
}

/// Localized copy replacing ordinary failed-call output for an Auto denial.
pub fn localize_auto_review_denial(
    reason: Option<&str>,
    t: &ConversationTranslate,
) -> (String, String) {
    let reason = normalize_auto_review_reason(reason)
        .unwrap_or_else(|| tr(t, "tool.autoReviewReasonFallback"));
    (
        tr(t, "tool.autoReviewRejected"),
        tr_args(t, "tool.autoReviewNotExecuted", &[("reason", reason)]),
    )
}

fn variant_icon(variant: ToolRowVariant) -> &'static str {
    match variant {
        ToolRowVariant::Search => "search-outline",
        ToolRowVariant::Read => "browse-outline",
        ToolRowVariant::Bash => "api-outline",
        ToolRowVariant::Write | ToolRowVariant::Edit => "edit-outline",
        ToolRowVariant::Code => "code-outline",
        ToolRowVariant::Others => "sparkle",
    }
}

fn first_line(text: &str) -> &str {
    text.split_once('\n').map_or(text, |(first, _)| first)
}

fn image_result_label(image: &Value, t: &ConversationTranslate) -> Option<String> {
    let object = image.as_object()?;
    let attachment_id = object.get("attachmentId")?.as_str()?;
    if attachment_id.is_empty() {
        return None;
    }
    if let Some(name) = object.get("name")
        && !name.is_string()
    {
        return None;
    }
    let positive_integer = |key: &str| object.get(key)?.as_u64().filter(|value| *value > 0);
    let (width, height, bytes) = (
        positive_integer("width")?,
        positive_integer("height")?,
        positive_integer("bytes")?,
    );
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(attachment_id);
    let size = tr_args(
        t,
        "row.imageSize",
        &[
            ("width", width.to_string()),
            ("height", height.to_string()),
            ("bytes", bytes.to_string()),
        ],
    );
    Some(format!("{name} ({size})"))
}

fn result_text_with_image_labels(
    result: &crate::units::u127a::ToolResultNode,
    t: &ConversationTranslate,
) -> String {
    let mut parts = Vec::new();
    for block in &result.content {
        match block {
            crate::units::u127a::ContentBlock::Text { text } => parts.push(text.clone()),
            crate::units::u127a::ContentBlock::Image { attachment } => parts.push(
                image_result_label(attachment, t)
                    .unwrap_or_else(|| serde_json::to_string_pretty(block).unwrap_or_default()),
            ),
            crate::units::u127a::ContentBlock::Other(_) => {
                parts.push(serde_json::to_string_pretty(block).unwrap_or_default())
            }
        }
    }
    if parts.is_empty()
        && let Some(error) = &result.error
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

/// Generic fallback row assembly (`GenericToolCard`).
pub fn generic_tool_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let mut model = tool_row_model(tool_name, block, cwd, home);
    if let ToolCallBlock::Result(result) = block {
        let output = result_text_with_image_labels(result, t);
        model.output = (!output.is_empty()).then_some(output);
        model.error_summary = (model.state == ToolRowState::Error)
            .then(|| {
                model
                    .output
                    .as_deref()
                    .map(first_line)
                    .unwrap_or_default()
                    .to_string()
            })
            .filter(|text| !text.is_empty());
    }
    let terminal = terminal_card_model(block, cwd);
    let state = if model.state == ToolRowState::Ok && terminal.as_ref().is_some_and(terminal_failed)
    {
        ToolRowState::Error
    } else {
        model.state
    };
    let auto = model
        .auto_review_denial
        .as_ref()
        .map(|denial| localize_auto_review_denial(denial.reason.as_deref(), t));
    let single_file = model.file_path.is_some();
    let mut spec = ToolRowSpec::from_model(
        model,
        tool_name,
        variant_icon(classify_variant(tool_name)),
        tr(t, tool_title_key(tool_name)),
        t,
    );
    spec.state = state;
    spec.open_file = single_file;
    spec.body_raw = if single_file || auto.is_some() {
        None
    } else {
        spec.model.body_raw.clone()
    };
    if let Some((summary, output)) = auto {
        spec.output = Some(output);
        spec.error_summary = Some(summary);
    }
    spec.card = terminal
        .map(ToolCardMaterial::Terminal)
        .or_else(|| diff_card_model(block).map(ToolCardMaterial::Diff))
        .or_else(|| read_card_model(block, cwd, home).map(ToolCardMaterial::Read))
        .or_else(|| search_card_model(block).map(ToolCardMaterial::Search))
        .or_else(|| web_card_model(block).map(ToolCardMaterial::Web));
    spec
}

fn classify_variant(tool_name: &str) -> ToolRowVariant {
    crate::units::u127a::classify_tool(tool_name)
}

fn tool_title_key(tool_name: &str) -> &'static str {
    crate::units::u127a::tool_title_key(tool_name)
}

const CONTENT_FIELDS: [&str; 3] = ["content", "old_string", "new_string"];
const KILOBYTE: usize = 1024;

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

fn scan_json_string(bytes: &[u8], mut at: usize) -> Option<(String, usize)> {
    if bytes.get(at) != Some(&b'\"') {
        return None;
    }
    at += 1;
    let mut raw = Vec::new();
    while at < bytes.len() {
        match bytes[at] {
            b'\"' => return String::from_utf8(raw).ok().map(|key| (key, at + 1)),
            b'\\' => {
                // The fixed keys read by this row are plain ASCII. Keep escape
                // bytes opaque while still honoring their quoting behavior.
                at += 1;
                if at >= bytes.len() {
                    return None;
                }
                raw.push(bytes[at]);
                at += 1;
            }
            byte => {
                raw.push(byte);
                at += 1;
            }
        }
    }
    None
}

fn scan_value_end(bytes: &[u8], mut at: usize) -> usize {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while at < bytes.len() {
        let byte = bytes[at];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'\"' {
                in_string = false;
            }
            at += 1;
            continue;
        }
        match byte {
            b'\"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
            }
            b',' if depth == 0 => return at,
            _ => {}
        }
        at += 1;
    }
    at
}

/// `PartialArguments.has(key)` for the lazy argument representation already
/// ported in u127a: true once a string value opens or another value begins,
/// even when later decoding proves the value invalid.
fn args_has(args: &crate::units::u127a::ToolArgs, wanted: &str) -> bool {
    let bytes = args.raw().as_bytes();
    let mut at = skip_ws(bytes, 0);
    if bytes.get(at) != Some(&b'{') {
        return false;
    }
    at += 1;
    loop {
        at = skip_ws(bytes, at);
        if bytes.get(at) == Some(&b'}') || at >= bytes.len() {
            return false;
        }
        let Some((key, after_key)) = scan_json_string(bytes, at) else {
            return false;
        };
        at = skip_ws(bytes, after_key);
        if bytes.get(at) != Some(&b':') {
            return false;
        }
        at = skip_ws(bytes, at + 1);
        if at < bytes.len() && key == wanted {
            return true;
        }
        at = scan_value_end(bytes, at);
        match bytes.get(at) {
            Some(b',') => at += 1,
            _ => return false,
        }
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Kilobytes of decoded input at every stage; `None` before any content field arrives.
pub fn content_kilobytes(block: &ToolCallBlock) -> Option<usize> {
    let args = block.args();
    let open = CONTENT_FIELDS
        .iter()
        .copied()
        .find(|key| args_has(args, key) && !args.complete(key));
    let completed = CONTENT_FIELDS
        .iter()
        .copied()
        .filter(|key| Some(*key) != open && args.complete(key))
        .map(|key| args.text(key).map(|text| utf16_len(&text)).unwrap_or(0))
        .sum::<usize>();
    if let Some(open) = open {
        let chars = completed + args.text(open).map(|text| utf16_len(&text)).unwrap_or(0);
        return Some(chars.div_ceil(KILOBYTE));
    }
    CONTENT_FIELDS
        .iter()
        .any(|key| args_has(args, key))
        .then(|| completed.div_ceil(KILOBYTE))
}

/// File mutation row assembly shared by `write`, `edit`, and `apply_patch`.
pub fn file_mutation_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let model = tool_row_model(tool_name, block, cwd, home);
    let mut spec = ToolRowSpec::from_model(
        model,
        tool_name,
        "edit-outline",
        tr(t, tool_title_key(tool_name)),
        t,
    );
    let kilobytes = content_kilobytes(block);
    spec.summary_suffix = kilobytes
        .filter(|_| !spec.model.summary.is_empty())
        .map(|kilobytes| {
            tr_args(
                t,
                "tool.preparing.content",
                &[("kilobytes", kilobytes.to_string())],
            )
        });
    // The TypeScript row deliberately does not pass `bodyRaw`: the diff card
    // is the only input presentation, including while content is streaming.
    spec.body_raw = None;
    spec.open_file = true;
    spec.card = diff_card_model(block).map(ToolCardMaterial::Diff);
    spec
}

/// Search row assembly for `grep` and `glob`.
pub fn search_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let model = tool_row_model(tool_name, block, None, None);
    let title_key = match tool_name {
        "grep" => "tool.title.grep",
        "glob" => "tool.title.glob",
        _ => model.title_key,
    };
    let mut spec = ToolRowSpec::from_model(model, tool_name, "search-outline", tr(t, title_key), t);
    spec.card = search_card_model(block).map(ToolCardMaterial::Search);
    spec
}

const WEB_FETCH_FAILURE_KEYS: [(&str, &str); 7] = [
    ("WEB_FETCH_DNS_FAILED", "tool.webFetch.failure.dns"),
    (
        "WEB_FETCH_CONNECTION_REFUSED",
        "tool.webFetch.failure.refused",
    ),
    (
        "WEB_FETCH_CONNECTION_TIMEOUT",
        "tool.webFetch.failure.connectionTimeout",
    ),
    (
        "WEB_FETCH_CERTIFICATE_INVALID",
        "tool.webFetch.failure.certificate",
    ),
    (
        "WEB_FETCH_CONNECTION_INTERRUPTED",
        "tool.webFetch.failure.interrupted",
    ),
    (
        "WEB_FETCH_NETWORK_UNREACHABLE",
        "tool.webFetch.failure.unreachable",
    ),
    ("WEB_FETCH_NETWORK_ERROR", "tool.webFetch.failure.network"),
];

/// Whether a recorded error code is a web_fetch transport failure code.
pub fn is_fetch_failure_code(code: &str) -> bool {
    WEB_FETCH_FAILURE_KEYS
        .iter()
        .any(|(candidate, _)| *candidate == code)
}

/// Web search/fetch row assembly.
pub fn web_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let href = web_fetch_href(block);
    let model = tool_row_model(tool_name, block, None, None);
    let title_key = match tool_name {
        "web_search" => "tool.title.webSearch",
        "web_fetch" => "tool.title.webFetch",
        _ => model.title_key,
    };
    let icon = if tool_name == "web_fetch" {
        "browse-outline"
    } else {
        "globe-outline"
    };
    let mut spec = ToolRowSpec::from_model(model, tool_name, icon, tr(t, title_key), t);
    let code = match block {
        ToolCallBlock::Result(result) => result.error.as_ref().map(|error| error.code.as_str()),
        ToolCallBlock::Running(_) => None,
    };
    if spec.model.state == ToolRowState::Error
        && tool_name == "web_fetch"
        && let Some(code) = code
        && let Some((_, key)) = WEB_FETCH_FAILURE_KEYS
            .iter()
            .find(|(candidate, _)| *candidate == code)
    {
        spec.error_summary = Some(tr(t, key));
    }
    spec.href = href;
    spec.card = web_card_model(block).map(ToolCardMaterial::Web);
    spec
}

/// Read-family assembly shared by `read` and `read_image`.
pub fn read_family_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    card: Option<ToolCardMaterial>,
    file_path_line: Option<usize>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let model = tool_row_model(tool_name, block, cwd, home);
    let mut spec = ToolRowSpec::from_model(
        model,
        tool_name,
        "browse-outline",
        tr(t, tool_title_key(tool_name)),
        t,
    );
    spec.body_raw = None;
    spec.open_file = true;
    spec.card = card;
    spec.file_path_line = file_path_line;
    spec
}

/// `read` row assembly.
pub fn read_row_spec(
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    read_family_row_spec(
        "read",
        block,
        cwd,
        home,
        read_card_model(block, cwd, home).map(ToolCardMaterial::Read),
        read_call_line(block),
        t,
    )
}

/// `read_image` row assembly.
pub fn read_image_row_spec(
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    read_family_row_spec(
        "read_image",
        block,
        cwd,
        home,
        image_card_model(block).map(ToolCardMaterial::Image),
        None,
        t,
    )
}

fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with("\\\\")
        || path.len() >= 3
            && path.as_bytes()[1] == b':'
            && matches!(path.as_bytes()[2], b'/' | b'\\')
}

fn complete_text(block: &ToolCallBlock, key: &str) -> Option<String> {
    let value = block
        .args()
        .complete(key)
        .then(|| block.args().text(key))
        .flatten()?;
    (!value.is_empty() && block.args().complete(key)).then_some(value)
}

fn relativize(path: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_string();
    };
    let cwd = cwd.trim_end_matches(['/', '\\']);
    if path == cwd {
        return ".".into();
    }
    for sep in ["/", "\\"] {
        if let Some(rest) = path.strip_prefix(&format!("{cwd}{sep}")) {
            return rest.to_string();
        }
    }
    path.to_string()
}

fn abbreviate_home(path: &str, home: Option<&str>) -> String {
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

fn short_path(path: &str, cwd: Option<&str>, home: Option<&str>) -> String {
    abbreviate_home(&relativize(path, cwd), home)
}

/// Office row derivation: title key, input/format summary, and openable input path.
pub fn office_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
) -> (&'static str, String, Option<String>) {
    let title_key = match tool_name {
        "office_render" => "tool.title.officeRender",
        "office_convert" => "tool.title.officeConvert",
        "office_recalculate" => "tool.title.officeRecalculate",
        _ => "tool.title.generic",
    };
    let input = complete_text(block, "input");
    let format = (tool_name != "office_render")
        .then(|| complete_text(block, "format"))
        .flatten();
    let summary = match (&input, &format) {
        (None, _) => String::new(),
        (Some(input), None) => short_path(input, cwd, home),
        (Some(input), Some(format)) => format!("{} → {format}", short_path(input, cwd, home)),
    };
    let recorded = match block {
        ToolCallBlock::Result(result) => result
            .meta
            .as_ref()
            .and_then(|meta| meta.get("path"))
            .and_then(Value::as_str)
            .filter(|path| is_absolute_workspace_path(path))
            .map(str::to_string),
        ToolCallBlock::Running(_) => None,
    };
    let file_path = recorded.or_else(|| input.filter(|input| is_absolute_workspace_path(input)));
    (title_key, summary, file_path)
}

fn extract_text_content(block: &ToolCallBlock) -> Option<String> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    let text = result
        .content
        .iter()
        .filter_map(|content| match content {
            crate::units::u127a::ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

/// Office file row assembly for render/convert/recalculate.
pub fn office_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let (title_key, summary, path) = office_row_model(tool_name, block, cwd, home);
    let row = tool_row_model(tool_name, block, cwd, home);
    let mut spec = ToolRowSpec::from_model(row, tool_name, "browse-outline", tr(t, title_key), t);
    spec.model.variant = ToolRowVariant::Read;
    spec.summary = summary;
    spec.body_raw = None;
    spec.output = if block.is_result() {
        extract_text_content(block)
    } else {
        spec.model.output.clone()
    };
    spec.open_file = true;
    spec.file_path = path;
    spec
}

/// Row summary split at the ellipsis boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowSummary {
    /// Truncatable summary text.
    pub text: String,
    /// Non-truncating extra active count.
    pub extra: usize,
}

/// Parse todo args and derive the row's split summary; malformed or
/// schema-invalid JSON falls back to the generic summary.
pub fn summarize_todo_args(
    args_raw: Option<&str>,
    t: &ConversationTranslate,
) -> Option<RowSummary> {
    let parsed: Value = serde_json::from_str(args_raw?).ok()?;
    if parsed.as_object().is_none() {
        return None;
    }
    let todos = parsed.get("todos")?.as_array()?;
    let todos = todos
        .iter()
        .map(PlanItemLike::from_value)
        .collect::<Option<Vec<_>>>()?;
    let summary = plan_summary(&todos);
    let head = tr_args(
        t,
        "todo.completed",
        &[
            ("done", summary.done.to_string()),
            ("total", summary.total.to_string()),
        ],
    );
    Some(RowSummary {
        text: match summary.active_content {
            Some(active) => format!("{head} · {active}"),
            None => head,
        },
        extra: summary.active_extra,
    })
}

/// Narrow cross-lane facade for the todo history store. It supplies the prior
/// whole-list baseline by call id; ownership and publication stay in the
/// todo-history migration unit.
pub trait TodoHistoryFacade {
    /// Return the recorded baseline for one call, when that call has one.
    fn baseline(&self, call_id: &str) -> Option<TodoBaseline>;
}

/// Todo row assembly using the exact injected history/session inputs of the
/// TypeScript component. `has_more` is the session window fact used to decide
/// whether an unavailable baseline is genuinely initial or merely truncated.
pub fn todo_row_spec_from_history(
    tool_name: &str,
    block: &ToolCallBlock,
    history: &dyn TodoHistoryFacade,
    has_more: bool,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let baseline = history.baseline(block.call_id());
    let diff = todo_diff_model(
        block,
        baseline.as_ref(),
        has_more,
        &todo_detail_translate(t),
    );
    todo_row_spec(tool_name, block, diff, t)
}

fn todo_detail_translate(t: &ConversationTranslate) -> crate::units::u127a::DetailTranslate {
    let t = t.clone();
    std::rc::Rc::new(move |key, args| t(key, args))
}

/// Todo row assembly. The diff details/summary are supplied by the todo-history
/// owner because the baseline is cross-call state outside this pure row input.
pub fn todo_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    diff: Option<(ToolDetailsModel, Option<String>)>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let model = tool_row_model(tool_name, block, None, None);
    let summary = summarize_todo_args(model.body_raw.as_deref(), t).unwrap_or(RowSummary {
        text: model.summary.clone(),
        extra: 0,
    });
    let mut spec = ToolRowSpec::from_model(
        model,
        tool_name,
        "checklist-outline",
        tr(t, tool_title_key(tool_name)),
        t,
    );
    spec.summary = summary.text;
    let mut suffix = Vec::new();
    if let Some((_, Some(diff_summary))) = &diff
        && !diff_summary.is_empty()
    {
        suffix.push(diff_summary.clone());
    }
    if summary.extra > 0 {
        suffix.push(format!("+{}", summary.extra));
    }
    spec.summary_suffix = (!suffix.is_empty()).then(|| suffix.join(" · "));
    spec.card = diff.map(|(details, _)| ToolCardMaterial::Details(Box::new(details)));
    spec
}

const AGENT_TOOLS: [&str; 9] = [
    "subagent",
    "subagent_fork",
    "list_subagent_models",
    "spawn_teammate",
    "list_agents",
    "send_message",
    "session_send_message",
    "interrupt_agent",
    "wait_agent",
];

/// Exact detail-row leading icon selection.
pub fn detail_icon(tool_name: &str) -> &'static str {
    if AGENT_TOOLS.contains(&tool_name) {
        "users-outline"
    } else if tool_name.starts_with("schedule_") {
        "clock-outline"
    } else if tool_name.ends_with("_goal") {
        "goal-outline"
    } else if tool_name.starts_with("cordis_") {
        "cordis-plugin-outline"
    } else if tool_name.starts_with("terminal_") {
        "code-outline"
    } else if tool_name.starts_with("session_") || tool_name == "lsp" {
        "search-outline"
    } else if tool_name.starts_with("job_") || tool_name.starts_with("team_task_") {
        "checklist-outline"
    } else if tool_name == "workflow" || tool_name == "ralph" {
        "branch-outline"
    } else {
        "agent-preset-outline"
    }
}

/// Read the streamed subagent description directly; old complete calls may use
/// their prompt instead.
pub fn subagent_summary(block: &ToolCallBlock) -> String {
    if let Some(description) = block.args().text("description") {
        let description = description.trim_start();
        if !description.is_empty() {
            return description.lines().next().unwrap_or("").to_string();
        }
    }
    if matches!(block, ToolCallBlock::Running(call) if call.preparing) {
        return String::new();
    }
    block
        .args()
        .text("prompt")
        .map(|prompt| prompt.trim_start().lines().next().unwrap_or("").to_string())
        .unwrap_or_default()
}

const LSP_TITLE_KEYS: [(&str, &str); 4] = [
    ("goToDefinition", "tool.title.findDefinition"),
    ("findReferences", "tool.title.findReferences"),
    ("goToImplementation", "tool.title.findImplementation"),
    ("hover", "tool.title.hoverSymbol"),
];

/// Narrow cross-lane facade for the compact details-card derivation. The
/// control/inspection/schedule detail model is owned by the adjacent card-model
/// migration unit; this trait is the exact input the row needs, no more.
pub trait DetailsCardModelFacade {
    /// Derive the card for one frozen block in one display locale.
    fn details_card_model(
        &self,
        block: &ToolCallBlock,
        t: &ConversationTranslate,
        locale: &str,
    ) -> Option<ToolDetailsModel>;
}

/// Details row assembly with the model resolved exactly where the TypeScript
/// component resolves it.
pub fn details_row_spec_resolved(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    resolver: &dyn DetailsCardModelFacade,
    locale: &str,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let details = resolver.details_card_model(block, t, locale);
    details_row_spec(tool_name, block, cwd, home, details, t)
}

/// Details row assembly. `details` is the output of the details-card model
/// seam (owned by the adjacent card-model migration unit); pass `None` for
/// malformed/unsupported results exactly as the component does.
pub fn details_row_spec(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
    details: Option<ToolDetailsModel>,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let model = tool_row_model(tool_name, block, cwd, home);
    let task_summary =
        (tool_name == "subagent" || tool_name == "subagent_fork").then(|| subagent_summary(block));
    let details = match (details, &task_summary) {
        (Some(mut details), Some(task)) => {
            details.summary = Some(task.clone());
            Some(details)
        }
        (details, _) => details,
    };
    let operation = (tool_name == "lsp")
        .then(|| parsed_tool_call(block))
        .flatten()
        .and_then(|call| {
            call.args
                .get("operation")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let title_key = operation
        .as_deref()
        .and_then(|operation| {
            LSP_TITLE_KEYS
                .iter()
                .find(|(candidate, _)| *candidate == operation)
                .map(|(_, key)| *key)
        })
        .unwrap_or_else(|| {
            if tool_name == "cordis_inspect" {
                let has_query =
                    parsed_tool_call(block).is_some_and(|call| call.args.contains_key("query"));
                if has_query {
                    "tool.title.queryRuntime"
                } else {
                    "tool.title.inspectProviders"
                }
            } else {
                model.title_key
            }
        });
    let is_wait = tool_name == "wait_agent";
    let mut spec = ToolRowSpec::from_model(
        model,
        tool_name,
        detail_icon(tool_name),
        tr(t, title_key),
        t,
    );
    if is_wait {
        spec.title = details
            .as_ref()
            .and_then(|details| details.summary.clone())
            .unwrap_or_else(|| tr(t, title_key));
        spec.summary = String::new();
    } else {
        spec.summary = task_summary
            .or_else(|| details.as_ref().and_then(|details| details.summary.clone()))
            .or_else(|| {
                details
                    .as_ref()
                    .and_then(|details| details.items.first())
                    .and_then(|item| item.title.clone())
            })
            .or_else(|| details.as_ref().and_then(|details| details.empty.clone()))
            .unwrap_or_else(|| spec.model.summary.clone());
    }
    spec.card = details.map(|details| ToolCardMaterial::Details(Box::new(details)));
    spec
}

/// Accessibility status copy of the standalone Bash row.
pub fn bash_state_status(state: ToolRowState, t: &ConversationTranslate) -> Option<String> {
    match state {
        ToolRowState::Preparing => Some(tr(t, "row.preparing")),
        ToolRowState::Running => Some(tr(t, "bash.running")),
        ToolRowState::Error => Some(tr(t, "bash.failed")),
        ToolRowState::Stopped => Some(tr(t, "bash.stopped")),
        ToolRowState::Ok => None,
    }
}

/// Standalone Bash row derivation, including the generic fallback decision.
pub struct BashRowModel {
    /// Shared row base.
    pub row: ToolRowModel,
    /// Effective error state after terminal exit interpretation.
    pub state: ToolRowState,
    /// Visually hidden lifecycle status.
    pub status: Option<String>,
    /// Terminal card and localized display copy when supported.
    pub terminal: Option<(
        TerminalCardModel,
        super::terminal::LocalizedTerminalCardModel,
    )>,
    /// Whether generic input/output is the expanded body.
    pub generic_body: bool,
    /// Formatted input visible when expanded.
    pub body: Option<String>,
    /// Collapsed normal summary.
    pub normal_summary: String,
    /// Exit capsule label.
    pub exit_label: Option<String>,
    /// Settlement line replacing normal summary.
    pub settlement_line: Option<String>,
    /// Whether the shimmer/running treatment is active.
    pub running: bool,
    /// Whether background launch input uses command-text rendering.
    pub background: bool,
}

impl Clone for BashRowModel {
    fn clone(&self) -> Self {
        Self {
            row: self.row.clone(),
            state: self.state,
            status: self.status.clone(),
            terminal: self.terminal.clone(),
            generic_body: self.generic_body,
            body: self.body.clone(),
            normal_summary: self.normal_summary.clone(),
            exit_label: self.exit_label.clone(),
            settlement_line: self.settlement_line.clone(),
            running: self.running,
            background: self.background,
        }
    }
}

impl std::fmt::Debug for BashRowModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BashRowModel")
            .field("row", &self.row)
            .field("state", &self.state)
            .field("status", &self.status)
            .field("terminal", &self.terminal)
            .field("generic_body", &self.generic_body)
            .field("body", &self.body)
            .field("normal_summary", &self.normal_summary)
            .field("exit_label", &self.exit_label)
            .field("settlement_line", &self.settlement_line)
            .field("running", &self.running)
            .field("background", &self.background)
            .finish()
    }
}

impl PartialEq for BashRowModel {
    fn eq(&self, other: &Self) -> bool {
        self.row == other.row
            && self.state == other.state
            && self.status == other.status
            && self.terminal == other.terminal
            && self.generic_body == other.generic_body
            && self.body == other.body
            && self.normal_summary == other.normal_summary
            && self.exit_label == other.exit_label
            && self.settlement_line == other.settlement_line
            && self.running == other.running
            && self.background == other.background
    }
}

impl Eq for BashRowModel {}

/// Derive the standalone Bash sample row exactly.
pub fn bash_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
    t: &ConversationTranslate,
) -> BashRowModel {
    let model = tool_row_model(tool_name, block, None, None);
    let terminal_model = if is_spilled_shell_call(block) {
        None
    } else {
        terminal_card_model(block, session_cwd)
    };
    let terminal = terminal_model
        .as_ref()
        .map(|terminal| (terminal.clone(), localize_terminal_card_model(terminal, t)));
    let state = if model.state == ToolRowState::Ok
        && terminal_model.as_ref().is_some_and(terminal_failed)
    {
        ToolRowState::Error
    } else {
        model.state
    };
    let status = bash_state_status(state, t);
    let background = is_background_shell_call(block);
    let generic_body = terminal.is_none()
        && (model.state == ToolRowState::Error
            || is_settled_persistent_shell_call(block)
            || is_spilled_shell_call(block)
            || background)
        && (model.body_raw.is_some() || model.output.is_some());
    let body = if generic_body {
        model
            .body_raw
            .as_deref()
            .and_then(|raw| crate::units::u127a::format_tool_body(model.variant, raw))
    } else {
        None
    };
    let normal_summary = terminal
        .as_ref()
        .and_then(|(_, localized)| localized.description.clone())
        .unwrap_or_else(|| model.summary.clone());
    let exit_label = terminal_exit_label(terminal_model.as_ref(), t);
    let settlement_line = if exit_label.is_some() {
        None
    } else if state == ToolRowState::Error {
        Some(
            model
                .error_summary
                .clone()
                .unwrap_or_else(|| normal_summary.clone()),
        )
    } else if state == ToolRowState::Stopped {
        Some(tr(t, "bash.stopped"))
    } else {
        None
    };
    BashRowModel {
        running: matches!(state, ToolRowState::Running | ToolRowState::Preparing),
        row: model,
        state,
        status,
        terminal,
        generic_body,
        body,
        normal_summary,
        exit_label,
        settlement_line,
        background,
    }
}

/// Ask row assembly as a generic spec; the question card itself is produced by
/// the exact state machine in `ask`.
pub fn ask_row_spec(
    call_id: &str,
    tool_name: &str,
    block: &ToolCallBlock,
    projection: &AskQuestionProjectionSnapshot,
    t: &ConversationTranslate,
) -> ToolRowSpec {
    let base = tool_row_model(tool_name, block, None, None);
    let ask = ask_question_row_model(call_id, tool_name, block, projection, t);
    let mut spec = ToolRowSpec::from_model(
        base,
        tool_name,
        "question-outline",
        tr(t, tool_title_key(tool_name)),
        t,
    );
    spec.state = ask.state;
    spec.summary = ask.summary;
    spec.body_raw = ask
        .generic_body
        .then(|| spec.model.body_raw.clone())
        .flatten();
    spec.output = ask
        .generic_body
        .then(|| spec.model.output.clone())
        .flatten();
    spec.card = ask.transcript.map(ToolCardMaterial::AskQuestion);
    spec.row_action = ask.action;
    spec.row_action_label = ask.action_label;
    spec
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::units::u127a::{RunningToolCall, ToolArgs, ToolCallBlock};

    use super::*;

    fn translator() -> ConversationTranslate {
        Rc::new(|key, args| {
            if args.is_empty() {
                key.to_string()
            } else {
                let pairs = args
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{key}({pairs})")
            }
        })
    }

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

    #[test]
    fn file_mutation_content_size_uses_decoded_utf16_ceiling() {
        let args = serde_json::json!({"file_path":"/w/a","content":"a".repeat(1025)}).to_string();
        assert_eq!(content_kilobytes(&started("write", &args)), Some(2));
        let emoji = serde_json::json!({"file_path":"/w/a","content":"💻"}).to_string();
        assert_eq!(content_kilobytes(&started("write", &emoji)), Some(1));
        assert_eq!(
            content_kilobytes(&started("write", r#"{"file_path":"/w/a"}"#)),
            None
        );
        // An invalid escape is present-but-incomplete: it contributes zero
        // decoded characters while completed sibling fields still count.
        assert_eq!(
            content_kilobytes(&started(
                "edit",
                r#"{"content":"abc","old_string":"\q","new_string":""}"#,
            )),
            Some(1),
        );
    }

    #[test]
    fn todo_summary_keeps_parallel_extra_outside_text() {
        let args = serde_json::json!({"todos":[
            {"content":"done","status":"completed"},
            {"content":"one","status":"in_progress"},
            {"content":"two","status":"in_progress"}
        ]})
        .to_string();
        let summary = summarize_todo_args(Some(&args), &translator()).unwrap();
        assert_eq!(summary.text, "todo.completed(done=1,total=3) · one");
        assert_eq!(summary.extra, 1);
        assert!(summarize_todo_args(Some("{"), &translator()).is_none());
    }

    #[test]
    fn office_model_names_input_and_conversion_format() {
        let block = started(
            "office_convert",
            r#"{"input":"/w/report.docx","format":"pdf"}"#,
        );
        let (title, summary, path) = office_row_model("office_convert", &block, Some("/w"), None);
        assert_eq!(title, "tool.title.officeConvert");
        assert_eq!(summary, "report.docx → pdf");
        assert_eq!(path.as_deref(), Some("/w/report.docx"));
    }

    #[test]
    fn detail_icon_matches_wire_family_order() {
        assert_eq!(detail_icon("subagent_fork"), "users-outline");
        assert_eq!(detail_icon("schedule_list"), "clock-outline");
        assert_eq!(detail_icon("create_goal"), "goal-outline");
        assert_eq!(detail_icon("cordis_inspect"), "cordis-plugin-outline");
        assert_eq!(detail_icon("terminal_read"), "code-outline");
        assert_eq!(detail_icon("lsp"), "search-outline");
        assert_eq!(detail_icon("team_task_list"), "checklist-outline");
        assert_eq!(detail_icon("workflow"), "branch-outline");
        assert_eq!(detail_icon("other"), "agent-preset-outline");
    }

    #[test]
    fn web_transport_failure_codes_are_closed() {
        assert!(is_fetch_failure_code("WEB_FETCH_DNS_FAILED"));
        assert!(is_fetch_failure_code("WEB_FETCH_NETWORK_ERROR"));
        assert!(!is_fetch_failure_code("WEB_FETCH_HTTP_ERROR"));
    }

    #[test]
    fn subagent_summary_prefers_first_description_line() {
        let block = started(
            "subagent",
            r#"{"description":"  first\nsecond","prompt":"prompt"}"#,
        );
        assert_eq!(subagent_summary(&block), "first");
    }
}

/// Specialized row implementation identity for integration with the native
/// keyed `tool.call.toolview` slot registry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpecializedToolviewKind {
    /// Standalone Bash sample row.
    Bash,
    /// ask_user_question row.
    AskQuestion,
    /// Todo write row.
    Todo,
    /// File mutation row.
    FileMutation,
    /// Read row.
    Read,
    /// Read image row.
    ReadImage,
    /// Office row.
    Office,
    /// Search row.
    Search,
    /// Web row.
    Web,
    /// Details row.
    Details,
}

/// One exact keyed toolview registration. `locale` is always the TypeScript
/// registration's `conversation` namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ToolviewRegistration {
    /// Wire tool key.
    pub key: &'static str,
    /// Specialized implementation.
    pub kind: SpecializedToolviewKind,
    /// Locale namespace (`conversation` in the source registration).
    pub locale: &'static str,
}

const fn registration(key: &'static str, kind: SpecializedToolviewKind) -> ToolviewRegistration {
    ToolviewRegistration {
        key,
        kind,
        locale: "conversation",
    }
}

/// Exact keyed registrations owned by this migration unit, in source order.
pub const TOOLVIEW_REGISTRATIONS: &[ToolviewRegistration] = &[
    registration("bash", SpecializedToolviewKind::Bash),
    registration("ask_user_question", SpecializedToolviewKind::AskQuestion),
    registration("todo_write", SpecializedToolviewKind::Todo),
    registration("apply_patch", SpecializedToolviewKind::FileMutation),
    registration("edit", SpecializedToolviewKind::FileMutation),
    registration("write", SpecializedToolviewKind::FileMutation),
    registration("read", SpecializedToolviewKind::Read),
    registration("read_image", SpecializedToolviewKind::ReadImage),
    registration("office_render", SpecializedToolviewKind::Office),
    registration("office_convert", SpecializedToolviewKind::Office),
    registration("office_recalculate", SpecializedToolviewKind::Office),
    registration("grep", SpecializedToolviewKind::Search),
    registration("glob", SpecializedToolviewKind::Search),
    registration("web_search", SpecializedToolviewKind::Web),
    registration("web_fetch", SpecializedToolviewKind::Web),
    registration("create_goal", SpecializedToolviewKind::Details),
    registration("get_goal", SpecializedToolviewKind::Details),
    registration("update_goal", SpecializedToolviewKind::Details),
    registration("schedule_create", SpecializedToolviewKind::Details),
    registration("schedule_list", SpecializedToolviewKind::Details),
    registration("schedule_view", SpecializedToolviewKind::Details),
    registration("schedule_edit", SpecializedToolviewKind::Details),
    registration("schedule_delete", SpecializedToolviewKind::Details),
    registration("schedule_update", SpecializedToolviewKind::Details),
    registration("cordis_inspect", SpecializedToolviewKind::Details),
    registration("cordis_inspect_list", SpecializedToolviewKind::Details),
    registration("cordis_inspect_query", SpecializedToolviewKind::Details),
    registration("cordis_inspect_self", SpecializedToolviewKind::Details),
    registration("workflow", SpecializedToolviewKind::Details),
    registration("ralph", SpecializedToolviewKind::Details),
    registration("session_event_read", SpecializedToolviewKind::Details),
    registration("session_event_search", SpecializedToolviewKind::Details),
    registration("session_event_trace", SpecializedToolviewKind::Details),
    registration("session_search", SpecializedToolviewKind::Details),
    registration("session_trace", SpecializedToolviewKind::Details),
    registration("list_subagent_models", SpecializedToolviewKind::Details),
    registration("subagent", SpecializedToolviewKind::Details),
    registration("subagent_fork", SpecializedToolviewKind::Details),
    registration("list_agents", SpecializedToolviewKind::Details),
    registration("send_message", SpecializedToolviewKind::Details),
    registration("session_send_message", SpecializedToolviewKind::Details),
    registration("interrupt_agent", SpecializedToolviewKind::Details),
    registration("job_list", SpecializedToolviewKind::Details),
    registration("job_output", SpecializedToolviewKind::Details),
    registration("job_kill", SpecializedToolviewKind::Details),
    registration("terminal_open", SpecializedToolviewKind::Details),
    registration("terminal_read", SpecializedToolviewKind::Details),
    registration("terminal_list", SpecializedToolviewKind::Details),
    registration("terminal_signal", SpecializedToolviewKind::Details),
    registration("terminal_close", SpecializedToolviewKind::Details),
    registration("lsp", SpecializedToolviewKind::Details),
    registration("spawn_teammate", SpecializedToolviewKind::Details),
    registration("team_task_create", SpecializedToolviewKind::Details),
    registration("team_task_get", SpecializedToolviewKind::Details),
    registration("team_task_update", SpecializedToolviewKind::Details),
    registration("team_task_list", SpecializedToolviewKind::Details),
    registration("wait_agent", SpecializedToolviewKind::Details),
];
