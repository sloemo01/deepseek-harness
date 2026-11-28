//! Codex-style patch parsing, LF text application, commit outcomes, and compact
//! model rendering.
//!
//! The parser and text matcher are native ports of `dsh-fs-patch` behavior
//! (itself adapted from OpenAI Codex rust-v0.158.0), retained here as the
//! tool's narrow implementation facade while the independent fs-patch crate is
//! integrated.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::fmt;

const BEGIN: &str = "*** Begin Patch";
const END: &str = "*** End Patch";
const EOF_MARKER: &str = "*** End of File";
const MOVE: &str = "*** Move to: ";
const ADD: &str = "*** Add File: ";
const DELETE: &str = "*** Delete File: ";
const UPDATE: &str = "*** Update File: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchParseError {
    pub line_number: usize,
    pub reason: String,
}

impl PatchParseError {
    fn new(line_number: usize, reason: impl Into<String>) -> Self {
        Self {
            line_number,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for PatchParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Invalid patch at line {}: {}",
            self.line_number, self.reason
        )
    }
}

impl std::error::Error for PatchParseError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchHunk {
    #[serde(rename = "lineNumber")]
    pub line_number: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(rename = "oldLines")]
    pub old_lines: Vec<String>,
    #[serde(rename = "newLines")]
    pub new_lines: Vec<String>,
    #[serde(rename = "isEndOfFile")]
    pub is_end_of_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PatchOperation {
    Add {
        path: String,
        #[serde(rename = "lineNumber")]
        line_number: usize,
        content: String,
    },
    Delete {
        path: String,
        #[serde(rename = "lineNumber")]
        line_number: usize,
    },
    Update {
        path: String,
        #[serde(rename = "lineNumber")]
        line_number: usize,
        #[serde(rename = "moveTo", default, skip_serializing_if = "Option::is_none")]
        move_to: Option<String>,
        hunks: Vec<PatchHunk>,
    },
}

impl PatchOperation {
    pub fn path(&self) -> &str {
        match self {
            Self::Add { path, .. } | Self::Delete { path, .. } | Self::Update { path, .. } => path,
        }
    }

    pub fn line_number(&self) -> usize {
        match self {
            Self::Add { line_number, .. }
            | Self::Delete { line_number, .. }
            | Self::Update { line_number, .. } => *line_number,
        }
    }
}

fn trim_ws(value: &str) -> &str {
    value.trim_matches(char::is_whitespace)
}

fn trim_end_ws(value: &str) -> &str {
    value.trim_end_matches(char::is_whitespace)
}

#[derive(Clone)]
struct InputLine {
    text: String,
    number: usize,
}

fn patch_lines(patch: &str) -> Result<Vec<InputLine>, PatchParseError> {
    let leading_len = patch.len() - patch.trim_start_matches(char::is_whitespace).len();
    let offset = patch[..leading_len].matches('\n').count();
    let trimmed = trim_ws(patch);
    let mut lines: Vec<InputLine> = trimmed
        .split('\n')
        .enumerate()
        .map(|(index, text)| InputLine {
            text: text.strip_suffix('\r').unwrap_or(text).to_owned(),
            number: offset + index + 1,
        })
        .collect();
    if lines.len() >= 4 {
        let first = &lines[0].text;
        let last = &lines[lines.len() - 1].text;
        if matches!(first.as_str(), "<<EOF" | "<<'EOF'" | "<<\"EOF\"") && last.ends_with("EOF") {
            lines = lines[1..lines.len() - 1].to_vec();
        }
    }
    let start = lines.first().cloned().unwrap_or(InputLine {
        text: String::new(),
        number: offset + 1,
    });
    let end = lines.last().cloned().unwrap_or_else(|| start.clone());
    if trim_ws(&start.text) != BEGIN {
        return Err(PatchParseError::new(
            start.number,
            format!("Expected '{BEGIN}'"),
        ));
    }
    if trim_ws(&end.text) != END {
        return Err(PatchParseError::new(
            end.number,
            format!("Expected '{END}'"),
        ));
    }
    Ok(lines)
}

fn empty_hunk(hunk: &PatchHunk) -> bool {
    hunk.old_lines.is_empty() && hunk.new_lines.is_empty()
}

fn new_hunk(line_number: usize) -> PatchHunk {
    PatchHunk {
        line_number,
        context: None,
        old_lines: Vec::new(),
        new_lines: Vec::new(),
        is_end_of_file: false,
    }
}

fn ensure_update(operations: &[PatchOperation], line_number: usize) -> Result<(), PatchParseError> {
    let Some(PatchOperation::Update {
        path,
        line_number: operation_line,
        hunks,
        ..
    }) = operations.last()
    else {
        return Ok(());
    };
    let Some(last) = hunks.last() else {
        return Err(PatchParseError::new(
            *operation_line,
            format!("Update for '{path}' requires at least one hunk"),
        ));
    };
    if empty_hunk(last) {
        return Err(PatchParseError::new(
            line_number,
            "Update hunk must contain context, added, or removed lines",
        ));
    }
    Ok(())
}

fn read_update(operation: &mut PatchOperation, line: &InputLine) -> Result<(), PatchParseError> {
    let PatchOperation::Update { hunks, move_to, .. } = operation else {
        return Ok(());
    };
    let text = trim_end_ws(&line.text);
    let previous_index = hunks.len().checked_sub(1);
    let marker = text == "@@" || text.starts_with("@@ ");
    if previous_index.is_some_and(|index| hunks[index].is_end_of_file) {
        if text.is_empty() {
            return Ok(());
        }
        if !marker {
            return Err(PatchParseError::new(
                line.number,
                "Expected '@@' after '*** End of File'",
            ));
        }
    }
    if previous_index.is_none() && move_to.is_none() && text.starts_with(MOVE) {
        *move_to = Some(text[MOVE.len()..].to_owned());
        return Ok(());
    }
    if marker {
        if previous_index.is_some_and(|index| empty_hunk(&hunks[index])) {
            return Err(PatchParseError::new(
                line.number,
                "Update hunk must contain context, added, or removed lines",
            ));
        }
        let mut hunk = new_hunk(line.number);
        if let Some(context) = text.strip_prefix("@@ ") {
            hunk.context = Some(context.to_owned());
        }
        hunks.push(hunk);
        return Ok(());
    }
    if text == EOF_MARKER {
        if let Some(index) = previous_index {
            if empty_hunk(&hunks[index]) {
                return Err(PatchParseError::new(
                    line.number,
                    "Update hunk must contain context, added, or removed lines",
                ));
            }
            hunks[index].is_end_of_file = true;
        }
        return Ok(());
    }
    let prefix = line.text.as_bytes().first().copied();
    if !line.text.is_empty() && !matches!(prefix, Some(b' ' | b'+' | b'-')) {
        return Err(PatchParseError::new(
            line.number,
            "Expected a context (' '), added ('+'), removed ('-') line, or '@@'",
        ));
    }
    if previous_index.is_none() {
        hunks.push(new_hunk(line.number));
    }
    let hunk = hunks.last_mut().expect("hunk just ensured");
    let content = if line.text.is_empty() {
        ""
    } else {
        &line.text[1..]
    };
    match prefix {
        Some(b'+') => hunk.new_lines.push(content.to_owned()),
        Some(b'-') => hunk.old_lines.push(content.to_owned()),
        _ => {
            hunk.old_lines.push(content.to_owned());
            hunk.new_lines.push(content.to_owned());
        }
    }
    Ok(())
}

/// Parse a complete Codex-style patch. Input may be wrapped in a literal EOF
/// heredoc. Environment ID headers are rejected because provider selection is
/// owned by the caller, never by model-supplied patch text.
pub fn parse_patch(patch: &str) -> Result<Vec<PatchOperation>, PatchParseError> {
    let lines = patch_lines(patch)?;
    let mut operations: Vec<PatchOperation> = Vec::new();
    let mut ended = false;
    for index in 1..lines.len() {
        let line = &lines[index];
        let is_last = index + 1 == lines.len();
        let in_update = matches!(operations.last(), Some(PatchOperation::Update { .. }));
        let header = if in_update && !is_last {
            trim_end_ws(&line.text)
        } else {
            trim_ws(&line.text)
        };
        if ended && !is_last {
            if !trim_ws(&line.text).is_empty() {
                return Err(PatchParseError::new(
                    line.number,
                    format!("Unexpected content after '{END}'"),
                ));
            }
            continue;
        }
        if header == END {
            ensure_update(&operations, line.number)?;
            ended = true;
        } else if let Some(path) = header.strip_prefix(ADD) {
            ensure_update(&operations, line.number)?;
            operations.push(PatchOperation::Add {
                path: path.to_owned(),
                line_number: line.number,
                content: String::new(),
            });
        } else if let Some(path) = header.strip_prefix(DELETE) {
            ensure_update(&operations, line.number)?;
            operations.push(PatchOperation::Delete {
                path: path.to_owned(),
                line_number: line.number,
            });
        } else if let Some(path) = header.strip_prefix(UPDATE) {
            ensure_update(&operations, line.number)?;
            operations.push(PatchOperation::Update {
                path: path.to_owned(),
                line_number: line.number,
                move_to: None,
                hunks: Vec::new(),
            });
        } else if operations.is_empty() && header.starts_with("*** Environment ID:") {
            return Err(PatchParseError::new(
                line.number,
                "Environment ID headers are unsupported; the caller selects the filesystem provider",
            ));
        } else if matches!(operations.last(), Some(PatchOperation::Add { .. }))
            && line.text.starts_with('+')
        {
            let Some(PatchOperation::Add { content, .. }) = operations.last_mut() else {
                unreachable!()
            };
            content.push_str(&line.text[1..]);
            content.push('\n');
        } else if matches!(operations.last(), Some(PatchOperation::Update { .. })) {
            let mut operation = operations.pop().expect("update operation exists");
            read_update(&mut operation, line)?;
            operations.push(operation);
        } else {
            return Err(PatchParseError::new(
                line.number,
                "Expected an Add File, Delete File, or Update File header; added content must start with +",
            ));
        }
    }
    Ok(operations)
}

fn trim_whitespace(value: &str, leading: bool) -> String {
    let value = if leading {
        value.trim_start_matches(char::is_whitespace)
    } else {
        value
    };
    value.trim_end_matches(char::is_whitespace).to_owned()
}

fn normalize_punctuation(value: &str) -> String {
    let trimmed = trim_whitespace(value, true);
    let mut normalized = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '\u{2010}'..='\u{2015}' | '\u{2212}' => normalized.push('-'),
            '\u{2018}'..='\u{201B}' => normalized.push('\''),
            '\u{201C}'..='\u{201F}' => normalized.push('"'),
            '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
                normalized.push(' ')
            }
            _ => normalized.push(ch),
        }
    }
    normalized
}

fn match_passes(value: &str) -> [String; 4] {
    [
        value.to_owned(),
        trim_whitespace(value, false),
        trim_whitespace(value, true),
        normalize_punctuation(value),
    ]
}

fn seek_sequence(lines: &[String], pattern: &[String], start: usize, eof: bool) -> Option<usize> {
    if pattern.is_empty() {
        return Some(start);
    }
    if pattern.len() > lines.len() {
        return None;
    }
    let last = lines.len() - pattern.len();
    let first = if eof { last } else { start };
    for pass in 0..4 {
        let expected: Vec<String> = pattern
            .iter()
            .map(|line| match_passes(line)[pass].clone())
            .collect();
        for index in first..=last {
            if expected.iter().enumerate().all(|(offset, line)| {
                lines
                    .get(index + offset)
                    .is_some_and(|candidate| match_passes(candidate)[pass] == *line)
            }) {
                return Some(index);
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkApplyFailure {
    pub hunk_line_number: usize,
    pub stage: &'static str,
    pub search_start: usize,
    pub pattern: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyHunksResult {
    Ok { after: String },
    Failed { failure: HunkApplyFailure },
}

struct Replacement {
    start: usize,
    old_length: usize,
    new_lines: Vec<String>,
}

/// Apply parsed hunks to LF-normalized text. All searches use the original
/// text; failure returns no partial text. Successful nonempty output ends in LF.
pub fn apply_hunks(before: &str, hunks: &[PatchHunk]) -> ApplyHunksResult {
    let mut original: Vec<String> = before.split('\n').map(str::to_owned).collect();
    if original.last().is_some_and(|line| line.is_empty()) {
        original.pop();
    }
    let mut replacements = Vec::new();
    let mut line_index = 0usize;

    for hunk in hunks {
        if let Some(context) = &hunk.context {
            let pattern = vec![context.clone()];
            let Some(found) = seek_sequence(&original, &pattern, line_index, false) else {
                return ApplyHunksResult::Failed {
                    failure: HunkApplyFailure {
                        hunk_line_number: hunk.line_number,
                        stage: "context",
                        search_start: line_index,
                        pattern,
                    },
                };
            };
            line_index = found + 1;
        }
        if hunk.old_lines.is_empty() {
            let start = if original.last().is_some_and(|line| line.is_empty()) {
                original.len() - 1
            } else {
                original.len()
            };
            replacements.push(Replacement {
                start,
                old_length: 0,
                new_lines: hunk.new_lines.clone(),
            });
            continue;
        }

        let mut pattern = hunk.old_lines.clone();
        let mut new_lines = hunk.new_lines.clone();
        let mut found = seek_sequence(&original, &pattern, line_index, hunk.is_end_of_file);
        if found.is_none() && pattern.last().is_some_and(|line| line.is_empty()) {
            pattern.pop();
            if new_lines.last().is_some_and(|line| line.is_empty()) {
                new_lines.pop();
            }
            found = seek_sequence(&original, &pattern, line_index, hunk.is_end_of_file);
        }
        let Some(found) = found else {
            return ApplyHunksResult::Failed {
                failure: HunkApplyFailure {
                    hunk_line_number: hunk.line_number,
                    stage: "oldLines",
                    search_start: line_index,
                    pattern: hunk.old_lines.clone(),
                },
            };
        };
        replacements.push(Replacement {
            start: found,
            old_length: pattern.len(),
            new_lines,
        });
        line_index = found + pattern.len();
    }

    replacements.sort_by_key(|replacement| replacement.start);
    let mut lines = original;
    for replacement in replacements.into_iter().rev() {
        lines.splice(
            replacement.start..replacement.start + replacement.old_length,
            replacement.new_lines,
        );
    }
    if lines.last().is_none_or(|line| !line.is_empty()) {
        lines.push(String::new());
    }
    ApplyHunksResult::Ok {
        after: lines.join("\n"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchOperationRecord {
    pub index: usize,
    pub kind: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(rename = "patchLine")]
    pub patch_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchFileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchFailure {
    pub code: String,
    pub message: String,
    #[serde(rename = "hunkLine", default, skip_serializing_if = "Option::is_none")]
    pub hunk_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchRefusal {
    pub operation: PatchOperationRecord,
    pub failure: PatchFailure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchOperationOutcome {
    #[serde(flatten)]
    pub operation: PatchOperationRecord,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "hunkLine", default, skip_serializing_if = "Option::is_none")]
    pub hunk_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<PatchFileChange>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchToolValue {
    pub phase: String,
    pub cancelled: bool,
    pub operations: Vec<PatchOperationOutcome>,
    #[serde(rename = "affectedPaths")]
    pub affected_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchExecutionReport {
    Syntax {
        failure: PatchFailure,
    },
    Preflight {
        refusals: Vec<PatchRefusal>,
    },
    Commit {
        outcomes: Vec<PatchOperationOutcome>,
        affected_paths: Vec<String>,
        cancelled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchToolError {
    pub code: String,
    pub message: String,
}

impl fmt::Display for PatchToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PatchToolError {}

fn refusal_error(refusals: &[PatchRefusal]) -> PatchToolError {
    let lines = refusals
        .iter()
        .map(|refusal| {
            format!(
                "- operation {} ({} {}, patch line {}): {}",
                refusal.operation.index + 1,
                refusal.operation.kind,
                refusal.operation.path,
                refusal.operation.patch_line,
                refusal.failure.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    PatchToolError {
        code: refusals[0].failure.code.clone(),
        message: format!(
            "Patch rejected before any change ({} problems):\n{}",
            refusals.len(),
            lines
        ),
    }
}

pub fn patch_tool_value(report: PatchExecutionReport) -> Result<PatchToolValue, PatchToolError> {
    match report {
        PatchExecutionReport::Syntax { failure } => Err(PatchToolError {
            code: failure.code,
            message: failure.message,
        }),
        PatchExecutionReport::Preflight { refusals } => Err(refusal_error(&refusals)),
        PatchExecutionReport::Commit {
            outcomes,
            affected_paths,
            cancelled,
        } => {
            if let Some(first) = outcomes.first() {
                if first.status == "failed"
                    && first.changes.as_ref().is_none_or(Vec::is_empty)
                    && outcomes[1..]
                        .iter()
                        .all(|outcome| outcome.status == "skipped")
                {
                    return Err(refusal_error(&[PatchRefusal {
                        operation: first.operation.clone(),
                        failure: PatchFailure {
                            code: first.code.clone().unwrap_or_default(),
                            message: first.message.clone().unwrap_or_default(),
                            hunk_line: first.hunk_line,
                        },
                    }]));
                }
            }
            Ok(PatchToolValue {
                phase: "commit".into(),
                cancelled,
                operations: outcomes,
                affected_paths,
            })
        }
    }
}

pub fn patch_stopped(value: &PatchToolValue) -> bool {
    value.cancelled
        || value
            .operations
            .iter()
            .any(|operation| operation.status != "completed")
}

fn completed_lines(operations: &[PatchOperationOutcome]) -> Vec<String> {
    let mut lines = Vec::new();
    for kind in ["add", "update", "delete"] {
        for operation in operations.iter().filter(|operation| {
            operation.status == "completed"
                && (if operation.operation.kind == "move" {
                    "update"
                } else {
                    operation.operation.kind.as_str()
                }) == kind
        }) {
            let marker = match kind {
                "add" => "A",
                "delete" => "D",
                _ => "M",
            };
            lines.push(format!(
                "{marker} {}",
                operation
                    .operation
                    .destination
                    .as_ref()
                    .unwrap_or(&operation.operation.path)
            ));
        }
    }
    lines
}

pub fn render_patch(value: &PatchToolValue) -> String {
    if !patch_stopped(value) {
        return if value.operations.is_empty() {
            "Success. No operations in patch.".into()
        } else {
            [
                "Success. Updated the following files:".to_string(),
                completed_lines(&value.operations).join("\n"),
            ]
            .join("\n")
        };
    }
    let completed = value
        .operations
        .iter()
        .filter(|operation| operation.status == "completed")
        .count();
    let mut lines = vec![format!(
        "Patch stopped after {} of {} operations.",
        completed,
        value.operations.len()
    )];
    if completed > 0 {
        lines.push("Completed:".into());
        lines.extend(completed_lines(&value.operations));
    }
    for (status, title) in [
        ("failed", "Failed:"),
        ("unknown", "Outcome unknown:"),
        ("skipped", "Not executed:"),
    ] {
        let operations: Vec<_> = value
            .operations
            .iter()
            .filter(|operation| operation.status == status)
            .collect();
        if operations.is_empty() {
            continue;
        }
        lines.push(title.into());
        for operation in operations {
            let label = format!(
                "- operation {} ({} {}",
                operation.operation.index + 1,
                operation.operation.kind,
                operation.operation.path
            );
            if status == "skipped" {
                lines.push(format!("{label})"));
                continue;
            }
            let destination = operation
                .operation
                .destination
                .as_ref()
                .map_or(String::new(), |destination| format!(" -> {destination}"));
            lines.push(format!(
                "{label}{destination}, patch line {}): {}",
                operation.operation.patch_line,
                operation.message.as_deref().unwrap_or("")
            ));
            if status == "failed"
                && operation.operation.kind == "move"
                && operation
                    .changes
                    .as_ref()
                    .is_some_and(|changes| !changes.is_empty())
            {
                lines.push(format!(
                    "  destination {} was written; source {} remains",
                    operation.operation.destination.as_deref().unwrap_or(""),
                    operation.operation.path
                ));
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_update_move_and_add() {
        let operations = parse_patch(
            "*** Begin Patch\n*** Update File: a\n*** Move to: b\n@@ anchor\n-old\n+new\n*** End of File\n*** Add File: c\n+hi\n*** End Patch\n",
        )
        .unwrap();
        assert_eq!(operations.len(), 2);
        match &operations[0] {
            PatchOperation::Update { move_to, hunks, .. } => {
                assert_eq!(move_to.as_deref(), Some("b"));
                assert_eq!(hunks[0].context.as_deref(), Some("anchor"));
                assert!(hunks[0].is_end_of_file);
            }
            _ => panic!("expected update"),
        }
    }

    #[test]
    fn applies_hunks_with_normalized_punctuation_and_lf_finish() {
        let hunks = vec![PatchHunk {
            line_number: 1,
            context: None,
            old_lines: vec!["a—b".into()],
            new_lines: vec!["x".into()],
            is_end_of_file: false,
        }];
        let ApplyHunksResult::Ok { after } = apply_hunks("a-b", &hunks) else {
            panic!("patch should apply")
        };
        assert_eq!(after, "x\n");
    }

    #[test]
    fn rejects_missing_begin_marker_with_original_line() {
        let error = parse_patch("\nno").unwrap_err();
        assert_eq!(error.line_number, 2);
    }
}
