//! Public value types for per-turn workspace change summaries and comparisons.
//!
//! Ported from `packages/deliverables/workspace-changes/src/types.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Session event type announcing a completed turn's changed files.
pub const WORKSPACE_CHANGES_EVENT: &str = "workspace/changes";

/// Payload of the `workspace/changes` event. The summary itself remains host-side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceChangesEventData {
    pub turn: u64,
}

/// One file changed during a turn, with line counts from git or from the
/// whole-file captures around its file-tool edits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceChangedFile {
    /// Path relative to the session working directory, or an absolute host path outside it.
    pub path: String,
    /// Slash-separated sort key and label.
    pub display: String,
    /// Lines added; zero for a binary or oversized file.
    pub added: usize,
    /// Lines deleted; zero for a binary or oversized file.
    pub deleted: usize,
    /// Present when git reported the file as binary, or a captured side holds a NUL byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<bool>,
    /// Present when a captured side exceeded the configured byte cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversized: Option<bool>,
}

/// Git tree ids of the turn-start and turn-end snapshots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub before: String,
    pub after: String,
}

/// Files changed during one top-level turn, kept on the host until its session is disposed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceChangesSummary {
    /// The turn whose file changes this summary describes.
    pub turn: u64,
    /// The session working directory `path` values are relative to.
    pub cwd: String,
    /// Changed files in `display` order, capped at `maxFiles`.
    pub files: Vec<WorkspaceChangedFile>,
    /// Complete changed-file count, including files omitted by the cap.
    pub total: usize,
    /// Lines added over every changed file, including omitted files.
    pub added: usize,
    /// Lines deleted over every changed file, including omitted files.
    pub deleted: usize,
    /// Snapshot ids when a git snapshot was taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<WorkspaceSnapshot>,
}

/// One unified-diff hunk with three context lines; every line keeps its prefix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceDiffHunk {
    /// First line of the hunk in the turn-start content, 1-based.
    pub old_start: usize,
    /// Lines of the hunk taken from the turn-start content.
    pub old_lines: usize,
    /// First line of the hunk in the turn-end content, 1-based.
    pub new_start: usize,
    /// Lines of the hunk taken from the turn-end content.
    pub new_lines: usize,
    /// Hunk body in order, each line prefixed with `+`, `-`, or a space.
    pub lines: Vec<String>,
}

/// The comparison of one listed file's turn-start and turn-end contents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum WorkspaceFileDiff {
    /// A textual comparison.
    Text {
        path: String,
        display: String,
        before: bool,
        after: bool,
        hunks: Vec<WorkspaceDiffHunk>,
        coarse: bool,
    },
    /// A binary side; no lines are served.
    Binary { path: String, display: String },
    /// A side larger than the configured cap; no lines are served.
    Oversized { path: String, display: String },
}
