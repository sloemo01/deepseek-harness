pub use crate::LocalFileSystem;

//! Migration unit `u112a`: exact host-filesystem execution facade.
//!
//! `LocalFileSystem` in this crate owns canonical resolution, no-follow stat,
//! directory listing, bounded binary reads, text decoding, mutation
//! serialization, atomic replacement, version publication, and CRLF diff
//! bases. This unit adds the narrow deletion/rename contract used by the
//! native patch executor without widening the core `dsh-fs-fs` trait before
//! remote providers have the same capability.

use crate::LocalFileSystem;
use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, FileSystem, FsError, FsErrorCode, FsInfo, FsResult,
    FsTarget, FsVersion, WriteIntent, WriteOutcome,
};
use std::fs;
use std::path::Path;

pub const DEFAULT_DIFF_BASIS_LIMIT: usize = 4 * 1024 * 1024;

/// Construct the unconfined host filesystem provider. The working directory is
/// absolutized once; all later relative model paths are resolved against that
/// fixed root rather than ambient process working-directory changes.
pub fn create_local_file_system(cwd: &Path) -> FsResult<LocalFileSystem> {
    LocalFileSystem::new(cwd, DEFAULT_DIFF_BASIS_LIMIT)
}

fn io_failure(verb: &str, target: &FsTarget, error: std::io::Error) -> FsError {
    FsError::from_io(verb, &target.display_path, error)
}

fn require_current_version(
    provider: &LocalFileSystem,
    target: &FsTarget,
    expected: Option<&FsVersion>,
    verb: &str,
) -> FsResult<FsInfo> {
    let info = provider.stat(target)?.ok_or_else(|| {
        FsError::at(
            FsErrorCode::NotFound,
            verb,
            &target.display_path,
            "not found",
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
                "file changed since last read",
            ));
        }
    }
    Ok(info)
}

/// Delete a regular file after the same optional observed-version check used
/// by writes and edits. The file content is returned when still UTF-8 text so
/// a deletion diff can be rendered; binary or invalid text returns no basis.
pub fn delete_local_file(
    provider: &LocalFileSystem,
    target: &FsTarget,
    expected: Option<&FsVersion>,
) -> FsResult<Option<String>> {
    require_current_version(provider, target, expected, "delete")?;
    let before = provider.read_text(target).ok();
    fs::remove_file(&target.key).map_err(|error| io_failure("delete", target, error))?;
    Ok(before)
}

/// Rename a regular file, optionally applying the already-validated content
/// that belongs at the destination. The source mutation is performed only
/// after source version validation. Parent creation is deliberately not
/// implicit: patch preflight rejects a missing destination parent before this
/// point, and filesystem errors remain loud if the race is lost.
pub fn move_local_file(
    provider: &LocalFileSystem,
    source: &FsTarget,
    destination: &FsTarget,
    new_content: Option<&str>,
    expected_source: Option<&FsVersion>,
) -> FsResult<()> {
    require_current_version(provider, source, expected_source, "move")?;
    fs::rename(&source.key, &destination.key).map_err(|error| io_failure("move", source, error))?;
    if let Some(content) = new_content {
        // A move-plus-edit hunk is represented by an atomic whole-file publish
        // after the rename. `write_text` still performs normal binary/encoding
        // checks and computes the post-move version through the provider.
        provider.write_text(destination, content, Some(WriteIntent::CreateIfAbsent))?;
    }
    Ok(())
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
    ) -> FsResult<()> {
        move_local_file(
            &self.inner,
            source,
            destination,
            new_content,
            expected_source,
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

    #[test]
    fn move_and_delete_honor_versions() {
        let dir = std::env::temp_dir().join(format!("dsh-u112a-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fs = create_local_file_system(&dir).unwrap();
        let source = fs.resolve(Path::new("a.txt")).unwrap();
        fs.write_text(&source, "alpha\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        let observed = fs.stat(&source).unwrap().unwrap().version;
        let destination = fs.resolve(Path::new("b.txt")).unwrap();
        move_local_file(&fs, &source, &destination, None, Some(&observed)).unwrap();
        assert!(!dir.join("a.txt").exists());
        assert_eq!(fs.read_text(&destination).unwrap(), "alpha\n");
        let destination_version = fs.stat(&destination).unwrap().unwrap().version;
        let before = delete_local_file(&fs, &destination, Some(&destination_version)).unwrap();
        assert_eq!(before.as_deref(), Some("alpha\n"));
        assert!(!dir.join("b.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
