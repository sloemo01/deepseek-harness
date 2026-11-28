//! Pure read, search, diff, and image card derivations.

use regex::Regex;
use serde_json::Value;

use crate::units::u127a::{self, ContentBlock, ToolCallBlock};

use super::types::{display_path, is_absolute_workspace_path};

/// Content lines the chat row's resident read body shows before collapsing the middle.
pub const CHAT_READ_MAX_LINES: usize = 8;
/// Result rows retained in a chat search card before its middle collapses.
pub const CHAT_SEARCH_MAX_LINES: usize = 8;
/// Room for a path, one removed/added pair, and context lines in a chat diff.
pub const CHAT_DIFF_MAX_LINES: usize = 9;

/// One numbered line of a read result.
#[derive(Clone, Debug, Eq, PartialEq)]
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

fn positive_integer(value: &Value) -> Option<usize> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && number >= 1.0 && number <= usize::MAX as f64)
        .then_some(number as usize)
}

fn valid_read_call(block: &ToolCallBlock) -> Option<serde_json::Map<String, Value>> {
    let call = u127a::parsed_tool_call(block)?;
    if call.name != "read" {
        return None;
    }
    let path = call.args.get("file_path")?.as_str()?;
    if path.trim().is_empty() {
        return None;
    }
    if let Some(offset) = call.args.get("offset")
        && positive_integer(offset).is_none()
    {
        return None;
    }
    if let Some(limit) = call.args.get("limit")
        && positive_integer(limit).is_none()
    {
        return None;
    }
    Some(call.args)
}

/// The line one `read` call was about, from its arguments.
pub fn read_call_line(block: &ToolCallBlock) -> Option<usize> {
    let args = valid_read_call(block)?;
    positive_integer(args.get("offset")?)
}

/// Derive a settled root read card after validating persisted metadata and the
/// model-facing read envelope.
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
    let meta = result.meta.as_ref()?.as_object()?;
    let path = meta.get("path")?.as_str()?;
    let offset = positive_integer(meta.get("offset")?)?;
    let total_lines_value = meta.get("totalLines")?;
    let total_lines_number = total_lines_value.as_f64()?;
    if total_lines_number.fract() != 0.0 || total_lines_number < 0.0 {
        return None;
    }
    let total_lines = total_lines_number as usize;
    let lines_value = meta.get("lines")?.as_array()?;
    if let Some(lang) = meta.get("lang")
        && !lang.is_string()
    {
        return None;
    }
    let mut lines = Vec::new();
    let mut previous = offset.saturating_sub(1);
    for line in lines_value {
        let line = line.as_object()?;
        let number = positive_integer(line.get("number")?)?;
        if number <= previous || number > total_lines {
            return None;
        }
        previous = number;
        lines.push(ReadBlockLine {
            number,
            text: line.get("text")?.as_str()?.to_string(),
        });
    }
    let text = u127a::single_result_text(result)?;
    let envelope = Regex::new(
        r"(?u)^<path>[^\n]*</path>\n<type>file</type>\n<content>\n([\s\S]*)\n</content>$",
    )
    .ok()?;
    envelope.captures(text)?;
    Some(ReadCardModel {
        label: display_path(path, session_cwd, home),
        lines,
        total_lines,
        lang: meta.get("lang").and_then(Value::as_str).map(str::to_string),
    })
}

/// One grouped grep match.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    /// One-based line number.
    pub line_number: usize,
    /// Verbatim line.
    pub line: String,
}

/// One file's grep matches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchFileGroup {
    /// File path.
    pub path: String,
    /// Ordered matches.
    pub matches: Vec<SearchMatch>,
}

/// Search-card payload.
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

/// Search-card props plus an optional locator for a capped full result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchCardModel {
    /// Card payload.
    pub card: SearchCardPayload,
    /// Raw result text containing the full-result locator.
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

fn valid_search_call(block: &ToolCallBlock) -> Option<&'static str> {
    let call = u127a::parsed_tool_call(block)?;
    let pattern = call.args.get("pattern")?.as_str()?;
    if call.name == "grep" && pattern.is_empty() {
        return None;
    }
    if call.name == "glob" && pattern.trim().is_empty() {
        return None;
    }
    if call.name != "grep" && call.name != "glob" {
        return None;
    }
    if let Some(path) = call.args.get("path")
        && path.as_str().is_none_or(|path| path.trim().is_empty())
    {
        return None;
    }
    if call.name == "grep"
        && let Some(include) = call.args.get("include")
    {
        match include.as_str() {
            Some("") => {}
            Some(include) if valid_include(include) => {}
            _ => return None,
        }
    }
    match call.name.as_str() {
        "grep" => Some("grep"),
        "glob" => Some("glob"),
        _ => None,
    }
}

fn search_files(value: &Value) -> Option<Vec<SearchFileGroup>> {
    let files = value.as_array()?;
    let mut out = Vec::new();
    for file in files {
        let file = file.as_object()?;
        let path = file.get("path")?.as_str()?.to_string();
        let mut matches = Vec::new();
        for match_value in file.get("matches")?.as_array()? {
            let match_object = match_value.as_object()?;
            let line_number = positive_integer(match_object.get("lineNumber")?)?;
            matches.push(SearchMatch {
                line_number,
                line: match_object.get("line")?.as_str()?.to_string(),
            });
        }
        out.push(SearchFileGroup { path, matches });
    }
    Some(out)
}

fn flatten_content(content: &[ContentBlock]) -> Option<String> {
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

fn nonnegative_integer(value: &Value) -> Option<usize> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && number >= 0.0 && number <= usize::MAX as f64)
        .then_some(number as usize)
}

/// Derive a settled root grep/glob card from persisted metadata.
pub fn search_card_model(block: &ToolCallBlock) -> Option<SearchCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.parent_call_id.is_some() || result.is_error {
        return None;
    }
    let tool = valid_search_call(block)?;
    let meta = result.meta.as_ref()?.as_object()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    let total = nonnegative_integer(meta.get("total")?)?;
    let recovery = if truncated {
        flatten_content(&result.content)
    } else {
        None
    };
    if tool == "grep" {
        if meta.get("shape")?.as_str()? != "matches" {
            return None;
        }
        let files = search_files(meta.get("files")?)?;
        return Some(SearchCardModel {
            recovery,
            card: SearchCardPayload::Matches {
                files,
                truncated,
                total,
            },
        });
    }
    if meta.get("shape")?.as_str()? != "paths" {
        return None;
    }
    let paths = meta
        .get("paths")?
        .as_array()?
        .iter()
        .map(|path| path.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    Some(SearchCardModel {
        recovery,
        card: SearchCardPayload::Paths {
            paths,
            truncated,
            total,
        },
    })
}

/// One file replacement hunk retained for the diff card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffHunk {
    /// File path.
    pub path: String,
    /// Removed content; null for creation.
    pub old_text: Option<String>,
    /// Added content.
    pub new_text: String,
}

/// Primitive diff props owned by this derivation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffCardProps {
    /// Validated hunks.
    pub diffs: Vec<DiffHunk>,
}

/// Diff-card model. The nested card mirrors the TypeScript primitive surface so
/// render adapters cannot leak neighbouring fields into it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffCardModel {
    /// Primitive props.
    pub card: DiffCardProps,
}

impl DiffCardModel {
    fn new(diffs: Vec<DiffHunk>) -> Self {
        Self {
            card: DiffCardProps { diffs },
        }
    }
}

fn narrow_diffs(diffs: &Value) -> Option<Vec<DiffHunk>> {
    let diffs = diffs.as_array()?;
    if diffs.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for hunk in diffs {
        let hunk = hunk.as_object()?;
        let path = hunk.get("path")?.as_str()?.to_string();
        let old_text = match hunk.get("oldText") {
            Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            _ => return None,
        };
        let new_text = hunk.get("newText")?.as_str()?.to_string();
        out.push(DiffHunk {
            path,
            old_text,
            new_text,
        });
    }
    Some(out)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct IntendedDiff {
    tool: &'static str,
    diff: DiffHunk,
}

fn intended_diff(block: &ToolCallBlock) -> Option<IntendedDiff> {
    let parsed = u127a::parsed_tool_call(block)?;
    if parsed.name == "str_replace_editor" {
        let command = parsed.args.get("command")?.as_str()?;
        let path = parsed.args.get("path")?.as_str()?;
        if path.trim().is_empty() {
            return None;
        }
        if command == "create" {
            let file_text = match parsed.args.get("file_text") {
                None => "",
                Some(value) => value.as_str()?,
            };
            return Some(IntendedDiff {
                tool: "str_replace_editor",
                diff: DiffHunk {
                    path: path.to_string(),
                    old_text: None,
                    new_text: file_text.to_string(),
                },
            });
        }
        if command == "str_replace" {
            let old_text = match parsed.args.get("old_str") {
                None => None,
                Some(value) => Some(value.as_str()?),
            };
            let new_text = match parsed.args.get("new_str") {
                None => "",
                Some(value) => value.as_str()?,
            };
            return Some(IntendedDiff {
                tool: "str_replace_editor",
                diff: DiffHunk {
                    path: path.to_string(),
                    old_text: old_text.map(str::to_string),
                    new_text: new_text.to_string(),
                },
            });
        }
        return None;
    }
    let path = parsed.args.get("file_path")?.as_str()?;
    if path.trim().is_empty() {
        return None;
    }
    if parsed.name == "write" {
        let content = parsed.args.get("content")?.as_str()?;
        return Some(IntendedDiff {
            tool: "write",
            diff: DiffHunk {
                path: path.to_string(),
                old_text: None,
                new_text: content.to_string(),
            },
        });
    }
    if parsed.name != "edit" {
        return None;
    }
    let old_text = parsed.args.get("old_string")?.as_str()?;
    let new_text = parsed.args.get("new_string")?.as_str()?;
    if let Some(replace_all) = parsed.args.get("replace_all")
        && !replace_all.is_boolean()
    {
        return None;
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AppliedDiffs {
    Empty,
    Invalid,
}

fn applied_diffs(meta: Option<&Value>) -> Result<Vec<DiffHunk>, AppliedDiffs> {
    let Some(meta) = meta.and_then(Value::as_object) else {
        return Err(AppliedDiffs::Invalid);
    };
    let Some(diffs) = meta.get("diffs").and_then(Value::as_array) else {
        return Err(AppliedDiffs::Invalid);
    };
    if diffs.is_empty() {
        return Err(AppliedDiffs::Empty);
    }
    narrow_diffs(&Value::Array(diffs.clone())).ok_or(AppliedDiffs::Invalid)
}

/// Read one absolute location from opaque persisted result metadata.
pub fn recorded_absolute_path(meta: Option<&Value>, field: &str) -> Option<String> {
    let value = meta?.as_object()?.get(field)?.as_str()?;
    is_absolute_workspace_path(value).then(|| value.to_string())
}

/// Derive running and applied file-mutation diffs.
pub fn diff_card_model(block: &ToolCallBlock) -> Option<DiffCardModel> {
    if block.parent_call_id().is_some() {
        return None;
    }
    let intended = intended_diff(block);
    let Some(intended) = intended else {
        let ToolCallBlock::Result(result) = block else {
            return None;
        };
        if result.is_error {
            return None;
        }
        return match applied_diffs(result.meta.as_ref()) {
            Ok(diffs) => Some(DiffCardModel::new(diffs)),
            Err(_) => None,
        };
    };
    if !block.is_result() {
        return Some(DiffCardModel::new(vec![intended.diff]));
    }
    if intended.tool == "str_replace_editor" {
        return None;
    }
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let applied = applied_diffs(result.meta.as_ref());
    let diffs = match applied {
        Err(AppliedDiffs::Invalid | AppliedDiffs::Empty) => {
            if intended.tool == "write" {
                return Some(DiffCardModel::new(vec![intended.diff]));
            }
            return None;
        }
        Ok(diffs) => diffs,
    };
    let recorded = recorded_absolute_path(result.meta.as_ref(), "path");
    Some(DiffCardModel::new(
        diffs
            .into_iter()
            .map(|mut diff| {
                if recorded.as_deref() == Some(diff.path.as_str()) {
                    diff.path = intended.diff.path.clone();
                }
                diff
            })
            .collect(),
    ))
}

/// Pixel/byte dimensions of a normalized image.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageDimensions {
    /// Width.
    pub width: usize,
    /// Height.
    pub height: usize,
}

/// Durable image attachment reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageAttachmentRef {
    /// Opaque provider-owned attachment id.
    pub attachment_id: String,
    /// Media type.
    pub media_type: String,
    /// Byte length.
    pub bytes: usize,
    /// Stored width.
    pub width: usize,
    /// Stored height.
    pub height: usize,
    /// Optional display name.
    pub name: Option<String>,
    /// Original dimensions when normalization downsampled the image.
    pub original_dimensions: Option<ImageDimensions>,
}

/// One durable image reference in result order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageCardImage {
    /// Attachment reference.
    pub attachment: ImageAttachmentRef,
}

/// Image-card material one settled call contributes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageCardModel {
    /// Resolved path as recorded.
    pub path: String,
    /// Durable images in result order.
    pub images: Vec<ImageCardImage>,
    /// Text outside the image envelope.
    pub extra_text: Option<String>,
}

fn positive_dimension(value: &Value) -> Option<usize> {
    positive_integer(value).filter(|value| *value > 0)
}

fn image_media_type(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

fn image_meta(meta: Option<&Value>) -> Option<String> {
    let path = meta?.as_object()?.get("path")?.as_str()?;
    (!path.is_empty()).then(|| path.to_string())
}

fn image_references(content: &[ContentBlock]) -> Option<Vec<ImageAttachmentRef>> {
    let mut refs = Vec::new();
    for part in content {
        let ContentBlock::Image { attachment } = part else {
            continue;
        };
        let attachment = attachment.as_object()?;
        let attachment_id = attachment.get("attachmentId")?.as_str()?;
        if attachment_id.is_empty() {
            return None;
        }
        let media_type = attachment.get("mediaType")?.as_str()?;
        if !image_media_type(media_type) {
            return None;
        }
        let bytes = positive_dimension(attachment.get("bytes")?)?;
        let width = positive_dimension(attachment.get("width")?)?;
        let height = positive_dimension(attachment.get("height")?)?;
        if let Some(name) = attachment.get("name")
            && !name.is_string()
        {
            return None;
        }
        let original_dimensions = match attachment.get("originalDimensions") {
            None => None,
            Some(value) => {
                let value = value.as_object()?;
                Some(ImageDimensions {
                    width: positive_dimension(value.get("width")?)?,
                    height: positive_dimension(value.get("height")?)?,
                })
            }
        };
        refs.push(ImageAttachmentRef {
            attachment_id: attachment_id.to_string(),
            media_type: media_type.to_string(),
            bytes,
            width,
            height,
            name: attachment
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string),
            original_dimensions,
        });
    }
    (!refs.is_empty()).then_some(refs)
}

fn image_envelope(text: &str) -> bool {
    Regex::new(r"(?u)^<path>[^\n]*</path>\n<type>image</type>\n<content>\n[\s\S]*\n</content>$")
        .ok()
        .is_some_and(|regex| regex.is_match(text))
}

fn extra_texts(content: &[ContentBlock]) -> Option<String> {
    let parts = content
        .iter()
        .filter_map(|part| match part {
            ContentBlock::Text { text } if !image_envelope(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn fully_rendered(content: &[ContentBlock]) -> bool {
    content.iter().all(|part| match part {
        ContentBlock::Image { attachment } => attachment.is_object(),
        ContentBlock::Text { .. } => true,
        ContentBlock::Other(_) => false,
    })
}

/// Derive a settled image card after validating the call head, metadata or
/// argument path fallback, and the model-facing image envelope.
pub fn image_card_model(block: &ToolCallBlock) -> Option<ImageCardModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let call = u127a::parsed_tool_call(block)?;
    if call.name != "read_image" {
        return None;
    }
    let file_path = call.args.get("file_path")?.as_str()?;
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
    let has_envelope = result.content.iter().any(|part| match part {
        ContentBlock::Text { text } => image_envelope(text),
        _ => false,
    });
    if !has_envelope {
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
