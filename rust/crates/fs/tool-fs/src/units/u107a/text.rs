//! Read/write/edit validation, bounded read windows, and stable model-facing text.
//!
//! This is a native Rust port of the externally visible behavior in
//! `packages/fs/tool-fs/src/read-render.ts`, `read.ts`, `write.ts`, and `edit.ts`.
//! In particular, line truncation is measured in UTF-16 code units because the
//! TypeScript contract uses JavaScript string length/substring semantics.

use dsh_fs_fs::{FsError, FsErrorCode};
use dsh_prelude::serde::{Deserialize, Serialize};
use std::fmt;

pub const READ_LIMIT: usize = 2_000;
pub const STREAM_MIN_SIZE: u64 = 10 * 1024 * 1024;
pub const READ_MAX_LINE_LENGTH: usize = 2_000;
pub const READ_MAX_BYTES: usize = 50 * 1024;

/// Model-argument validation failure (`INVALID_ARGS` in the tool registry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError(pub Vec<String>);

impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for ToolArgsError {}

pub type ArgsResult<T> = Result<T, ToolArgsError>;

fn arg_error(message: impl Into<String>) -> ToolArgsError {
    ToolArgsError(vec![message.into()])
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// JavaScript `substring(0, units)` over UTF-16 code units. Rust strings cannot
/// contain the lone surrogates JavaScript can produce when cutting inside an
/// astral pair; the native representation keeps the whole scalar in that case.
fn utf16_prefix(text: &str, units: usize) -> String {
    let mut used = 0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        let width = ch.len_utf16();
        if used + width > units {
            if end == 0 {
                end = index + ch.len_utf8();
            }
            break;
        }
        used += width;
        end = index + ch.len_utf8();
        if used == units {
            break;
        }
    }
    if units >= utf16_len(text) {
        text.to_owned()
    } else {
        text[..end].to_owned()
    }
}

fn truncate_line(line: &str, max_line_length: usize) -> String {
    if utf16_len(line) > max_line_length {
        format!(
            "{}... (line truncated to {} chars)",
            utf16_prefix(line, max_line_length),
            max_line_length
        )
    } else {
        line.to_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadWindow {
    pub offset: usize,
    pub limit: usize,
    pub max_line_length: usize,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTextLine {
    pub number: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowResult {
    pub lines: Vec<FileTextLine>,
    pub total_lines: usize,
    pub truncated_by_bytes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReadOutcome {
    pub offset: usize,
    pub lines: Vec<FileTextLine>,
    pub total_lines: usize,
    pub truncated_by_bytes: bool,
}

#[derive(Default)]
struct WindowAccumulator {
    lines: Vec<FileTextLine>,
    total_lines: usize,
    output_bytes: usize,
    truncated_by_bytes: bool,
}

fn wants_next_line(acc: &WindowAccumulator, request: ReadWindow) -> bool {
    !acc.truncated_by_bytes
        && acc.total_lines + 1 >= request.offset
        && acc.lines.len() < request.limit
}

fn consume_line(acc: &mut WindowAccumulator, raw_line: &str, request: ReadWindow) {
    let wanted = wants_next_line(acc, request);
    acc.total_lines += 1;
    if !wanted {
        return;
    }
    let text = truncate_line(raw_line, request.max_line_length);
    let bytes = text.len() + usize::from(!acc.lines.is_empty());
    if acc.output_bytes + bytes > request.max_bytes {
        acc.truncated_by_bytes = true;
        return;
    }
    acc.output_bytes += bytes;
    acc.lines.push(FileTextLine {
        number: acc.total_lines,
        text,
    });
}

fn strip_carriage_return(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// Build one bounded window while still scanning every input chunk for the
/// exact total line count. Chunk boundaries carry no meaning. A file ending in
/// a newline does not gain a phantom final empty line, matching the oracle.
pub fn build_window<'a>(
    chunks: impl IntoIterator<Item = &'a str>,
    request: ReadWindow,
    display_path: &str,
) -> Result<WindowResult, FsError> {
    let mut acc = WindowAccumulator::default();
    let line_buffer_cap = request.max_line_length + 2;
    let mut line_buffer = String::new();
    let mut line_has_text = false;

    fn append_to_line_buffer(
        acc: &WindowAccumulator,
        line_buffer: &mut String,
        chunk: &str,
        start: usize,
        end: usize,
        cap: usize,
        request: ReadWindow,
    ) {
        if !wants_next_line(acc, request) || start >= end {
            return;
        }
        let remaining = cap.saturating_sub(line_buffer.len());
        if remaining == 0 {
            return;
        }
        let mut stop = start;
        let mut used = 0;
        for (relative, ch) in chunk[start..end].char_indices() {
            if used + ch.len_utf8() > remaining {
                break;
            }
            used += ch.len_utf8();
            stop = start + relative + ch.len_utf8();
        }
        if stop == start && remaining > 0 {
            if let Some(ch) = chunk[start..end].chars().next() {
                stop = start + ch.len_utf8();
            }
        }
        line_buffer.push_str(&chunk[start..stop.min(end)]);
    }

    for chunk in chunks {
        let mut start = 0;
        for (newline, _) in chunk.match_indices('\n') {
            append_to_line_buffer(
                &acc,
                &mut line_buffer,
                chunk,
                start,
                newline,
                line_buffer_cap,
                request,
            );
            consume_line(&mut acc, strip_carriage_return(&line_buffer), request);
            line_buffer.clear();
            line_has_text = false;
            start = newline + 1;
        }
        append_to_line_buffer(
            &acc,
            &mut line_buffer,
            chunk,
            start,
            chunk.len(),
            line_buffer_cap,
            request,
        );
        if start < chunk.len() {
            line_has_text = true;
        }
    }
    if line_has_text {
        consume_line(&mut acc, strip_carriage_return(&line_buffer), request);
    }

    if !acc.truncated_by_bytes
        && request.offset > acc.total_lines
        && !(acc.total_lines == 0 && request.offset == 1)
    {
        return Err(FsError::new(
            FsErrorCode::NotFound,
            format!(
                "offset {} is out of range for \"{}\" ({} lines)",
                request.offset, display_path, acc.total_lines
            ),
        ));
    }
    Ok(WindowResult {
        lines: acc.lines,
        total_lines: acc.total_lines,
        truncated_by_bytes: acc.truncated_by_bytes,
    })
}

/// Format one OpenCode-style line-numbered read envelope exactly as the model
/// receives it, including continuation footers.
pub fn format_read_output(display_path: &str, outcome: &FileReadOutcome) -> String {
    let end_line = outcome
        .lines
        .last()
        .map_or(outcome.offset.saturating_sub(1), |line| line.number);
    let footer = if outcome.truncated_by_bytes {
        format!(
            "(Output capped. Showing lines {}-{}. Use offset={} to continue.)",
            outcome.offset,
            end_line,
            end_line + 1
        )
    } else if end_line < outcome.total_lines {
        format!(
            "(Showing lines {}-{} of {}. Use offset={} to continue.)",
            outcome.offset,
            end_line,
            outcome.total_lines,
            end_line + 1
        )
    } else {
        format!("(End of file - total {} lines)", outcome.total_lines)
    };
    let body = if outcome.lines.is_empty() {
        footer
    } else {
        format!(
            "{}\n\n{}",
            outcome
                .lines
                .iter()
                .map(|line| format!("{}: {}", line.number, line.text))
                .collect::<Vec<_>>()
                .join("\n"),
            footer
        )
    };
    format!("<path>{display_path}</path>\n<type>file</type>\n<content>\n{body}\n</content>")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadInput {
    pub file_path: String,
    pub offset: usize,
    pub limit: usize,
}

fn parse_positive_integer(value: usize, name: &str) -> ArgsResult<usize> {
    if value < 1 {
        return Err(arg_error(format!("{name} must be a positive integer")));
    }
    Ok(value)
}

pub fn parse_read_args(
    file_path: &str,
    offset: Option<usize>,
    limit: Option<usize>,
    max_limit: usize,
) -> ArgsResult<ReadInput> {
    if file_path.trim().is_empty() {
        return Err(arg_error("file_path must be a non-empty string"));
    }
    let offset = match offset {
        None => 1,
        Some(value) => parse_positive_integer(value, "offset")?,
    };
    let limit = match limit {
        None => max_limit,
        Some(value) => parse_positive_integer(value, "limit")?,
    };
    if limit > max_limit {
        return Err(arg_error(format!(
            "limit must be less than or equal to {max_limit}"
        )));
    }
    Ok(ReadInput {
        file_path: file_path.to_owned(),
        offset,
        limit,
    })
}

pub fn parse_write_args(file_path: &str, content: &str) -> ArgsResult<(String, String)> {
    if file_path.trim().is_empty() {
        return Err(arg_error("file_path must be a non-empty string"));
    }
    Ok((file_path.to_owned(), content.to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditInput {
    pub file_path: String,
    pub old_string: String,
    pub new_string: String,
    pub replace_all: bool,
}

pub fn parse_edit_args(
    file_path: &str,
    old_string: &str,
    new_string: &str,
    replace_all: Option<bool>,
) -> ArgsResult<EditInput> {
    if file_path.trim().is_empty() {
        return Err(arg_error("file_path must be a non-empty string"));
    }
    if old_string.is_empty() {
        return Err(arg_error("old_string must be a non-empty string"));
    }
    if old_string == new_string {
        return Err(arg_error("old_string and new_string must differ"));
    }
    Ok(EditInput {
        file_path: file_path.to_owned(),
        old_string: old_string.to_owned(),
        new_string: new_string.to_owned(),
        replace_all: replace_all.unwrap_or(false),
    })
}

pub fn format_edit_output(display_path: &str, replace_all: bool) -> String {
    if replace_all {
        format!(
            "The file {display_path} has been updated. All occurrences were successfully replaced."
        )
    } else {
        format!("The file {display_path} has been updated successfully.")
    }
}

pub fn format_write_output(display_path: &str, created: bool) -> String {
    let verb = if created { "Created" } else { "Updated" };
    format!("<path>{display_path}</path>\n<type>file</type>\n<content>\n{verb} file\n</content>")
}

/// Persisted read-card metadata. Replay validation enforces the read window's
/// semantic invariants rather than trusting durable JSON blindly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsReadMeta {
    pub path: String,
    pub offset: usize,
    pub lines: Vec<FileTextLine>,
    #[serde(rename = "totalLines")]
    pub total_lines: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

pub fn validate_read_meta(meta: &FsReadMeta) -> bool {
    if meta.offset < 1 {
        return false;
    }
    let mut previous = meta.offset - 1;
    for line in &meta.lines {
        if line.number <= previous || line.number > meta.total_lines {
            return false;
        }
        previous = line.number;
    }
    true
}

/// Stable model-facing remediation for guarded mutation failures.
pub fn remediate_fs_error(error: FsError, display_path: &str) -> FsError {
    match error.code {
        FsErrorCode::NotObserved => FsError::new(
            FsErrorCode::NotObserved,
            format!(
                "cannot modify \"{display_path}\": file has not been read — read the file, then retry"
            ),
        ),
        FsErrorCode::StaleVersion => FsError::new(
            FsErrorCode::StaleVersion,
            format!("{error} — re-read the file, then retry"),
        ),
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_window_bounds_lines_and_reports_exact_totals() {
        let text = "one\r\ntwo\nthree\n";
        let window = build_window(
            [text],
            ReadWindow {
                offset: 2,
                limit: 2,
                max_line_length: 2000,
                max_bytes: 1024,
            },
            "x",
        )
        .unwrap();
        assert_eq!(window.total_lines, 3);
        assert_eq!(window.lines[0].text, "two");
        assert_eq!(window.lines[1].number, 3);
        assert_eq!(
            format_read_output(
                "x",
                &FileReadOutcome {
                    offset: 2,
                    lines: window.lines,
                    total_lines: window.total_lines,
                    truncated_by_bytes: false,
                }
            ),
            "<path>x</path>\n<type>file</type>\n<content>\n2: two\n3: three\n\n(End of file - total 3 lines)\n</content>"
        );
    }

    #[test]
    fn utf16_truncation_counts_astral_scalars_like_javascript() {
        assert_eq!(utf16_len("🦀"), 2);
        assert_eq!(truncate_line("🦀x", 1), "🦀... (line truncated to 1 chars)");
    }

    #[test]
    fn out_of_range_offset_is_structured_not_found() {
        let error = build_window(
            ["x\n"],
            ReadWindow {
                offset: 3,
                limit: 1,
                max_line_length: 10,
                max_bytes: 100,
            },
            "f",
        )
        .unwrap_err();
        assert_eq!(error.code, FsErrorCode::NotFound);
    }
}
