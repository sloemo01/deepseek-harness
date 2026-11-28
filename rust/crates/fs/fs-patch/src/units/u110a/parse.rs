// Copyright 2025 OpenAI. Apache-2.0 portions: packages/fs/fs-patch/LICENSE.
use super::{Action, Hunk, Operation};
use std::fmt;

const BEGIN: &str = "*** Begin Patch";
const END: &str = "*** End Patch";
const EOF: &str = "*** End of File";
const EMPTY_HUNK: &str = "Update hunk must contain context, added, or removed lines";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchParseError {
    pub line_number: usize,
    pub reason: String,
}

impl fmt::Display for PatchParseError {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            fmt,
            "Invalid patch at line {}: {}",
            self.line_number, self.reason
        )
    }
}

impl std::error::Error for PatchParseError {}

fn error(line_number: usize, reason: impl Into<String>) -> PatchParseError {
    PatchParseError {
        line_number,
        reason: reason.into(),
    }
}

fn empty(hunk: &Hunk) -> bool {
    hunk.old_lines.is_empty() && hunk.new_lines.is_empty()
}

fn finish(last: Option<&Operation>, line: usize) -> Result<(), PatchParseError> {
    if let Some(Operation {
        action: Action::Update { hunks, .. },
        path,
        line_number,
    }) = last
    {
        let last = hunks.last().ok_or_else(|| {
            error(
                *line_number,
                format!("Update for '{path}' requires at least one hunk"),
            )
        })?;
        if empty(last) {
            return Err(error(line, EMPTY_HUNK));
        }
    }
    Ok(())
}

fn update(
    move_to: &mut Option<String>,
    hunks: &mut Vec<Hunk>,
    text: &str,
    line: usize,
) -> Result<(), PatchParseError> {
    let header = text.trim_end();
    let is_marker = header == "@@" || header.starts_with("@@ ");
    if hunks.last().is_some_and(|hunk| hunk.eof) {
        if header.is_empty() {
            return Ok(());
        }
        if !is_marker {
            return Err(error(line, "Expected '@@' after '*** End of File'"));
        }
    }
    if hunks.is_empty()
        && move_to.is_none()
        && let Some(destination) = header.strip_prefix("*** Move to: ")
    {
        *move_to = Some(destination.into());
        return Ok(());
    }
    if is_marker {
        if hunks.last().is_some_and(empty) {
            return Err(error(line, EMPTY_HUNK));
        }
        hunks.push(new_hunk(
            line,
            header.strip_prefix("@@ ").map(str::to_owned),
        ));
        return Ok(());
    }
    if header == EOF {
        if let Some(hunk) = hunks.last_mut() {
            if empty(hunk) {
                return Err(error(line, EMPTY_HUNK));
            }
            hunk.eof = true;
        }
        return Ok(());
    }
    let (prefix, content) = if text.is_empty() {
        (b' ', "")
    } else {
        match text.as_bytes()[0] {
            prefix @ (b' ' | b'+' | b'-') => (prefix, &text[1..]),
            _ => {
                return Err(error(
                    line,
                    "Expected a context (' '), added ('+'), removed ('-') line, or '@@'",
                ));
            }
        }
    };
    if hunks.is_empty() {
        hunks.push(new_hunk(line, None));
    }
    let hunk = hunks.last_mut().expect("a hunk was allocated");
    if prefix != b'+' {
        hunk.old_lines.push(content.into());
    }
    if prefix != b'-' {
        hunk.new_lines.push(content.into());
    }
    Ok(())
}

fn new_hunk(line_number: usize, context: Option<String>) -> Hunk {
    Hunk {
        line_number,
        context,
        old_lines: Vec::new(),
        new_lines: Vec::new(),
        eof: false,
    }
}

pub fn parse_patch(patch: &str) -> Result<Vec<Operation>, PatchParseError> {
    let leading = patch.len() - patch.trim_start().len();
    let mut first_line = 1 + patch.as_bytes()[..leading]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count();
    let mut lines = patch
        .trim()
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect::<Vec<_>>();
    if lines.len() >= 4
        && matches!(lines[0], "<<EOF" | "<<'EOF'" | "<<\"EOF\"")
        && lines[lines.len() - 1].ends_with("EOF")
    {
        lines.remove(0);
        lines.pop();
        first_line += 1;
    }
    let last = lines.len() - 1;
    if lines[0].trim() != BEGIN {
        return Err(error(first_line, format!("Expected '{BEGIN}'")));
    }
    if lines[last].trim() != END {
        return Err(error(first_line + last, format!("Expected '{END}'")));
    }
    let mut operations: Vec<Operation> = Vec::new();
    let mut ended = false;
    for (index, raw) in lines.into_iter().enumerate().skip(1) {
        let line_number = first_line + index;
        let text = if index < last {
            raw.strip_suffix('\r').unwrap_or(raw)
        } else {
            raw
        };
        let inside_update = operations
            .last()
            .is_some_and(|op| matches!(op.action, Action::Update { .. }));
        let header = if inside_update && index != last {
            text.trim_end()
        } else {
            text.trim()
        };
        if ended && index != last {
            if !text.trim().is_empty() {
                return Err(error(
                    line_number,
                    format!("Unexpected content after '{END}'"),
                ));
            }
            continue;
        }
        if header == END {
            finish(operations.last(), line_number)?;
            ended = true;
            continue;
        }
        let operation = if let Some(path) = header.strip_prefix("*** Add File: ") {
            Some((path, Action::Add(String::new())))
        } else if let Some(path) = header.strip_prefix("*** Delete File: ") {
            Some((path, Action::Delete))
        } else {
            header.strip_prefix("*** Update File: ").map(|path| {
                (
                    path,
                    Action::Update {
                        move_to: None,
                        hunks: Vec::new(),
                    },
                )
            })
        };
        if let Some((path, action)) = operation {
            finish(operations.last(), line_number)?;
            operations.push(Operation {
                path: path.into(),
                line_number,
                action,
            });
            continue;
        }
        if operations.is_empty() && header.starts_with("*** Environment ID:") {
            return Err(error(
                line_number,
                "Environment ID headers are unsupported; the caller selects the filesystem provider",
            ));
        }
        match operations.last_mut().map(|operation| &mut operation.action) {
            Some(Action::Add(content)) if text.starts_with('+') => {
                content.push_str(&text[1..]);
                content.push('\n');
            }
            Some(Action::Update { move_to, hunks }) => update(move_to, hunks, text, line_number)?,
            _ => {
                return Err(error(
                    line_number,
                    "Expected an Add File, Delete File, or Update File header; added content must start with +",
                ));
            }
        }
    }
    Ok(operations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_heredoc_moves_and_literal_hunk_lines_with_original_line_numbers() {
        let ops = parse_patch("\n<<'EOF'\r\n*** Begin Patch\r\n*** Add File: a\r\n+new \r\n*** Update File: b\r\n*** Move to: c\r\n@@ scope\r\n-old\r\n+new\r\n*** End of File\r\n*** Delete File: d\r\n*** End Patch\r\nEOF").unwrap();
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0].action, Action::Add("new \n".into()));
        let Action::Update { move_to, hunks } = &ops[1].action else {
            panic!("not an update")
        };
        assert_eq!(move_to.as_deref(), Some("c"));
        assert_eq!(hunks[0].line_number, 8);
        assert!(hunks[0].eof);
        assert_eq!(ops[2].action, Action::Delete);
    }

    #[test]
    fn distinguishes_an_empty_patch_and_a_malformed_empty_hunk() {
        assert!(
            parse_patch("*** Begin Patch\n*** End Patch")
                .unwrap()
                .is_empty()
        );
        let error =
            parse_patch("*** Begin Patch\n*** Update File: a\n@@\n*** End Patch").unwrap_err();
        assert_eq!(error.line_number, 4);
        assert_eq!(error.reason, EMPTY_HUNK);
    }
}
