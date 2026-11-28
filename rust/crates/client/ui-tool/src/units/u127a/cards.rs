//! Pure structured card derivations from raw Tool call and result fields.

use crate::units::u127a::regexlite::Regex;
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u127a::details::has_spill_notice;
use crate::units::u127a::types::{
    ToolCallBlock, TranslateFn, display_workspace_path, is_absolute_workspace_path,
    parsed_tool_call, recorded_absolute_path, resolve_workspace_path, single_result_text, tr, trp,
};

/// Room for a path, one removed/added pair, and three context lines on each side.
pub const CHAT_DIFF_MAX_LINES: usize = 9;
/// Content lines the chat row's resident read body shows before collapsing the middle.
pub const CHAT_READ_MAX_LINES: usize = 8;
/// Result rows retained in a Chat card before its middle collapses.
pub const CHAT_SEARCH_MAX_LINES: usize = 8;
/// Terminal output lines retained in a Chat card before its middle collapses.
pub const CHAT_TERMINAL_MAX_LINES: usize = 8;

/// One file diff hunk retained in result metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

/// Diff-card props this derivation owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffCardModel {
    pub card: DiffCardProps,
}

/// Nested primitive props, kept as their own object as in the source model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffCardProps {
    pub diffs: Vec<DiffHunk>,
}

fn narrow_diffs(diffs: &Value) -> Option<Vec<DiffHunk>> {
    let diffs = diffs.as_array()?;
    if diffs.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for hunk in diffs {
        let record = hunk.as_object()?;
        let path = record.get("path")?.as_str()?.to_string();
        let old_value = record.get("oldText")?;
        let old_text = if old_value.is_null() {
            None
        } else {
            Some(old_value.as_str()?.to_string())
        };
        let new_text = record.get("newText")?.as_str()?.to_string();
        out.push(DiffHunk {
            path,
            old_text,
            new_text,
        });
    }
    Some(out)
}

struct IntendedDiff {
    tool: &'static str,
    diff: DiffHunk,
}

fn intended_diff(block: &ToolCallBlock) -> Option<IntendedDiff> {
    let (name, args) = parsed_tool_call(block)?;
    if name == "str_replace_editor" {
        let command = args.get("command").and_then(Value::as_str);
        let path = args.get("path").and_then(Value::as_str)?;
        if path.trim().is_empty() {
            return None;
        }
        if command == Some("create") {
            let file_text = match args.get("file_text") {
                None => None,
                Some(value) => Some(value.as_str()?.to_string()),
            };
            return Some(IntendedDiff {
                tool: "str_replace_editor",
                diff: DiffHunk {
                    path: path.to_string(),
                    old_text: None,
                    new_text: file_text.unwrap_or_default(),
                },
            });
        }
        if command == Some("str_replace") {
            let old_text = match args.get("old_str") {
                None => None,
                Some(value) => Some(value.as_str()?.to_string()),
            };
            let new_text = match args.get("new_str") {
                None => None,
                Some(value) => Some(value.as_str()?.to_string()),
            };
            return Some(IntendedDiff {
                tool: "str_replace_editor",
                diff: DiffHunk {
                    path: path.to_string(),
                    old_text,
                    new_text: new_text.unwrap_or_default(),
                },
            });
        }
        return None;
    }
    let path = args.get("file_path").and_then(Value::as_str)?;
    if path.trim().is_empty() {
        return None;
    }
    if name == "write" {
        let content = args.get("content").and_then(Value::as_str)?;
        return Some(IntendedDiff {
            tool: "write",
            diff: DiffHunk {
                path: path.to_string(),
                old_text: None,
                new_text: content.to_string(),
            },
        });
    }
    if name != "edit" {
        return None;
    }
    let old_text = args.get("old_string").and_then(Value::as_str)?;
    let new_text = args.get("new_string").and_then(Value::as_str)?;
    if let Some(replace_all) = args.get("replace_all") {
        if !replace_all.is_boolean() {
            return None;
        }
    }
    Some(IntendedDiff {
        tool: "edit",
        diff: DiffHunk {
            path: path.to_string(),
            old_text: (!old_text.is_empty()).then(|| old_text.to_string()),
            new_text: new_text.to_string(),
        },
    })
}

enum AppliedDiffs {
    Diffs(Vec<DiffHunk>),
    Empty,
}

fn applied_diffs(meta: Option<&Value>) -> Option<AppliedDiffs> {
    let record = meta?.as_object()?;
    let diffs = record.get("diffs")?;
    let array = diffs.as_array()?;
    if array.is_empty() {
        return Some(AppliedDiffs::Empty);
    }
    narrow_diffs(diffs).map(AppliedDiffs::Diffs)
}

/// Derive running or applied file-mutation diffs.
pub fn diff_card_model(block: &ToolCallBlock) -> Option<DiffCardModel> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let intended = intended_diff(block);
    if intended.is_none() {
        let result = block.result()?;
        if result.is_error {
            return None;
        }
        return match applied_diffs(result.meta.as_ref()) {
            Some(AppliedDiffs::Diffs(diffs)) => Some(DiffCardModel {
                card: DiffCardProps { diffs },
            }),
            _ => None,
        };
    }
    let intended = intended?;
    if !block.is_result() {
        return Some(DiffCardModel {
            card: DiffCardProps {
                diffs: vec![intended.diff],
            },
        });
    }
    if intended.tool == "str_replace_editor" {
        return None;
    }
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    match applied_diffs(result.meta.as_ref()) {
        None | Some(AppliedDiffs::Empty) => {
            if intended.tool == "write" {
                Some(DiffCardModel {
                    card: DiffCardProps {
                        diffs: vec![intended.diff],
                    },
                })
            } else {
                None
            }
        }
        Some(AppliedDiffs::Diffs(diffs)) => {
            let recorded = recorded_absolute_path(result.meta.as_ref(), "path");
            Some(DiffCardModel {
                card: DiffCardProps {
                    diffs: diffs
                        .into_iter()
                        .map(|mut diff| {
                            if Some(&diff.path) == recorded.as_ref() {
                                diff.path = intended.diff.path.clone();
                            }
                            diff
                        })
                        .collect(),
                },
            })
        }
    }
}

/// One numbered line retained by the read primitive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadBlockLine {
    pub number: usize,
    pub text: String,
}

/// Read-card props owned by this derivation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadCardModel {
    pub label: String,
    pub lines: Vec<ReadBlockLine>,
    pub total_lines: usize,
    pub lang: Option<String>,
}

struct ReadMeta {
    path: String,
    offset: usize,
    lines: Vec<ReadBlockLine>,
    total_lines: usize,
    lang: Option<String>,
}

fn positive_integer(value: &Value) -> Option<usize> {
    let number = value.as_u64()?;
    (number >= 1).then_some(number as usize)
}

fn valid_read_call(block: &ToolCallBlock) -> bool {
    let Some((name, args)) = parsed_tool_call(block) else {
        return false;
    };
    if name != "read" {
        return false;
    }
    let valid_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .is_some_and(|path| !path.trim().is_empty());
    let valid_offset = args
        .get("offset")
        .is_none_or(|value| positive_integer(value).is_some());
    let valid_limit = args
        .get("limit")
        .is_none_or(|value| positive_integer(value).is_some());
    valid_path && valid_offset && valid_limit
}

fn read_meta(meta: Option<&Value>) -> Option<ReadMeta> {
    let record = meta?.as_object()?;
    let path = record.get("path")?.as_str()?.to_string();
    let offset = positive_integer(record.get("offset")?)?;
    let total_lines = record.get("totalLines")?.as_u64()? as usize;
    let lines_value = record.get("lines")?.as_array()?;
    let lang = match record.get("lang") {
        None => None,
        Some(value) => Some(value.as_str()?.to_string()),
    };
    let mut narrowed = Vec::new();
    let mut previous = offset - 1;
    for line in lines_value {
        let object = line.as_object()?;
        let number = positive_integer(object.get("number")?)?;
        if number <= previous || number > total_lines {
            return None;
        }
        let text = object.get("text")?.as_str()?.to_string();
        previous = number;
        narrowed.push(ReadBlockLine { number, text });
    }
    Some(ReadMeta {
        path,
        offset,
        lines: narrowed,
        total_lines,
        lang,
    })
}

/// The one-based line one `read` call was about, from its arguments.
pub fn read_call_line(block: &ToolCallBlock) -> Option<usize> {
    if !valid_read_call(block) {
        return None;
    }
    let (_, args) = parsed_tool_call(block)?;
    positive_integer(args.get("offset")?)
}

/// Derive a settled root read card after validating persisted metadata.
pub fn read_card_model(
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
    home: Option<&str>,
) -> Option<ReadCardModel> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let result = block.result()?;
    if result.is_error || !valid_read_call(block) {
        return None;
    }
    let meta = read_meta(result.meta.as_ref())?;
    let text = single_result_text(result)?;
    let pattern =
        Regex::new(r"^<path>[^\n]*</path>\n<type>file</type>\n<content>\n([\s\S]*)\n</content>$")
            .ok()?;
    let body = pattern.captures(text)?.get(1)?.as_str();
    let _ = body;
    let _ = meta.offset;
    Some(ReadCardModel {
        label: display_workspace_path(&meta.path, session_cwd, home),
        lines: meta.lines,
        total_lines: meta.total_lines,
        lang: meta.lang,
    })
}

/// One match in a search file group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub line_number: usize,
    pub line: String,
}

/// One file group in a grep result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFileGroup {
    pub path: String,
    pub matches: Vec<SearchMatch>,
}

/// Locale-neutral search primitive props.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchCardProps {
    Matches {
        files: Vec<SearchFileGroup>,
        truncated: bool,
        total: usize,
    },
    Paths {
        paths: Vec<String>,
        truncated: bool,
        total: usize,
    },
}

/// Search-card props plus an optional locator for a capped full result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchCardModel {
    pub card: SearchCardProps,
    pub recovery: Option<String>,
}

fn valid_include(include: &str) -> bool {
    if include.trim().is_empty() || include.starts_with('!') {
        return false;
    }
    let mut brace_depth = 0_i32;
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

fn valid_search_call(block: &ToolCallBlock) -> Option<&'static str> {
    let (name, args) = parsed_tool_call(block)?;
    let pattern = args.get("pattern").and_then(Value::as_str)?;
    if name == "grep" && pattern.is_empty() {
        return None;
    }
    if name == "glob" && pattern.trim().is_empty() {
        return None;
    }
    if name != "grep" && name != "glob" {
        return None;
    }
    if let Some(path) = args.get("path") {
        if path.as_str().is_none_or(|path| path.trim().is_empty()) {
            return None;
        }
    }
    if name == "grep" {
        if let Some(include) = args.get("include") {
            if include != "" {
                let include = include.as_str()?;
                if !valid_include(include) {
                    return None;
                }
            }
        }
    }
    Some(if name == "grep" { "grep" } else { "glob" })
}

fn search_files(value: &Value) -> Option<Vec<SearchFileGroup>> {
    let files = value.as_array()?;
    let mut out = Vec::new();
    for file in files {
        let record = file.as_object()?;
        let path = record.get("path")?.as_str()?.to_string();
        let matches = record.get("matches")?.as_array()?;
        let mut narrowed = Vec::new();
        for found in matches {
            let found = found.as_object()?;
            let line_number = positive_integer(found.get("lineNumber")?)?;
            let line = found.get("line")?.as_str()?.to_string();
            narrowed.push(SearchMatch { line_number, line });
        }
        out.push(SearchFileGroup {
            path,
            matches: narrowed,
        });
    }
    Some(out)
}

fn flatten_content(blocks: &[crate::units::u127a::types::ToolContentBlock]) -> Option<String> {
    let text = blocks
        .iter()
        .filter(|block| block.kind == "text")
        .filter_map(|block| block.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

/// Derive a settled root grep/glob card from persisted metadata.
pub fn search_card_model(block: &ToolCallBlock) -> Option<SearchCardModel> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    let tool = valid_search_call(block)?;
    let meta = result.meta.as_ref()?.as_object()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    let total = meta.get("total")?.as_u64()? as usize;
    let recovery = if truncated {
        flatten_content(&result.content)
    } else {
        None
    };
    if tool == "grep" {
        if meta.get("shape").and_then(Value::as_str) != Some("matches") {
            return None;
        }
        let files = search_files(meta.get("files")?)?;
        return Some(SearchCardModel {
            recovery,
            card: SearchCardProps::Matches {
                files,
                truncated,
                total,
            },
        });
    }
    if meta.get("shape").and_then(Value::as_str) != Some("paths") {
        return None;
    }
    let paths = meta
        .get("paths")?
        .as_array()?
        .iter()
        .map(|path| path.as_str().map(ToOwned::to_owned))
        .collect::<Option<Vec<_>>>()?;
    Some(SearchCardModel {
        recovery,
        card: SearchCardProps::Paths {
            paths,
            truncated,
            total,
        },
    })
}

/// One web source retained in web_search metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSource {
    pub url: String,
    pub title: Option<String>,
    pub snippet: Option<String>,
    pub published_at: Option<String>,
}

/// Web-card data owned by the presenter.
#[derive(Clone, Debug, PartialEq)]
pub enum WebCardModelProps {
    Search {
        answer: Option<String>,
        sources: Vec<WebSource>,
        truncated: bool,
    },
    Fetch {
        url: String,
        status_code: i64,
        truncated: bool,
    },
}

fn valid_web_call(block: &ToolCallBlock) -> Option<&'static str> {
    let (name, args) = parsed_tool_call(block)?;
    if name == "web_search" {
        let queries = args.get("queries")?.as_array()?;
        if queries.is_empty()
            || !queries
                .iter()
                .all(|query| query.as_str().is_some_and(|query| !query.trim().is_empty()))
        {
            return None;
        }
        return Some("web_search");
    }
    if name == "web_fetch" {
        let valid = args
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|url| !url.trim().is_empty());
        return valid.then_some("web_fetch");
    }
    None
}

fn web_sources(value: &Value) -> Option<Vec<WebSource>> {
    let sources = value.as_array()?;
    let mut out = Vec::new();
    for source in sources {
        let record = source.as_object()?;
        let url = record.get("url")?.as_str()?.to_string();
        let title = match record.get("title") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        let snippet = match record.get("snippet") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        let published_at = match record.get("publishedAt") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        out.push(WebSource {
            url,
            title,
            snippet,
            published_at,
        });
    }
    Some(out)
}

/// Derive a settled root web-search or web-fetch card from persisted metadata.
pub fn web_card_model(block: &ToolCallBlock) -> Option<WebCardModelProps> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    let tool = valid_web_call(block)?;
    let meta = result.meta.as_ref()?.as_object()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    if tool == "web_search" {
        let sources = web_sources(meta.get("sources")?)?;
        let answer = match meta.get("answer") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        return Some(WebCardModelProps::Search {
            answer,
            sources,
            truncated,
        });
    }
    let url = meta.get("url")?.as_str()?.to_string();
    let status_code = meta.get("statusCode")?.as_i64()?;
    Some(WebCardModelProps::Fetch {
        url,
        status_code,
        truncated,
    })
}

/// Read the openable URL of a web_fetch call from its arguments.
pub fn web_fetch_href(block: &ToolCallBlock) -> Option<String> {
    let (name, args) = parsed_tool_call(block)?;
    if name != "web_fetch" {
        return None;
    }
    let url = args.get("url")?.as_str()?;
    (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_string())
}

/// One validated durable image attachment reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub media_type: String,
    pub bytes: usize,
    pub width: usize,
    pub height: usize,
    pub name: Option<String>,
    pub original_dimensions: Option<ImageDimensions>,
}

/// Pixel dimensions of an attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageDimensions {
    pub width: usize,
    pub height: usize,
}

/// One image contribution in result order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCardImage {
    pub attachment: ImageAttachmentRef,
}

/// Image-card material one settled call contributes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCardModel {
    pub path: String,
    pub images: Vec<ImageCardImage>,
    pub extra_text: Option<String>,
}

fn image_meta(meta: Option<&Value>) -> Option<String> {
    let path = meta?.as_object()?.get("path")?.as_str()?;
    (!path.is_empty()).then(|| path.to_string())
}

fn positive_strict_integer(value: &Value) -> Option<usize> {
    let number = value.as_u64()?;
    (number > 0).then_some(number as usize)
}

fn image_references(
    content: &[crate::units::u127a::types::ToolContentBlock],
) -> Option<Vec<ImageAttachmentRef>> {
    let mut refs = Vec::new();
    for part in content {
        if part.kind != "image" {
            continue;
        }
        let attachment = part.attachment.as_ref()?.as_object()?;
        let attachment_id = attachment.get("attachmentId")?.as_str()?;
        if attachment_id.is_empty() {
            return None;
        }
        let media_type = attachment.get("mediaType")?.as_str()?;
        if !matches!(
            media_type,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) {
            return None;
        }
        let bytes = positive_strict_integer(attachment.get("bytes")?)?;
        let width = positive_strict_integer(attachment.get("width")?)?;
        let height = positive_strict_integer(attachment.get("height")?)?;
        let name = match attachment.get("name") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        let original_dimensions = match attachment.get("originalDimensions") {
            None => None,
            Some(value) => {
                let object = value.as_object()?;
                Some(ImageDimensions {
                    width: positive_strict_integer(object.get("width")?)?,
                    height: positive_strict_integer(object.get("height")?)?,
                })
            }
        };
        refs.push(ImageAttachmentRef {
            attachment_id: attachment_id.to_string(),
            media_type: media_type.to_string(),
            bytes,
            width,
            height,
            name,
            original_dimensions,
        });
    }
    (!refs.is_empty()).then_some(refs)
}

fn image_envelope(text: &str) -> bool {
    Regex::new(r"^<path>[^\n]*</path>\n<type>image</type>\n<content>\n[\s\S]*\n</content>$")
        .is_ok_and(|pattern| pattern.is_match(text))
}

fn extra_texts(content: &[crate::units::u127a::types::ToolContentBlock]) -> Option<String> {
    let parts: Vec<&str> = content
        .iter()
        .filter(|part| part.kind == "text")
        .filter_map(|part| part.text.as_deref())
        .filter(|text| !image_envelope(text))
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn fully_rendered(content: &[crate::units::u127a::types::ToolContentBlock]) -> bool {
    content
        .iter()
        .all(|part| part.kind == "image" || (part.kind == "text" && part.text.is_some()))
}

/// Derive a settled image card after validating call, metadata, and envelope.
pub fn image_card_model(block: &ToolCallBlock) -> Option<ImageCardModel> {
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    let (name, args) = parsed_tool_call(block)?;
    if name != "read_image" {
        return None;
    }
    let file_path = args.get("file_path").and_then(Value::as_str)?;
    if file_path.trim().is_empty() {
        return None;
    }
    let meta_path = image_meta(result.meta.as_ref());
    let path =
        meta_path.or_else(|| (result.parent_call_id.is_some()).then(|| file_path.to_string()))?;
    if !fully_rendered(&result.content) {
        return None;
    }
    let refs = image_references(&result.content)?;
    if !result
        .content
        .iter()
        .any(|part| part.kind == "text" && part.text.as_deref().is_some_and(image_envelope))
    {
        return None;
    }
    Some(ImageCardModel {
        path,
        images: refs
            .into_iter()
            .map(|attachment| ImageCardImage { attachment })
            .collect(),
        extra_text: extra_texts(&result.content),
    })
}

/// The Office row's tool title, path summary, and openable input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficeRowModel {
    pub title_key: String,
    pub summary: String,
    pub file_path: Option<String>,
}

fn complete_text(block: &ToolCallBlock, key: &str) -> Option<String> {
    let value = if block.args().complete(key) {
        block.args().text(key)
    } else {
        None
    }?;
    (!value.is_empty() && block.args().complete(key)).then_some(value)
}

/// Derive an Office row from wire values.
pub fn office_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
) -> OfficeRowModel {
    let title_key = match tool_name {
        "office_render" => "tool.title.officeRender",
        "office_convert" => "tool.title.officeConvert",
        "office_recalculate" => "tool.title.officeRecalculate",
        _ => "tool.title.generic",
    };
    let input = complete_text(block, "input");
    let format = if tool_name == "office_render" {
        None
    } else {
        complete_text(block, "format")
    };
    let short = |path: &str| display_workspace_path(path, cwd, home);
    let summary = match (&input, &format) {
        (None, _) => String::new(),
        (Some(input), None) => short(input),
        (Some(input), Some(format)) => format!("{} → {}", short(input), format),
    };
    let recorded = block
        .result()
        .and_then(|result| recorded_absolute_path(result.meta.as_ref(), "path"));
    let file_path = recorded.or_else(|| {
        input
            .as_deref()
            .filter(|input| is_absolute_workspace_path(input))
            .map(ToOwned::to_owned)
    });
    OfficeRowModel {
        title_key: title_key.to_string(),
        summary,
        file_path,
    }
}

/// Full localized terminal primitive labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalBlockLabels {
    pub no_exit_code: String,
    pub running: String,
    pub failed: String,
    pub done: String,
    pub copy: String,
    pub copied: String,
    pub no_output: String,
    pub collapse_aria: String,
    pub collapse: String,
}

/// Build static TerminalBlock display copy from the conversation locale seat.
pub fn terminal_block_labels(t: &TranslateFn<'_>) -> TerminalBlockLabels {
    TerminalBlockLabels {
        no_exit_code: tr(t, "terminal.noExitCode"),
        running: tr(t, "terminal.running"),
        failed: tr(t, "terminal.failed"),
        done: tr(t, "terminal.done"),
        copy: tr(t, "copy"),
        copied: tr(t, "copied"),
        no_output: tr(t, "terminal.noOutput"),
        collapse_aria: tr(t, "terminal.collapseAria"),
        collapse: tr(t, "collapse"),
    }
}

/// Locale-neutral terminal primitive props.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalCardProps {
    pub cwd: Option<String>,
    pub output: Option<String>,
    pub exit_code: Option<Option<i64>>,
    pub signal: Option<String>,
    pub running: bool,
    pub background: Option<bool>,
}

/// Semantic terminal command copy.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalCopy {
    Shell {
        command: String,
        description: Option<String>,
    },
    TerminalSend {
        text: String,
        session_id: String,
    },
}

/// Terminal-card model owned by the presenter.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalCardModel {
    pub card: TerminalCardProps,
    pub copy: TerminalCopy,
}

/// Localized terminal card ready for rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalizedTerminalCardModel {
    pub command: String,
    pub card: TerminalCardProps,
    pub description: Option<String>,
}

/// Resolve locale-owned `terminal_send` copy while preserving shell commands verbatim.
pub fn localize_terminal_card_model(
    model: &TerminalCardModel,
    t: &TranslateFn<'_>,
) -> LocalizedTerminalCardModel {
    match &model.copy {
        TerminalCopy::Shell {
            command,
            description,
        } => LocalizedTerminalCardModel {
            command: command.clone(),
            card: model.card.clone(),
            description: description.clone(),
        },
        TerminalCopy::TerminalSend { text, session_id } => LocalizedTerminalCardModel {
            command: if text.is_empty() {
                tr(t, "terminal.sendInput")
            } else {
                text.clone()
            },
            card: model.card.clone(),
            description: Some(trp(
                t,
                "terminal.session",
                &[("sessionId", session_id.clone())],
            )),
        },
    }
}

/// True when a settled terminal card reports a failing exit.
pub fn terminal_failed(model: &TerminalCardModel) -> bool {
    !model.card.running
        && (model
            .card
            .exit_code
            .flatten()
            .is_some_and(|exit_code| exit_code != 0)
            || model.card.signal.is_some())
}

/// Localize a settled foreground command's exit status without inventing a code.
pub fn terminal_exit_label(
    model: Option<&TerminalCardModel>,
    t: &TranslateFn<'_>,
) -> Option<String> {
    let model = model?;
    if model.card.background == Some(true) || !terminal_failed(model) {
        return None;
    }
    if let Some(signal) = &model.card.signal {
        return Some(trp(t, "terminal.signal", &[("signal", signal.clone())]));
    }
    match model.card.exit_code {
        Some(Some(code)) => Some(trp(t, "terminal.exitCode", &[("code", code.to_string())])),
        Some(None) | None => Some(tr(t, "terminal.noExitCode")),
    }
}

fn collapse_path_body(body: &str, rooted: bool, separator: char) -> String {
    let mut kept: Vec<&str> = Vec::new();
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
    kept.join(&separator.to_string())
}

fn normalize_segments(path: &str) -> String {
    if !path
        .split(['/', '\\'])
        .any(|segment| segment == "." || segment == "..")
    {
        return path.to_string();
    }
    if path.starts_with("\\\\") || path.starts_with("//") {
        let rest = &path[2..];
        let mut pieces = rest.split(['/', '\\']);
        if let (Some(server), Some(share)) = (pieces.next(), pieces.next()) {
            if !server.is_empty() && !share.is_empty() {
                let root = format!("\\\\{server}\\{share}");
                let consumed = 2 + server.len() + 1 + share.len();
                let tail = path.get(consumed..).unwrap_or_default();
                let collapsed = collapse_path_body(tail, true, '\\');
                return if collapsed.is_empty() {
                    root
                } else {
                    format!("{root}\\{collapsed}")
                };
            }
        }
    }
    let backslashed = path.contains('\\') && !path.contains('/');
    let separator = if backslashed { '\\' } else { '/' };
    let rooted = path.starts_with('/') || path.starts_with('\\');
    let drive = if path.len() >= 2
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
    {
        &path[..2]
    } else {
        ""
    };
    let body = collapse_path_body(&path[drive.len()..], rooted || !drive.is_empty(), separator);
    let leading = if rooted {
        separator.to_string()
    } else {
        String::new()
    };
    if drive.is_empty() {
        format!("{leading}{body}")
    } else {
        format!(
            "{drive}{}{}",
            if rooted {
                leading
            } else {
                separator.to_string()
            },
            body
        )
    }
}

fn resolve_terminal_cwd(workdir: Option<&str>, session_cwd: Option<&str>) -> Option<String> {
    match workdir.filter(|workdir| !workdir.is_empty()) {
        None => session_cwd.map(ToOwned::to_owned),
        Some(workdir) => match session_cwd.filter(|cwd| !cwd.is_empty()) {
            None => Some(normalize_segments(workdir)),
            Some(cwd) => Some(normalize_segments(&resolve_workspace_path(
                Some(cwd),
                workdir,
            ))),
        },
    }
}

struct ShellCall {
    command: String,
    description: Option<String>,
    workdir: Option<String>,
    persistent: bool,
    background: bool,
}

fn shell_call(name: &str, args: &Map<String, Value>) -> Option<ShellCall> {
    if name != "bash" && name != "pwsh" {
        return None;
    }
    let command = args.get("command")?.as_str()?;
    if command.trim().is_empty() {
        return None;
    }
    if let Some(timeout) = args.get("timeoutMs") {
        if !timeout
            .as_f64()
            .is_some_and(|value| value.is_finite() && value > 0.0)
        {
            return None;
        }
    }
    let workdir = match args.get("workdir") {
        None => None,
        Some(value) => Some(value.as_str()?.to_string()),
    };
    let background = match args.get("run_in_background") {
        None => false,
        Some(value) => value.as_bool()?,
    };
    match args.get("description") {
        None => Some(ShellCall {
            command: command.to_string(),
            description: None,
            workdir: None,
            persistent: true,
            background: false,
        }),
        Some(description) => {
            let description = description.as_str()?;
            if description.trim().is_empty() {
                return None;
            }
            Some(ShellCall {
                command: command.to_string(),
                description: Some(description.to_string()),
                workdir,
                persistent: false,
                background,
            })
        }
    }
}

struct TerminalSendCall {
    text: String,
    session_id: String,
    background: bool,
}

fn terminal_send_call(name: &str, args: &Map<String, Value>) -> Option<TerminalSendCall> {
    if name != "terminal_send" {
        return None;
    }
    let session_id = args.get("sessionId")?.as_str()?;
    let text = args.get("text")?.as_str()?;
    if session_id.is_empty() {
        return None;
    }
    if let Some(submit) = args.get("submit") {
        if !submit.is_boolean() {
            return None;
        }
    }
    let background = match args.get("run_in_background") {
        None => false,
        Some(value) => value.as_bool()?,
    };
    Some(TerminalSendCall {
        text: text.to_string(),
        session_id: session_id.to_string(),
        background,
    })
}

/// Identify a background shell launch whose result acknowledges a job.
pub fn is_background_shell_call(block: &ToolCallBlock) -> bool {
    parsed_tool_call(block)
        .and_then(|(name, args)| shell_call(&name, &args))
        .is_some_and(|call| call.background)
}

/// Identify a settled root call from the persistent Bash or PowerShell tool.
pub fn is_settled_persistent_shell_call(block: &ToolCallBlock) -> bool {
    if block.parent_call_id().is_some() || !block.is_result() {
        return false;
    }
    parsed_tool_call(block)
        .and_then(|(name, args)| shell_call(&name, &args))
        .is_some_and(|call| call.persistent)
}

/// Identify a settled foreground shell preview whose spill footer can hide the exit marker.
pub fn is_spilled_shell_call(block: &ToolCallBlock) -> bool {
    let Some(result) = block.result() else {
        return false;
    };
    let Some((name, args)) = parsed_tool_call(block) else {
        return false;
    };
    let Some(call) = shell_call(&name, &args) else {
        return false;
    };
    if call.background {
        return false;
    }
    single_result_text(result).is_some_and(has_spill_notice)
}

fn parse_exit_status(text: &str) -> (String, Option<Option<i64>>, Option<String>) {
    if let Ok(pattern) = Regex::new(r"\n\[killed by signal: ([^\]\n]+)\]$") {
        if let Some(captures) = pattern.captures(text) {
            if let (Some(whole), Some(signal)) = (captures.get(0), captures.get(1)) {
                return (
                    text[..whole.start()].to_string(),
                    None,
                    Some(signal.as_str().to_string()),
                );
            }
        }
    }
    if let Ok(pattern) = Regex::new(r"\n\[exit code: (-?\d+|null)\]$") {
        if let Some(captures) = pattern.captures(text) {
            if let (Some(whole), Some(code)) = (captures.get(0), captures.get(1)) {
                let parsed = if code.as_str() == "null" {
                    None
                } else {
                    code.as_str().parse::<i64>().ok()
                };
                return (text[..whole.start()].to_string(), Some(parsed), None);
            }
        }
    }
    (text.to_string(), Some(Some(0)), None)
}

/// Derive terminal props for supported shell and terminal-send calls.
pub fn terminal_card_model(
    block: &ToolCallBlock,
    session_cwd: Option<&str>,
) -> Option<TerminalCardModel> {
    let (name, args) = parsed_tool_call(block)?;
    enum Call {
        Shell(ShellCall),
        TerminalSend(TerminalSendCall),
    }
    let call = shell_call(&name, &args)
        .map(Call::Shell)
        .or_else(|| terminal_send_call(&name, &args).map(Call::TerminalSend))?;
    if matches!(&call, Call::TerminalSend(send) if send.background) {
        return None;
    }
    let copy = match &call {
        Call::Shell(shell) => TerminalCopy::Shell {
            command: shell.command.clone(),
            description: shell.description.clone(),
        },
        Call::TerminalSend(send) => TerminalCopy::TerminalSend {
            text: send.text.clone(),
            session_id: send.session_id.clone(),
        },
    };
    let workdir = match &call {
        Call::Shell(shell) => shell.workdir.as_deref(),
        Call::TerminalSend(_) => None,
    };
    let absolute_request_cwd = workdir
        .filter(|workdir| is_absolute_workspace_path(workdir))
        .map(normalize_segments);
    let cwd = if let Some(result) = block.result() {
        recorded_absolute_path(result.meta.as_ref(), "cwd").or_else(|| {
            if matches!(&call, Call::Shell(_)) && result.parent_call_id.is_none() {
                resolve_terminal_cwd(workdir, session_cwd)
            } else {
                absolute_request_cwd.clone()
            }
        })
    } else {
        absolute_request_cwd.clone()
    };
    if !block.is_result() {
        let background = matches!(&call, Call::Shell(shell) if shell.background).then_some(true);
        return Some(TerminalCardModel {
            copy,
            card: TerminalCardProps {
                cwd,
                output: None,
                exit_code: None,
                signal: None,
                running: true,
                background,
            },
        });
    }
    let result = block.result()?;
    let persistent = matches!(&call, Call::Shell(shell) if shell.persistent);
    if result.is_error || persistent || is_spilled_shell_call(block) {
        return None;
    }
    if let Call::Shell(shell) = &call {
        if shell.background {
            return Some(TerminalCardModel {
                copy,
                card: TerminalCardProps {
                    cwd,
                    output: None,
                    exit_code: None,
                    signal: None,
                    running: false,
                    background: Some(true),
                },
            });
        }
    }
    let output = single_result_text(result)?;
    let (output, exit_code, signal) = if matches!(call, Call::TerminalSend(_)) {
        (output.to_string(), None, None)
    } else {
        parse_exit_status(output)
    };
    Some(TerminalCardModel {
        copy,
        card: TerminalCardProps {
            cwd,
            output: Some(output),
            exit_code,
            signal,
            running: false,
            background: None,
        },
    })
}
