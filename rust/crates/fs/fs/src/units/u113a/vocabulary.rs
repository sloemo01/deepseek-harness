//! Canonical filesystem service-definition vocabulary mirroring
//! `packages/fs/fs/src/types.ts`.
//!
//! The crate-root `operations.rs` carries the original subset used by the
//! first backends; this module completes the wire-stable vocabulary the
//! service contract requires: the full sixteen failure codes, the observation
//! fact, the delete/move outcomes, and the path-level metadata shape. The
//! error-code enum here is the complete `FS_ERROR_CODES` taxonomy; integration
//! is expected to reconcile it with the crate-root subset enum.

use crate::FsVersion;
use serde::{Deserialize, Serialize};

/// Stable filesystem failure codes shared by providers, consumers, and wire
/// validators — the complete `FS_ERROR_CODES` list from `types.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FsErrorCode {
    #[serde(rename = "FS_NOT_FOUND")]
    NotFound,
    #[serde(rename = "FS_NOT_DIRECTORY")]
    NotDirectory,
    #[serde(rename = "FS_NOT_TEXT")]
    NotText,
    #[serde(rename = "FS_NOT_REGULAR_FILE")]
    NotRegularFile,
    #[serde(rename = "FS_TOO_LARGE")]
    TooLarge,
    #[serde(rename = "FS_PERMISSION_DENIED")]
    PermissionDenied,
    #[serde(rename = "FS_SANDBOX_DENIED")]
    SandboxDenied,
    #[serde(rename = "FS_IO_ERROR")]
    IoError,
    #[serde(rename = "FS_STALE_VERSION")]
    StaleVersion,
    #[serde(rename = "FS_NOT_OBSERVED")]
    NotObserved,
    #[serde(rename = "FS_AMBIGUOUS_EDIT")]
    AmbiguousEdit,
    #[serde(rename = "FS_EDIT_NOT_FOUND")]
    EditNotFound,
    #[serde(rename = "FS_ABORTED")]
    Aborted,
    #[serde(rename = "FS_PATCH_MISMATCH")]
    PatchMismatch,
    #[serde(rename = "FS_SAME_TARGET")]
    SameTarget,
    #[serde(rename = "FS_ALREADY_EXISTS")]
    AlreadyExists,
}

impl FsErrorCode {
    /// The wire-stable string form, exactly as in `FS_ERROR_CODES`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "FS_NOT_FOUND",
            Self::NotDirectory => "FS_NOT_DIRECTORY",
            Self::NotText => "FS_NOT_TEXT",
            Self::NotRegularFile => "FS_NOT_REGULAR_FILE",
            Self::TooLarge => "FS_TOO_LARGE",
            Self::PermissionDenied => "FS_PERMISSION_DENIED",
            Self::SandboxDenied => "FS_SANDBOX_DENIED",
            Self::IoError => "FS_IO_ERROR",
            Self::StaleVersion => "FS_STALE_VERSION",
            Self::NotObserved => "FS_NOT_OBSERVED",
            Self::AmbiguousEdit => "FS_AMBIGUOUS_EDIT",
            Self::EditNotFound => "FS_EDIT_NOT_FOUND",
            Self::Aborted => "FS_ABORTED",
            Self::PatchMismatch => "FS_PATCH_MISMATCH",
            Self::SameTarget => "FS_SAME_TARGET",
            Self::AlreadyExists => "FS_ALREADY_EXISTS",
        }
    }
}

impl std::fmt::Display for FsErrorCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<crate::FsErrorCode> for FsErrorCode {
    fn from(code: crate::FsErrorCode) -> Self {
        match code {
            crate::FsErrorCode::NotFound => Self::NotFound,
            crate::FsErrorCode::NotDirectory => Self::NotDirectory,
            crate::FsErrorCode::NotText => Self::NotText,
            crate::FsErrorCode::NotRegularFile => Self::NotRegularFile,
            crate::FsErrorCode::TooLarge => Self::TooLarge,
            crate::FsErrorCode::PermissionDenied => Self::PermissionDenied,
            crate::FsErrorCode::SandboxDenied => Self::SandboxDenied,
            crate::FsErrorCode::IoError => Self::IoError,
            crate::FsErrorCode::StaleVersion => Self::StaleVersion,
            crate::FsErrorCode::NotObserved => Self::NotObserved,
            crate::FsErrorCode::AmbiguousEdit => Self::AmbiguousEdit,
            crate::FsErrorCode::EditNotFound => Self::EditNotFound,
        }
    }
}

/// One authoritative observation of a target. A present observation carries
/// the version used by guarded replacement; an absent observation authorizes
/// only a guarded create, never an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsObservation {
    Present { version: FsVersion },
    Absent,
}

/// Whether a path entry is a regular file, directory, symlink, or other —
/// the `FsPathInfo` kind vocabulary, which unlike `FsInfo` can report
/// `symlink` because `lstat` does not follow the final path component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsPathKind {
    #[serde(rename = "file")]
    File,
    #[serde(rename = "directory")]
    Directory,
    #[serde(rename = "symlink")]
    Symlink,
    #[serde(rename = "other")]
    Other,
}

/// Metadata about a path without following the final path component when it
/// is a symbolic link — the `FsPathInfo` shape returned by `lstat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsPathInfo {
    pub version: FsVersion,
    pub kind: FsPathKind,
    pub size: Option<u64>,
}

/// Outcome of a guarded delete; the bounded basis follows the write outcome's
/// `before` rules: LF-normalized removed content, or `None` for an
/// unavailable, binary, or over-limit basis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteOutcome {
    pub before: Option<String>,
}

/// Serializable failure after a move has published its destination but
/// retained its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveSourceFailure {
    /// Filesystem failure code for source removal.
    pub code: FsErrorCode,
    /// Diagnostic identifying the source and the failed removal.
    pub message: String,
}

/// Published destination and removal status. `source_before` is the bounded
/// LF source basis captured under the move lock. The two effects are
/// separate: a published destination with a retained source is a final
/// outcome, not an error.
#[derive(Debug, PartialEq, Eq)]
pub enum MoveOutcome {
    SourceDeleted {
        source_before: Option<String>,
        destination: crate::WriteOutcome,
    },
    SourceRetained {
        source_before: Option<String>,
        destination: crate::WriteOutcome,
        source_failure: MoveSourceFailure,
    },
}

impl MoveOutcome {
    /// Whether the source removal completed after the destination published.
    pub fn source_deleted(&self) -> bool {
        matches!(self, Self::SourceDeleted { .. })
    }

    /// The bounded LF source basis captured under the move lock.
    pub fn source_before(&self) -> Option<&str> {
        match self {
            Self::SourceDeleted { source_before, .. }
            | Self::SourceRetained { source_before, .. } => source_before.as_deref(),
        }
    }

    /// The outcome of the destination publication.
    pub fn destination(&self) -> &crate::WriteOutcome {
        match self {
            Self::SourceDeleted { destination, .. } | Self::SourceRetained { destination, .. } => {
                destination
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_cover_the_wire_taxonomy() {
        let codes = [
            FsErrorCode::NotFound,
            FsErrorCode::NotDirectory,
            FsErrorCode::NotText,
            FsErrorCode::NotRegularFile,
            FsErrorCode::TooLarge,
            FsErrorCode::PermissionDenied,
            FsErrorCode::SandboxDenied,
            FsErrorCode::IoError,
            FsErrorCode::StaleVersion,
            FsErrorCode::NotObserved,
            FsErrorCode::AmbiguousEdit,
            FsErrorCode::EditNotFound,
            FsErrorCode::Aborted,
            FsErrorCode::PatchMismatch,
            FsErrorCode::SameTarget,
            FsErrorCode::AlreadyExists,
        ];
        let wire: Vec<&str> = codes.iter().map(|code| code.as_str()).collect();
        assert_eq!(
            wire,
            [
                "FS_NOT_FOUND",
                "FS_NOT_DIRECTORY",
                "FS_NOT_TEXT",
                "FS_NOT_REGULAR_FILE",
                "FS_TOO_LARGE",
                "FS_PERMISSION_DENIED",
                "FS_SANDBOX_DENIED",
                "FS_IO_ERROR",
                "FS_STALE_VERSION",
                "FS_NOT_OBSERVED",
                "FS_AMBIGUOUS_EDIT",
                "FS_EDIT_NOT_FOUND",
                "FS_ABORTED",
                "FS_PATCH_MISMATCH",
                "FS_SAME_TARGET",
                "FS_ALREADY_EXISTS",
            ]
        );
    }

    #[test]
    fn error_codes_serialize_to_wire_strings() {
        assert_eq!(
            serde_json::to_string(&FsErrorCode::PatchMismatch).unwrap(),
            "\"FS_PATCH_MISMATCH\""
        );
        assert_eq!(
            serde_json::to_string(&FsErrorCode::SameTarget).unwrap(),
            "\"FS_SAME_TARGET\""
        );
    }

    #[test]
    fn move_outcome_accessors_cover_both_arms() {
        let destination = crate::WriteOutcome {
            created: true,
            version: FsVersion("v1".into()),
            before: None,
            after: "text".into(),
        };
        let deleted = MoveOutcome::SourceDeleted {
            source_before: Some("old".into()),
            destination: crate::WriteOutcome {
                created: true,
                version: FsVersion("v1".into()),
                before: None,
                after: "text".into(),
            },
        };
        assert!(deleted.source_deleted());
        assert_eq!(deleted.source_before(), Some("old"));
        assert_eq!(deleted.destination(), &destination);

        let retained = MoveOutcome::SourceRetained {
            source_before: None,
            destination,
            source_failure: MoveSourceFailure {
                code: FsErrorCode::PermissionDenied,
                message: "cannot remove source".into(),
            },
        };
        assert!(!retained.source_deleted());
        assert_eq!(retained.source_before(), None);
    }
}
