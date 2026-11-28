//! Reload diagnostic formatting, ported from `packages/boot/hmr/src/error.ts`.
//!
//! The TypeScript original detects esbuild `BuildFailure` objects and renders
//! each diagnostic through `@babel/code-frame`. The Rust port keeps the exact
//! frame layout (without ANSI highlighting, matching babel output when color
//! support is off) for whatever structured compiler diagnostics the module
//! runtime reports.

use std::{fs, path::Path};

/// One compiler diagnostic: the message text and an optional source location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildDiagnostic {
    pub text: String,
    pub location: Option<BuildLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildLocation {
    pub file: std::path::PathBuf,
    /// 1-based line, as compilers report it.
    pub line: usize,
    /// Column as the compiler reports it; esbuild columns are 0-based.
    pub column: usize,
}

/// Split lines the way JavaScript's `/\r\n|[\n\r\u{2028}\u{2029}]/` split does.
fn split_lines(source: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = source.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let end = match ch {
            '\r' => {
                if let Some((_, '\n')) = chars.peek().copied() {
                    chars.next();
                    index + 2
                } else {
                    index + 1
                }
            }
            '\n' => index + 1,
            '\u{2028}' | '\u{2029}' => index + ch.len_utf8(),
            _ => continue,
        };
        lines.push(&source[start..index]);
        start = end;
    }
    lines.push(&source[start..]);
    lines
}

/// The frame layout of babel's `codeFrameColumns` for a single-line location
/// with colors disabled: two lines above, three below, a `>` gutter on the
/// error line, and a caret line carrying the message.
pub fn code_frame_columns(source: &str, line: usize, column: usize, message: &str) -> String {
    let lines = split_lines(source);
    let lines_above = 2usize;
    let lines_below = 3usize;
    // `line` is 1-based; `start_line` in babel is `loc.start.line` plus the
    // 1-based offset, which the port inlines.
    let start_line = line;
    let mut start = start_line.saturating_sub(lines_above + 1);
    let end = lines.len().min(start_line + lines_below);
    if start_line == 0 {
        start = 0;
    }
    let end_number = end;
    let number_max_width = end_number.to_string().len().max(1);
    let mut frame = String::new();
    for (index, content) in lines
        .iter()
        .take(end)
        .skip(start)
        .enumerate()
        .map(|(index, content)| (start + index, content))
    {
        if !frame.is_empty() {
            frame.push('\n');
        }
        let number = index + 1;
        let padded = format!("{number:>width$}", width = number_max_width);
        let gutter = format!(" {padded} |");
        let marked = number == start_line;
        if marked {
            frame.push('>');
            frame.push_str(&gutter);
            if !content.is_empty() {
                frame.push(' ');
                frame.push_str(content);
            }
            // babel draws the caret line only for a nonzero column.
            if column > 0 {
                frame.push_str("\n ");
                frame.push_str(&gutter.replace(|c: char| c.is_ascii_digit(), " "));
                frame.push(' ');
                let spacing: String = content
                    .chars()
                    .take(column.saturating_sub(1))
                    .map(|ch| if ch == '\t' { '\t' } else { ' ' })
                    .collect();
                frame.push_str(&spacing);
                frame.push('^');
                frame.push(' ');
                frame.push_str(message);
            }
        } else {
            frame.push(' ');
            frame.push_str(&gutter);
            if !content.is_empty() {
                frame.push(' ');
                frame.push_str(content);
            }
        }
    }
    frame
}

/// The warning texts `handleError` logs for one build failure, in order:
/// bare texts for diagnostics without a location, framed sources for located
/// diagnostics, and the read failure itself when the source is unavailable.
pub fn build_failure_warnings(errors: &[BuildDiagnostic]) -> Vec<String> {
    let mut warnings = Vec::new();
    for error in errors {
        let Some(location) = &error.location else {
            warnings.push(error.text.clone());
            continue;
        };
        match read_source(&location.file) {
            Ok(source) => {
                let frame =
                    code_frame_columns(&source, location.line, location.column, &error.text);
                warnings.push(format!(
                    "File: {}:{}:{}\n{frame}",
                    location.file.display(),
                    location.line,
                    location.column
                ));
            }
            Err(read) => warnings.push(read),
        }
    }
    warnings
}

fn read_source(file: &Path) -> Result<String, String> {
    match fs::read_to_string(file) {
        Ok(source) => Ok(source),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_marks_the_error_line_with_context() {
        let source = "one\ntwo\nconst broken = ;\nfour\nfive\nsix\nseven\n";
        let frame = code_frame_columns(source, 3, 15, "Unexpected token");
        // Matches `codeFrameColumns` with colors disabled byte for byte.
        let expected = concat!(
            "  1 | one\n",
            "  2 | two\n",
            "> 3 | const broken = ;\n",
            "    |               ^ Unexpected token\n",
            "  4 | four\n",
            "  5 | five\n",
            "  6 | six"
        );
        assert_eq!(frame, expected);
    }

    #[test]
    fn frame_omits_the_caret_for_a_zero_column() {
        let frame = code_frame_columns("a\nb\n", 1, 0, "message");
        assert_eq!(frame, "> 1 | a\n  2 | b\n  3 |");
    }

    #[test]
    fn bare_texts_and_missing_sources_match_handle_error() {
        let errors = vec![
            BuildDiagnostic {
                text: "unlocated".to_owned(),
                location: None,
            },
            BuildDiagnostic {
                text: "located".to_owned(),
                location: Some(BuildLocation {
                    file: Path::new("/definitely/missing/file.ts").to_owned(),
                    line: 1,
                    column: 1,
                }),
            },
        ];
        let warnings = build_failure_warnings(&errors);
        assert_eq!(warnings[0], "unlocated");
        assert!(warnings[1].contains("No such file"), "{}", warnings[1]);
    }

    #[test]
    fn warnings_frame_existing_sources() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("broken.ts");
        fs::write(&file, "const broken = ;\n").unwrap();
        let warnings = build_failure_warnings(&[BuildDiagnostic {
            text: "Unexpected token".to_owned(),
            location: Some(BuildLocation {
                file: file.clone(),
                line: 1,
                column: 15,
            }),
        }]);
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].starts_with(&format!("File: {}:1:15\n", file.display())),
            "{}",
            warnings[0]
        );
        assert!(
            warnings[0].contains("> 1 | const broken = ;"),
            "{}",
            warnings[0]
        );
    }

    #[test]
    fn split_lines_handles_javascript_newlines() {
        assert_eq!(
            split_lines("a\r\nb\nc\rd\u{2028}e\u{2029}f"),
            vec!["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(split_lines(""), vec![""]);
    }
}
