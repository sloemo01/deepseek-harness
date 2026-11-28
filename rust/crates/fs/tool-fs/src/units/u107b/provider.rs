//! Cross-lane provider facade and exact local implementation for patch
//! mutations.
//!
//! The core `dsh-fs-fs` trait has not yet grown the patch/delete/move methods
//! or the sandbox-policy parameters present in the TypeScript service contract.
//! This narrow trait is therefore owned by the patch unit until the fs service
//! lane exposes the complete contract. Implementations receive the same
//! observed-version/write intents, cancellation token, and resolved sandbox
//! policy as the oracle provider methods.

use crate::units::u107a::{ApplyHunksResult, PatchHunk, apply_hunks};
use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_fs_fs::{
    EditOutcome, EntryKind, FileSystem, FsError, FsErrorCode, FsInfo, FsTarget, FsVersion,
    WriteIntent, WriteOutcome, normalize_line_endings,
};
use std::fmt;
use std::sync::Mutex;

use super::types::SandboxExecutionPolicy;

pub const FS_ABORTED: &str = "FS_ABORTED";
pub const FS_PATCH_MISMATCH: &str = "FS_PATCH_MISMATCH";
pub const FS_SAME_TARGET: &str = "FS_SAME_TARGET";
pub const PATCH_SYNTAX: &str = "PATCH_SYNTAX";
pub const PATCH_SYMLINK_SOURCE: &str = "PATCH_SYMLINK_SOURCE";

/// Filesystem-style failure with the complete patch-era code vocabulary. The
/// shared Rust `FsErrorCode` enum predates `FS_ABORTED`, `FS_PATCH_MISMATCH`,
/// and `FS_SAME_TARGET`, so this boundary retains the wire string exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchError {
    pub code: String,
    pub message: String,
}

impl PatchError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<FsError> for PatchError {
    fn from(error: FsError) -> Self {
        Self::new(error.code.as_str(), error.to_string())
    }
}

impl fmt::Display for PatchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PatchError {}

/// Version guard required for a source mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceGuard {
    pub version: FsVersion,
}

/// Owned form of `FsWriteIntent` so it can cross trait-object boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestinationGuard {
    CreateIfAbsent,
    ReplaceIfVersion(FsVersion),
}

fn write_intent(intent: Option<&DestinationGuard>) -> Option<WriteIntent<'_>> {
    match intent {
        Some(DestinationGuard::CreateIfAbsent) => Some(WriteIntent::CreateIfAbsent),
        Some(DestinationGuard::ReplaceIfVersion(version)) => {
            Some(WriteIntent::ReplaceIfVersion(version))
        }
        None => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DeleteOutcome {
    pub before: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MoveOutcome {
    pub source_before: Option<String>,
    pub destination: WriteOutcome,
    pub source_deleted: bool,
    pub source_failure: Option<PatchError>,
}

/// Complete provider mutation surface used by patch commit. `write_text`,
/// `patch_text`, `delete_file`, and `move_file` correspond exactly to the
/// TypeScript `FileSystem` methods of the same names.
pub trait PatchMutationProvider: Send + Sync {
    fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        intent: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<WriteOutcome, PatchError>;

    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<EditOutcome, PatchError>;

    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<DeleteOutcome, PatchError>;

    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[PatchHunk],
        expected_source: Option<&SourceGuard>,
        expected_destination: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<MoveOutcome, PatchError>;
}

pub fn throw_if_aborted(cancellation: &CancellationToken, verb: &str) -> Result<(), PatchError> {
    if cancellation.is_cancelled() {
        Err(PatchError::new(FS_ABORTED, format!("{verb} aborted")))
    } else {
        Ok(())
    }
}

fn require_file(
    fs: &dyn FileSystem,
    target: &FsTarget,
    expected: Option<&SourceGuard>,
    verb: &str,
) -> Result<FsInfo, PatchError> {
    let existing = fs.stat(target).map_err(PatchError::from)?.ok_or_else(|| {
        PatchError::new(
            FsErrorCode::StaleVersion.as_str(),
            format!(
                "cannot {verb} \"{}\": file changed since it was read",
                target.display_path.display()
            ),
        )
    })?;
    if existing.kind != EntryKind::File {
        return Err(PatchError::new(
            FsErrorCode::NotRegularFile.as_str(),
            format!(
                "cannot {verb} \"{}\": not a regular file",
                target.display_path.display()
            ),
        ));
    }
    if expected.is_some_and(|expected| expected.version != existing.version) {
        return Err(PatchError::new(
            FsErrorCode::StaleVersion.as_str(),
            format!(
                "cannot {verb} \"{}\": file changed since it was read",
                target.display_path.display()
            ),
        ));
    }
    Ok(existing)
}

fn write_target(
    fs: &dyn FileSystem,
    target: &FsTarget,
    expected: Option<&DestinationGuard>,
) -> Result<Option<FsInfo>, PatchError> {
    let existing = fs.stat(target).map_err(PatchError::from)?;
    if existing
        .as_ref()
        .is_some_and(|info| info.kind != EntryKind::File)
    {
        return Err(PatchError::new(
            FsErrorCode::NotRegularFile.as_str(),
            format!(
                "cannot write \"{}\": not a regular file",
                target.display_path.display()
            ),
        ));
    }
    match expected {
        Some(DestinationGuard::ReplaceIfVersion(version)) => {
            let Some(info) = &existing else {
                return Err(PatchError::new(
                    FsErrorCode::StaleVersion.as_str(),
                    format!(
                        "cannot write \"{}\": file no longer exists",
                        target.display_path.display()
                    ),
                ));
            };
            if info.version != *version {
                return Err(PatchError::new(
                    FsErrorCode::StaleVersion.as_str(),
                    format!(
                        "cannot write \"{}\": file changed since it was read",
                        target.display_path.display()
                    ),
                ));
            }
        }
        Some(DestinationGuard::CreateIfAbsent) if existing.is_some() => {
            return Err(PatchError::new(
                FsErrorCode::NotObserved.as_str(),
                format!(
                    "cannot overwrite existing \"{}\" without reading it first",
                    target.display_path.display()
                ),
            ));
        }
        _ => {}
    }
    Ok(existing)
}

fn detect_crlf(raw: &str) -> bool {
    let sample: String = raw.chars().take(4096).collect();
    let crlf = sample.matches("\r\n").count();
    let lf = sample.matches('\n').count() - crlf;
    crlf > lf
}

fn restore_line_endings(content: &str, crlf: bool) -> String {
    if crlf {
        content.replace('\n', "\r\n")
    } else {
        content.to_owned()
    }
}

fn read_for_edit(_fs: &dyn FileSystem, target: &FsTarget) -> Result<(String, bool), PatchError> {
    // `LocalPatchProvider` is explicitly a host-path provider facade. Reading
    // the resolved key here preserves the oracle's patch/move diagnostic verb
    // (`edit`) instead of inheriting the public read tool's `read` wording.
    let bytes = std::fs::read(&target.key)
        .map_err(|error| PatchError::from(FsError::from_io("edit", &target.display_path, error)))?;
    if bytes.contains(&0) {
        return Err(PatchError::new(
            FsErrorCode::NotText.as_str(),
            format!(
                "cannot edit \"{}\": binary file",
                target.display_path.display()
            ),
        ));
    }
    let mut raw = String::from_utf8(bytes).map_err(|_| {
        PatchError::new(
            FsErrorCode::NotText.as_str(),
            format!(
                "cannot edit \"{}\": invalid UTF-8 text",
                target.display_path.display()
            ),
        )
    })?;
    if raw.starts_with('\u{feff}') {
        raw.drain(..'\u{feff}'.len_utf8());
    }
    let crlf = detect_crlf(&raw);
    Ok((normalize_line_endings(&raw), crlf))
}

fn patch_content(
    target: &FsTarget,
    before: &str,
    hunks: &[PatchHunk],
) -> Result<String, PatchError> {
    match apply_hunks(before, hunks) {
        ApplyHunksResult::Ok { after } => Ok(after),
        ApplyHunksResult::Failed { failure } => Err(PatchError::new(
            FS_PATCH_MISMATCH,
            format!(
                "cannot patch \"{}\": hunk at patch line {} ({}) does not match",
                target.display_path.display(),
                failure.hunk_line_number,
                failure.stage
            ),
        )),
    }
}

fn remove_file(target: &FsTarget) -> Result<(), PatchError> {
    std::fs::remove_file(&target.key)
        .map_err(|error| PatchError::from(FsError::from_io("delete", &target.display_path, error)))
}

/// Generic exact implementation over the public local `FileSystem` contract.
/// Remote or sandboxed providers can implement `PatchMutationProvider`
/// directly when their wire protocol owns atomic patch/move operations.
pub struct LocalPatchProvider<'a> {
    pub fs: &'a dyn FileSystem,
    pub diff_basis_limit: usize,
    mutations: Mutex<()>,
}

impl<'a> LocalPatchProvider<'a> {
    pub fn new(fs: &'a dyn FileSystem) -> Self {
        Self {
            fs,
            diff_basis_limit: 4 * 1024 * 1024,
            mutations: Mutex::new(()),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ()>, PatchError> {
        self.mutations.lock().map_err(|_| {
            PatchError::new(
                FsErrorCode::IoError.as_str(),
                "local filesystem mutation lock poisoned",
            )
        })
    }

    fn read_diff_basis(&self, target: &FsTarget) -> Option<String> {
        let info = self.fs.stat(target).ok().flatten()?;
        if info.kind != EntryKind::File || info.size >= self.diff_basis_limit as u64 {
            return None;
        }
        let text = self.fs.read_text(target).ok()?;
        if text.contains('\0') || text.len() >= self.diff_basis_limit {
            return None;
        }
        Some(normalize_line_endings(&text))
    }
}

impl PatchMutationProvider for LocalPatchProvider<'_> {
    fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        intent: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        _policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<WriteOutcome, PatchError> {
        throw_if_aborted(cancellation, "write")?;
        self.fs
            .write_text(target, content, write_intent(intent))
            .map_err(PatchError::from)
    }

    fn patch_text(
        &self,
        target: &FsTarget,
        hunks: &[PatchHunk],
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        _policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<EditOutcome, PatchError> {
        let _guard = self.lock()?;
        let info = require_file(self.fs, target, expected, "patch")?;
        throw_if_aborted(cancellation, "edit")?;
        let (before, crlf) = read_for_edit(self.fs, target)?;
        throw_if_aborted(cancellation, "edit")?;
        let after = patch_content(target, &before, hunks)?;
        let storage = restore_line_endings(&after, crlf);
        let version = Some(WriteIntent::ReplaceIfVersion(&info.version));
        let outcome = self
            .fs
            .write_text(target, &storage, version)
            .map_err(PatchError::from)?;
        Ok(EditOutcome {
            version: outcome.version,
            before,
            after,
        })
    }

    fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&SourceGuard>,
        cancellation: &CancellationToken,
        _policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<DeleteOutcome, PatchError> {
        let _guard = self.lock()?;
        require_file(self.fs, target, expected, "delete")?;
        let before = self.read_diff_basis(target);
        throw_if_aborted(cancellation, "delete")?;
        remove_file(target)?;
        Ok(DeleteOutcome { before })
    }

    fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        hunks: &[PatchHunk],
        expected_source: Option<&SourceGuard>,
        expected_destination: Option<&DestinationGuard>,
        cancellation: &CancellationToken,
        _policy: Option<&SandboxExecutionPolicy>,
    ) -> Result<MoveOutcome, PatchError> {
        if source.key == destination.key {
            return Err(PatchError::new(
                FS_SAME_TARGET,
                format!(
                    "cannot move \"{}\" to itself",
                    source.display_path.display()
                ),
            ));
        }
        let _guard = self.lock()?;
        require_file(self.fs, source, expected_source, "move")?;
        let source_permissions = std::fs::metadata(&source.key)
            .ok()
            .map(|metadata| metadata.permissions());
        let existing_destination = write_target(self.fs, destination, expected_destination)?;
        let (original, crlf) = read_for_edit(self.fs, source)?;
        let after = patch_content(source, &original, hunks)?;
        let content = restore_line_endings(&after, crlf);
        let destination_before =
            if existing_destination.is_some() && content.len() < self.diff_basis_limit {
                self.read_diff_basis(destination)
            } else {
                None
            };
        throw_if_aborted(cancellation, "move")?;
        let outcome = self
            .fs
            .write_text(destination, &content, write_intent(expected_destination))
            .map_err(PatchError::from)?;
        if let Some(permissions) = source_permissions {
            std::fs::set_permissions(&destination.key, permissions).map_err(|error| {
                PatchError::from(FsError::from_io("write", &destination.display_path, error))
            })?;
        }
        let version = self
            .fs
            .stat(destination)
            .map_err(PatchError::from)?
            .map(|info| info.version)
            .unwrap_or(outcome.version);
        let destination_outcome = WriteOutcome {
            created: existing_destination.is_none(),
            version,
            before: destination_before,
            after,
        };
        let source_before = if original.len() < self.diff_basis_limit {
            Some(original)
        } else {
            None
        };
        match remove_file(source) {
            Ok(()) => Ok(MoveOutcome {
                source_before,
                destination: destination_outcome,
                source_deleted: true,
                source_failure: None,
            }),
            Err(error) => Ok(MoveOutcome {
                source_before,
                destination: destination_outcome,
                source_deleted: false,
                source_failure: Some(error),
            }),
        }
    }
}
