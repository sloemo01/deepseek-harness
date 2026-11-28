//! Migration unit `u112a`: exact host-filesystem execution facade.
//!
//! `LocalFileSystem` in this crate owns canonical resolution, no-follow stat,
//! directory listing, bounded binary reads, text decoding, mutation
//! serialization, atomic replacement, version publication, and CRLF diff
//! bases. This unit adds the deletion/rename contract of the oracle
//! `LocalFileSystem.deleteFile`/`moveFile` without widening the core
//! `dsh-fs-fs` trait before remote providers have the same capability.
//!
//! Oracle parity notes:
//! - Missing sources reject with `FS_STALE_VERSION` ("file changed since it
//!   was read"), matching the oracle `requireFile` guard — never
//!   `FS_NOT_FOUND`.
//! - Deletion/move diff bases are bounded by the configured diff-basis byte
//!   limit, LF-normalized, and `None` for binary, invalid-UTF-8, oversized, or
//!   unreadable files.
//! - Moves copy content to the destination atomically (preserving the source
//!   mode) and only then remove the source; a source-removal failure is a
//!   partial outcome, not an error.
//! - Cancellation checkpoints do not exist in this synchronous seam.

pub use crate::LocalFileSystem;

use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, FileSystem, FsError, FsErrorCode, FsInfo, FsResult,
    FsTarget, FsVersion, WriteIntent, WriteOutcome, normalize_line_endings,
};
use std::fs;
use std::io::Write;
use std::path::Path;

/// Oracle `DEFAULT_DIFF_BASIS_MAX_BYTES` (10 MiB): the exclusive UTF-8 byte
/// limit on each overwrite-diff side.
pub const DEFAULT_DIFF_BASIS_LIMIT: usize = 10 * 1024 * 1024;

/// Construct the unconfined host filesystem provider. The working directory is
/// absolutized once; all later relative model paths are resolved against that
/// fixed root rather than ambient process working-directory changes.
pub fn create_local_file_system(cwd: &Path) -> FsResult<LocalFileSystem> {
    LocalFileSystem::new(cwd, DEFAULT_DIFF_BASIS_LIMIT)
}

/// Oracle `requireFile`: a missing target is reported as a stale version, not
/// as absent, because the caller's mutation was based on a prior observation.
fn require_current_version(
    provider: &LocalFileSystem,
    target: &FsTarget,
    expected: Option<&FsVersion>,
    verb: &str,
) -> FsResult<FsInfo> {
    let info = provider.stat(target)?.ok_or_else(|| {
        FsError::at(
            FsErrorCode::StaleVersion,
            verb,
            &target.display_path,
            "file changed since it was read",
        )
    })?;
    if info.kind != dsh_fs_fs::EntryKind::File {
        return Err(FsError::at(
            FsErrorCode::NotRegularFile,
            verb,
            &target.display_path,
            "not a regular file",
        ));
    }
    if let Some(expected) = expected {
        if &info.version != expected {
            return Err(FsError::at(
                FsErrorCode::StaleVersion,
                verb,
                &target.display_path,
                "file changed since it was read",
            ));
        }
    }
    Ok(info)
}

/// Oracle `readTextForDiff`: best-effort bounded diff basis. Returns `None`
/// for a non-regular, at/above-limit, binary, invalid-UTF-8, or unreadable
/// file; the byte cap is exclusive (`size >= limit` yields no basis), so the
/// provider read is bounded at `limit - 1` bytes. The basis is LF-normalized
/// so a CRLF file does not read as every line changed.
fn read_diff_basis(provider: &LocalFileSystem, target: &FsTarget, limit: usize) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let raw = provider.read_bytes(target, (limit - 1) as u64).ok()?;
    if raw.contains(&0) {
        return None;
    }
    let mut text = String::from_utf8(raw).ok()?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Some(normalize_line_endings(&text))
}

/// Oracle `readForEdit`: read the whole file, rejecting NUL bytes anywhere in
/// the content and invalid UTF-8 with the oracle's `edit` verb, then strip a
/// leading BOM the way `TextDecoder` does by default.
fn read_for_edit(key: &Path, display: &Path) -> FsResult<String> {
    let bytes = fs::read(key).map_err(|error| FsError::from_io("edit", display, error))?;
    if bytes.contains(&0) {
        return Err(FsError::at(
            FsErrorCode::NotText,
            "edit",
            display,
            "binary file",
        ));
    }
    let mut text = String::from_utf8(bytes)
        .map_err(|_| FsError::at(FsErrorCode::NotText, "edit", display, "invalid UTF-8 text"))?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

/// Oracle `detectLineEndings`: CRLF wins only when strict-majority in the
/// first 4096 characters of the raw (non-normalized) text.
fn is_crlf(raw: &str) -> bool {
    let sample_end = raw
        .char_indices()
        .nth(4096)
        .map_or(raw.len(), |(index, _)| index);
    let sample = &raw[..sample_end];
    let crlf = sample.matches("\r\n").count();
    crlf > sample.matches('\n').count() - crlf
}

/// Oracle `restoreLineEndings`: LF content is written unchanged; CRLF content
/// is normalized first so an already-CRLF sequence is never doubled.
fn restore_line_endings(content: &str, crlf: bool) -> String {
    if crlf {
        normalize_line_endings(content).replace('\n', "\r\n")
    } else {
        content.to_string()
    }
}

/// Oracle `removeFile`: non-recursive removal whose failures map to
/// `FS_PERMISSION_DENIED`/`FS_IO_ERROR` with the underlying message appended.
fn remove_file_exact(key: &Path, display: &Path) -> Result<(), FsError> {
    fs::remove_file(key).map_err(|error| {
        let code = if error.kind() == std::io::ErrorKind::PermissionDenied {
            FsErrorCode::PermissionDenied
        } else {
            FsErrorCode::IoError
        };
        FsError::new(
            code,
            format!("cannot delete \"{}\": {error}", display.display()),
        )
    })
}

/// Oracle `writeFileAtomic` for the move path: stage in a private sibling
/// temp, sync, apply the source mode, then atomically publish over the
/// destination. `create_if_absent` publishes with a no-replace hard link so a
/// concurrent creator's file is preserved and the write rejects with
/// `FS_NOT_OBSERVED`. Missing parent directories are created.
fn write_atomic_with_mode(
    target: &FsTarget,
    content: &str,
    #[cfg_attr(not(unix), allow(unused_variables))] mode: u32,
    create_if_absent: bool,
) -> FsResult<()> {
    let verb = "write";
    let from_io = |error: std::io::Error| FsError::from_io(verb, &target.display_path, error);
    let parent = target.key.parent().ok_or_else(|| {
        FsError::at(
            FsErrorCode::NotRegularFile,
            verb,
            &target.display_path,
            "not a regular file",
        )
    })?;
    fs::create_dir_all(parent).map_err(from_io)?;
    let staging_dir = tempfile::tempdir_in(parent).map_err(from_io)?;
    let mut staging = tempfile::NamedTempFile::new_in(staging_dir.path()).map_err(from_io)?;
    staging.write_all(content.as_bytes()).map_err(from_io)?;
    staging.as_file().sync_all().map_err(from_io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staging
            .as_file()
            .set_permissions(fs::Permissions::from_mode(mode & 0o777))
            .map_err(from_io)?;
    }
    let published = if create_if_absent {
        staging.persist_noclobber(&target.key).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                FsError::new(
                    FsErrorCode::NotObserved,
                    format!(
                        "cannot overwrite existing \"{}\" without reading it first",
                        target.display_path.display()
                    ),
                )
            } else {
                from_io(error.error)
            }
        })
    } else {
        staging
            .persist(&target.key)
            .map_err(|error| from_io(error.error))
    };
    published?;
    Ok(())
}

/// Oracle `writeTarget` destination validation, with the oracle's `write` verb
/// in diagnostics because the failure is about the destination write.
fn validate_destination(
    provider: &LocalFileSystem,
    destination: &FsTarget,
    expected: Option<&WriteIntent<'_>>,
) -> FsResult<Option<FsInfo>> {
    let existing = provider.stat(destination)?;
    if existing
        .as_ref()
        .is_some_and(|info| info.kind != dsh_fs_fs::EntryKind::File)
    {
        return Err(FsError::at(
            FsErrorCode::NotRegularFile,
            "write",
            &destination.display_path,
            "not a regular file",
        ));
    }
    match expected {
        Some(WriteIntent::ReplaceIfVersion(version)) => {
            let Some(info) = &existing else {
                return Err(FsError::at(
                    FsErrorCode::StaleVersion,
                    "write",
                    &destination.display_path,
                    "file no longer exists",
                ));
            };
            if &info.version != *version {
                return Err(FsError::at(
                    FsErrorCode::StaleVersion,
                    "write",
                    &destination.display_path,
                    "file changed since it was read",
                ));
            }
        }
        Some(WriteIntent::CreateIfAbsent) if existing.is_some() => {
            return Err(FsError::new(
                FsErrorCode::NotObserved,
                format!(
                    "cannot overwrite existing \"{}\" without reading it first",
                    destination.display_path.display()
                ),
            ));
        }
        _ => {}
    }
    Ok(existing)
}

/// Post-write version publication with the oracle `versionAfterWrite` sentinel
/// for a file that vanishes between rename and stat.
fn version_after_write(info: Option<FsInfo>, target: &FsTarget) -> FsVersion {
    info.map_or_else(
        || FsVersion(format!("missing:{}", target.key.display())),
        |info| info.version,
    )
}

/// Outcome of a file move, mirroring the oracle `FsMoveOutcome`: the move
/// reports both completed effects even when the source removal fails after
/// the destination was published.
#[derive(Debug)]
pub struct LocalMoveOutcome {
    /// LF-normalized source content when under the diff-basis byte limit.
    pub source_before: Option<String>,
    /// The destination write outcome.
    pub destination: WriteOutcome,
    /// Whether the source file was removed.
    pub source_deleted: bool,
    /// The mapped removal failure when `source_deleted` is false.
    pub source_failure: Option<FsError>,
}

/// Delete a regular file after the same optional observed-version check used
/// by writes and edits. The returned basis is the bounded LF-normalized
/// pre-delete content, or `None` for binary, invalid-UTF-8, oversized, or
/// unreadable files — the write still succeeds because the basis is
/// presentation-only.
pub fn delete_local_file(
    provider: &LocalFileSystem,
    target: &FsTarget,
    expected: Option<&FsVersion>,
) -> FsResult<Option<String>> {
    require_current_version(provider, target, expected, "delete")?;
    let before = read_diff_basis(provider, target, DEFAULT_DIFF_BASIS_LIMIT);
    remove_file_exact(&target.key, &target.display_path)?;
    Ok(before)
}

/// Move a regular file to a destination the way the oracle `moveFile` does:
/// validate both endpoints, read the source, publish the (optionally edited)
/// content at the destination with the source mode and the source line-ending
/// style, then remove the source. `new_content` is the final LF-normalized
/// content the caller wants at the destination (post-hunk application);
/// `None` performs a pure move of the unchanged content. A source-removal
/// failure after destination publication is reported in the outcome rather
/// than as an error, because both file effects must be surfaced.
///
/// The oracle serializes the read→guard→write window through per-target-key
/// locks; this synchronous seam relies on the provider-level mutation
/// serialization for writes and cannot join that lock for the delete/move
/// pair, so a concurrent external mutation can still interleave.
pub fn move_local_file(
    provider: &LocalFileSystem,
    source: &FsTarget,
    destination: &FsTarget,
    new_content: Option<&str>,
    expected_source: Option<&FsVersion>,
    expected_destination: Option<&WriteIntent<'_>>,
) -> FsResult<LocalMoveOutcome> {
    if source.key == destination.key {
        // The oracle raises FS_SAME_TARGET; the core seam's error taxonomy has
        // no such variant yet, so the exact message carries the meaning.
        return Err(FsError::new(
            FsErrorCode::IoError,
            format!(
                "cannot move \"{}\" to itself",
                source.display_path.display()
            ),
        ));
    }
    require_current_version(provider, source, expected_source, "move")?;
    let existing = validate_destination(provider, destination, expected_destination)?;

    let original_raw = read_for_edit(&source.key, &source.display_path)?;
    let crlf = is_crlf(&original_raw);
    let original = normalize_line_endings(&original_raw);
    let after = match new_content {
        Some(content) => normalize_line_endings(content),
        None => original.clone(),
    };
    let storage = restore_line_endings(&after, crlf);

    let limit = DEFAULT_DIFF_BASIS_LIMIT;
    let before = if existing.is_some() && storage.len() < limit {
        read_diff_basis(provider, destination, limit)
    } else {
        None
    };

    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(&source.key)
            .map_err(|error| FsError::from_io("move", &source.display_path, error))?
            .permissions()
            .mode()
    };
    #[cfg(not(unix))]
    let mode = 0o666;

    write_atomic_with_mode(
        destination,
        &storage,
        mode,
        matches!(expected_destination, Some(WriteIntent::CreateIfAbsent)),
    )?;
    let outcome = WriteOutcome {
        created: existing.is_none(),
        version: version_after_write(provider.stat(destination)?, destination),
        before,
        after,
    };
    let source_before = if original.len() < limit {
        Some(original)
    } else {
        None
    };
    match remove_file_exact(&source.key, &source.display_path) {
        Ok(()) => Ok(LocalMoveOutcome {
            source_before,
            destination: outcome,
            source_deleted: true,
            source_failure: None,
        }),
        Err(failure) => Ok(LocalMoveOutcome {
            source_before,
            destination: outcome,
            source_deleted: false,
            source_failure: Some(failure),
        }),
    }
}

/// Delegating wrapper useful when call sites need an owned exact provider but
/// must pass it through `dyn FileSystem` boundaries. Delegation is explicit so
/// the wrapper cannot drift from the canonical implementation in `local.rs`.
pub struct ExactLocalFileSystem {
    inner: LocalFileSystem,
}

impl ExactLocalFileSystem {
    pub fn new(cwd: &Path) -> FsResult<Self> {
        Ok(Self {
            inner: create_local_file_system(cwd)?,
        })
    }

    pub fn inner(&self) -> &LocalFileSystem {
        &self.inner
    }

    pub fn delete_file(
        &self,
        target: &FsTarget,
        expected: Option<&FsVersion>,
    ) -> FsResult<Option<String>> {
        delete_local_file(&self.inner, target, expected)
    }

    pub fn move_file(
        &self,
        source: &FsTarget,
        destination: &FsTarget,
        new_content: Option<&str>,
        expected_source: Option<&FsVersion>,
        expected_destination: Option<&WriteIntent<'_>>,
    ) -> FsResult<LocalMoveOutcome> {
        move_local_file(
            &self.inner,
            source,
            destination,
            new_content,
            expected_source,
            expected_destination,
        )
    }
}

impl FileSystem for ExactLocalFileSystem {
    fn resolve(&self, path: &Path) -> FsResult<FsTarget> {
        self.inner.resolve(path)
    }
    fn stat(&self, target: &FsTarget) -> FsResult<Option<FsInfo>> {
        self.inner.stat(target)
    }
    fn lstat(&self, path: &Path) -> FsResult<Option<FsInfo>> {
        self.inner.lstat(path)
    }
    fn list_dir(&self, target: &FsTarget) -> FsResult<Vec<DirEntry>> {
        self.inner.list_dir(target)
    }
    fn read_text(&self, target: &FsTarget) -> FsResult<String> {
        self.inner.read_text(target)
    }
    fn read_bytes(&self, target: &FsTarget, max_bytes: u64) -> FsResult<Vec<u8>> {
        self.inner.read_bytes(target, max_bytes)
    }
    fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        intent: Option<WriteIntent<'_>>,
    ) -> FsResult<WriteOutcome> {
        self.inner.write_text(target, content, intent)
    }
    fn edit_text(
        &self,
        target: &FsTarget,
        edit: EditRequest<'_>,
        expected: Option<&FsVersion>,
    ) -> FsResult<EditOutcome> {
        self.inner.edit_text(target, edit, expected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, LocalFileSystem) {
        let root = tempfile::tempdir().unwrap();
        let fs = create_local_file_system(root.path()).unwrap();
        (root, fs)
    }

    #[test]
    fn delete_honors_versions_and_returns_bounded_lf_basis() {
        let (_root, fs) = setup();
        let target = fs.resolve(Path::new("a.txt")).unwrap();
        fs.write_text(&target, "old\r\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        let version = fs.stat(&target).unwrap().unwrap().version;
        // Missing files reject as stale, never as absent.
        let missing = fs.resolve(Path::new("missing")).unwrap();
        let error = delete_local_file(&fs, &missing, None).unwrap_err();
        assert_eq!(error.code, FsErrorCode::StaleVersion);
        assert!(error.to_string().contains("file changed since it was read"));
        // Stale observed versions reject before touching disk.
        let stale = FsVersion("stale".into());
        let error = delete_local_file(&fs, &target, Some(&stale)).unwrap_err();
        assert_eq!(error.code, FsErrorCode::StaleVersion);
        assert!(target.key.exists());
        // A directory rejects as not-a-regular-file.
        let dir = fs.resolve(Path::new(".")).unwrap();
        let error = delete_local_file(&fs, &dir, None).unwrap_err();
        assert_eq!(error.code, FsErrorCode::NotRegularFile);
        // The basis is LF-normalized and the file is removed.
        let before = delete_local_file(&fs, &target, Some(&version)).unwrap();
        assert_eq!(before.as_deref(), Some("old\n"));
        assert!(!target.key.exists());
    }

    #[test]
    fn delete_basis_is_none_for_binary_content() {
        let (_root, fs) = setup();
        let target = fs.resolve(Path::new("bin")).unwrap();
        fs::write(&target.key, b"x\0y").unwrap();
        let before = delete_local_file(&fs, &target, None).unwrap();
        assert_eq!(before, None);
        assert!(!target.key.exists());
    }

    #[test]
    fn move_publishes_content_mode_and_endings_then_removes_source() {
        let (_root, fs) = setup();
        let source = fs.resolve(Path::new("a")).unwrap();
        fs.write_text(
            &source,
            "old\r\ntail\r\n",
            Some(WriteIntent::CreateIfAbsent),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&source.key, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let destination = fs.resolve(Path::new("nested/b")).unwrap();
        let source_version = fs.stat(&source).unwrap().unwrap().version;
        let outcome = move_local_file(
            &fs,
            &source,
            &destination,
            None,
            Some(&source_version),
            Some(&WriteIntent::CreateIfAbsent),
        )
        .unwrap();
        assert!(outcome.source_deleted);
        assert!(outcome.source_failure.is_none());
        assert_eq!(outcome.source_before.as_deref(), Some("old\ntail\n"));
        assert!(outcome.destination.created);
        assert_eq!(outcome.destination.before, None);
        assert_eq!(outcome.destination.after, "old\ntail\n");
        assert_eq!(
            fs::read_to_string(&destination.key).unwrap(),
            "old\r\ntail\r\n"
        );
        assert!(!source.key.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&destination.key).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
    }

    #[test]
    fn move_applies_new_content_and_reports_existing_destination_basis() {
        let (_root, fs) = setup();
        let source = fs.resolve(Path::new("a")).unwrap();
        fs.write_text(&source, "old\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        let destination = fs.resolve(Path::new("b")).unwrap();
        fs.write_text(&destination, "destination\n", None).unwrap();
        let outcome =
            move_local_file(&fs, &source, &destination, Some("new\n"), None, None).unwrap();
        assert!(outcome.source_deleted);
        assert!(!outcome.destination.created);
        assert_eq!(outcome.destination.before.as_deref(), Some("destination\n"));
        assert_eq!(outcome.destination.after, "new\n");
        assert_eq!(fs::read_to_string(&destination.key).unwrap(), "new\n");
    }

    #[test]
    fn move_rejects_conflicts_without_touching_either_file() {
        let (_root, fs) = setup();
        let source = fs.resolve(Path::new("a")).unwrap();
        fs.write_text(&source, "old\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        let destination = fs.resolve(Path::new("b")).unwrap();
        fs.write_text(&destination, "destination", None).unwrap();
        // Same identity.
        let same = fs.resolve(Path::new("./a")).unwrap();
        let error = move_local_file(&fs, &source, &same, None, None, None).unwrap_err();
        assert!(error.to_string().contains("to itself"));
        // createIfAbsent onto an existing destination.
        let error = move_local_file(
            &fs,
            &source,
            &destination,
            None,
            None,
            Some(&WriteIntent::CreateIfAbsent),
        )
        .unwrap_err();
        assert_eq!(error.code, FsErrorCode::NotObserved);
        // Stale replaceIfVersion on both an existing and a missing destination.
        let stale = FsVersion("stale".into());
        let error = move_local_file(
            &fs,
            &source,
            &destination,
            None,
            None,
            Some(&WriteIntent::ReplaceIfVersion(&stale)),
        )
        .unwrap_err();
        assert_eq!(error.code, FsErrorCode::StaleVersion);
        let absent = fs.resolve(Path::new("absent")).unwrap();
        let error = move_local_file(
            &fs,
            &source,
            &absent,
            None,
            None,
            Some(&WriteIntent::ReplaceIfVersion(&stale)),
        )
        .unwrap_err();
        assert_eq!(error.code, FsErrorCode::StaleVersion);
        // A directory destination is not a regular file.
        let dir = fs.resolve(Path::new(".")).unwrap();
        let error = move_local_file(&fs, &source, &dir, None, None, None).unwrap_err();
        assert_eq!(error.code, FsErrorCode::NotRegularFile);
        assert_eq!(fs::read_to_string(&source.key).unwrap(), "old\n");
        assert_eq!(fs::read_to_string(&destination.key).unwrap(), "destination");
    }

    #[cfg(unix)]
    #[test]
    fn move_reports_source_removal_failure_as_a_partial_outcome() {
        use std::os::unix::fs::PermissionsExt;
        let (root, fs) = setup();
        let subdir = root.path().join("sub");
        fs::create_dir(&subdir).unwrap();
        let source = fs.resolve(Path::new("sub/a")).unwrap();
        fs.write_text(&source, "old\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        let destination = fs.resolve(Path::new("b")).unwrap();
        // A read-only parent directory refuses the source unlink on POSIX.
        fs::set_permissions(&subdir, fs::Permissions::from_mode(0o555)).unwrap();
        let outcome = move_local_file(&fs, &source, &destination, None, None, None).unwrap();
        fs::set_permissions(&subdir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!outcome.source_deleted);
        let failure = outcome.source_failure.unwrap();
        assert_eq!(failure.code, FsErrorCode::PermissionDenied);
        assert!(failure.to_string().starts_with("cannot delete \""));
        assert_eq!(fs::read_to_string(&destination.key).unwrap(), "old\n");
        assert_eq!(fs::read_to_string(&source.key).unwrap(), "old\n");
    }
}
