use crate::units::u107a::PatchHunk;
use dsh_fs_fs::FsTarget;
use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Resolved per-call sandbox policy. This mirrors the sandbox service wire
/// shape; the sandbox lane owns its construction, while patch execution only
/// passes it through to the mutation provider and denial mapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxExecutionPolicy {
    pub mode: String,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// One request after the caller resolves its per-call sandbox policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchExecutionRequest {
    /// Raw patch text from the model.
    pub patch: String,
    /// Resolved per-call policy; `None` under an unconfined backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

/// Session-independent execution context needed by the patch pipeline. The
/// working directory substitutes for the TypeScript working-directory service;
/// cancellation is checked at the same operation boundaries exposed by the
/// synchronous Rust provider facade.
#[derive(Debug, Clone)]
pub struct PatchExecution {
    pub cwd: PathBuf,
    pub cancellation: CancellationToken,
}

impl PatchExecution {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            cancellation: CancellationToken::new(),
        }
    }

    pub fn input_path(&self, spelling: &str) -> PathBuf {
        let path = PathBuf::from(spelling);
        if path.is_absolute() || spelling.starts_with('~') {
            path
        } else {
            self.cwd.join(path)
        }
    }

    pub fn aborted(&self) -> bool {
        self.cancellation.is_cancelled()
    }
}

/// File effect represented by one patch operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PatchOperationKind {
    Add,
    Update,
    Delete,
    Move,
}

impl PatchOperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Move => "move",
        }
    }
}

/// One file operation; unresolved paths retain their original patch spelling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchOperationRecord {
    /// Zero-based position in the patch.
    pub index: usize,
    /// File effect represented by this operation.
    pub kind: PatchOperationKind,
    /// Source display path (created path for add), or raw patch spelling when
    /// resolution failed.
    pub path: String,
    /// Move destination display path, or raw patch spelling if it could not be
    /// resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// One-based patch line of the operation header.
    pub patch_line: usize,
}

/// LF text before and after one effect; `None` means absence or an unavailable
/// provider basis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchFileChange {
    /// Canonical absolute process path that changed.
    pub path: String,
    /// Previous text, or `None` for absence or an unavailable basis.
    pub before: Option<String>,
    /// Published text, or `None` after deletion.
    pub after: Option<String>,
}

/// Failure codes are the filesystem vocabulary plus patch-local diagnostics.
pub type PatchFailureCode = String;

/// Actionable diagnostic ready for model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchFailure {
    /// Stable machine-readable reason.
    pub code: PatchFailureCode,
    /// Message after sandbox denial mapping and filesystem remediation.
    pub message: String,
    /// Patch line of an unmatched hunk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunk_line: Option<usize>,
}

/// One operation refused before any write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchRefusal {
    pub operation: PatchOperationRecord,
    pub failure: PatchFailure,
}

/// Each operation retains completed effects even when a move fails halfway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum PatchOperationOutcome {
    Completed {
        operation: PatchOperationRecord,
        changes: Vec<PatchFileChange>,
    },
    Failed {
        operation: PatchOperationRecord,
        failure: PatchFailure,
        changes: Vec<PatchFileChange>,
    },
    Unknown {
        operation: PatchOperationRecord,
        failure: PatchFailure,
    },
    Skipped {
        operation: PatchOperationRecord,
    },
}

impl PatchOperationOutcome {
    pub fn operation(&self) -> &PatchOperationRecord {
        match self {
            Self::Completed { operation, .. }
            | Self::Failed { operation, .. }
            | Self::Unknown { operation, .. }
            | Self::Skipped { operation } => operation,
        }
    }

    pub fn status(&self) -> &'static str {
        match self {
            Self::Completed { .. } => "completed",
            Self::Failed { .. } => "failed",
            Self::Unknown { .. } => "unknown",
            Self::Skipped { .. } => "skipped",
        }
    }

    pub fn changes(&self) -> Option<&[PatchFileChange]> {
        match self {
            Self::Completed { changes, .. } | Self::Failed { changes, .. } => Some(changes),
            Self::Unknown { .. } | Self::Skipped { .. } => None,
        }
    }
}

/// Syntax and preflight refusals prevent all writes; a commit failure stops
/// later operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum PatchExecutionReport {
    Syntax {
        failure: PatchFailure,
    },
    Preflight {
        refusals: Vec<PatchRefusal>,
    },
    Commit {
        outcomes: Vec<PatchOperationOutcome>,
        #[serde(rename = "affectedPaths")]
        affected_paths: Vec<String>,
        cancelled: bool,
    },
}

/// Operation-specific resolved effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlannedOperationKind {
    Add {
        content: String,
    },
    Update {
        hunks: Vec<PatchHunk>,
    },
    Delete,
    Move {
        destination: FsTarget,
        hunks: Vec<PatchHunk>,
    },
}

/// Resolved operation with raw source spelling retained for no-follow
/// inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedOperation {
    pub record: PatchOperationRecord,
    pub target: FsTarget,
    pub raw_path: String,
    pub kind: PlannedOperationKind,
}

/// Resolved operations and path-resolution refusals in one parsed patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchPlan {
    /// Resolved operations in patch order.
    pub operations: Vec<PlannedOperation>,
    /// Resolution refusals; unresolvable paths retain their raw patch spelling.
    pub refusals: Vec<PatchRefusal>,
}
