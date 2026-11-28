//! Error types and message formatting ported from `vendor/loader/src/config/utils.ts`.

use dsh_cordis::js_bridge::ValidationIssue;
use std::fmt;

/// Source position of a config value: 1-based, with columns in UTF-16 code units.
///
/// Mirrors `SourceLocation` in `utils.ts`. In-memory trees have no source, so
/// locations are optional everywhere they are consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub filename: String,
    pub line: u32,
    pub column: u32,
}

/// Format a source position as `file:line:column`.
pub fn format_location(location: &SourceLocation) -> String {
    format!(
        "{}:{}:{}",
        location.filename, location.line, location.column
    )
}

/// Format one validation issue as an indented list item, mirroring `formatIssue`.
pub fn format_issue(
    message: &str,
    location: Option<&SourceLocation>,
    path: Option<&str>,
) -> String {
    let mut where_parts = Vec::new();
    if let Some(path) = path {
        where_parts.push(path.to_owned());
    }
    if let Some(location) = location {
        where_parts.push(format_location(location));
    }
    if where_parts.is_empty() {
        format!("  - {message}")
    } else {
        format!("  - {message} (at {})", where_parts.join(", "))
    }
}

/// Format a titled list of validation issues, mirroring `formatIssues`.
///
/// `locate` resolves each issue path to a source position; trees without a
/// source pass `None` and the positions are omitted.
pub fn format_issues(
    title: &str,
    issues: &[ValidationIssue],
    locate: Option<&dyn Fn(&[String]) -> Option<SourceLocation>>,
) -> String {
    let lines: Vec<String> = issues
        .iter()
        .map(|issue| {
            let location = locate.and_then(|locate| locate(&issue.path));
            let path = if issue.path.is_empty() {
                None
            } else {
                Some(issue.path.join("."))
            };
            format_issue(&issue.message, location.as_ref(), path.as_deref())
        })
        .collect();
    format!("{title}:\n{}", lines.join("\n"))
}

/// Entry options rejected by validation; `issues` lists every rejected option.
///
/// Mirrors `EntryValidationError` in `utils.ts`: a `TypeError` subclass whose
/// initial message is the unrelocated issue list. When the owning entry has a
/// source, `relocate` rewrites the message so the error points at the config
/// source instead of the loader internals.
#[derive(Debug, Clone)]
pub struct EntryValidationError {
    pub issues: Vec<ValidationIssue>,
    message: String,
    frames: Vec<String>,
    relocated: bool,
}

impl EntryValidationError {
    pub fn new(issues: Vec<ValidationIssue>) -> Self {
        let message = format_issues("invalid entry options", &issues, None);
        Self {
            issues,
            message,
            frames: Vec::new(),
            relocated: false,
        }
    }

    /// Rewrite the error's message and stack frames so it points at the
    /// config source instead of the loader internals, mirroring `relocate`.
    ///
    /// The rewrite is a no-op when there are no frames, matching the upstream
    /// guards in `EntryGroup._reject` and `Entry.traceValidation`.
    pub fn relocate(&mut self, message: String, frames: Vec<String>) {
        if frames.is_empty() {
            return;
        }
        self.message = message;
        self.frames = frames;
        self.relocated = true;
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// Stack as `Name: message` followed by the relocated frames, mirroring
    /// the rewritten `error.stack` in `relocate`.
    pub fn stack(&self) -> String {
        if self.relocated {
            format!(
                "EntryValidationError: {}\n{}",
                self.message,
                self.frames.join("\n")
            )
        } else {
            format!("EntryValidationError: {}", self.message)
        }
    }
}

impl fmt::Display for EntryValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for EntryValidationError {}
