use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, EntryKind, FileSystem, FsError, FsErrorCode, FsInfo,
    FsResult, FsTarget, FsVersion, WriteIntent, WriteOutcome, apply_literal_edit,
    normalize_line_endings,
};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const BINARY_SAMPLE_BYTES: usize = 8192;

/// Unconfined host filesystem access. Mutations through one provider serialize;
/// version checks do not exclude changes by other processes.
pub struct LocalFileSystem {
    cwd: PathBuf,
    diff_basis_limit: usize,
    mutations: Mutex<()>,
}

impl LocalFileSystem {
    pub fn new(cwd: &Path, diff_basis_limit: usize) -> FsResult<Self> {
        let cwd =
            std::path::absolute(cwd).map_err(|error| FsError::from_io("resolve", cwd, error))?;
        Ok(Self {
            cwd,
            diff_basis_limit,
            mutations: Mutex::new(()),
        })
    }

    fn display_path(&self, path: &Path) -> FsResult<PathBuf> {
        if path.as_os_str().to_string_lossy().trim().is_empty() {
            return Err(FsError::new(
                FsErrorCode::NotFound,
                "file_path must be a non-empty string",
            ));
        }
        let joined = if let Ok(suffix) = path.strip_prefix("~") {
            std::env::home_dir().map_or_else(|| self.cwd.join(path), |home| home.join(suffix))
        } else {
            self.cwd.join(path)
        };
        std::path::absolute(&joined).map_err(|error| FsError::from_io("resolve", &joined, error))
    }

    fn resolve_display(display_path: PathBuf) -> FsResult<FsTarget> {
        let mut missing = Vec::new();
        let mut ancestor = display_path.as_path();
        let key = loop {
            match fs::canonicalize(ancestor) {
                Ok(mut path) => {
                    if !missing.is_empty()
                        && !fs::metadata(&path)
                            .map_err(|error| FsError::from_io("resolve", &display_path, error))?
                            .is_dir()
                    {
                        return Err(invalid_parent(&display_path));
                    }
                    path.extend(missing.into_iter().rev());
                    break path;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if ancestor.ends_with("..") {
                        return Err(FsError::at(
                            FsErrorCode::NotFound,
                            "resolve",
                            &display_path,
                            "parent traversal crosses a missing directory",
                        ));
                    }
                    let Some((name, parent)) = ancestor.file_name().zip(ancestor.parent()) else {
                        return Err(FsError::from_io("resolve", &display_path, error));
                    };
                    missing.push(name);
                    ancestor = parent;
                }
                Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
                    return Err(invalid_parent(&display_path));
                }
                Err(error) => return Err(FsError::from_io("resolve", &display_path, error)),
            }
        };
        Ok(FsTarget { key, display_path })
    }

    fn lock_mutations(&self) -> FsResult<std::sync::MutexGuard<'_, ()>> {
        self.mutations.lock().map_err(|_| {
            FsError::new(
                FsErrorCode::IoError,
                "local filesystem mutation lock poisoned",
            )
        })
    }
}

impl FileSystem for LocalFileSystem {
    fn resolve(&self, path: &Path) -> FsResult<FsTarget> {
        Self::resolve_display(self.display_path(path)?)
    }

    fn stat(&self, target: &FsTarget) -> FsResult<Option<FsInfo>> {
        Ok(
            probe(fs::metadata(&target.key), "stat", &target.display_path)?
                .map(|metadata| info(&metadata)),
        )
    }

    fn lstat(&self, path: &Path) -> FsResult<Option<FsInfo>> {
        let display = self.display_path(path)?;
        Ok(probe(fs::symlink_metadata(&display), "lstat", &display)?
            .map(|metadata| info(&metadata)))
    }

    fn list_dir(&self, target: &FsTarget) -> FsResult<Vec<DirEntry>> {
        let display = &target.display_path;
        let metadata =
            fs::metadata(&target.key).map_err(|error| FsError::from_io("list", display, error))?;
        if !metadata.is_dir() {
            return Err(FsError::at(
                FsErrorCode::NotDirectory,
                "list",
                display,
                "not a directory",
            ));
        }
        let mut children = Vec::new();
        for entry in
            fs::read_dir(&target.key).map_err(|error| FsError::from_io("list", display, error))?
        {
            let name = entry
                .map_err(|error| FsError::from_io("list", display, error))?
                .file_name();
            let child = Self::resolve_display(display.join(&name))?;
            let child_info = probe(fs::metadata(&child.key), "list", &child.display_path)?
                .map(|metadata| info(&metadata));
            children.push(DirEntry {
                name,
                target: child,
                info: child_info,
            });
        }
        children.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(children)
    }

    fn read_text(&self, target: &FsTarget) -> FsResult<String> {
        decode(
            target,
            "read",
            read(target, "read", None)?,
            BINARY_SAMPLE_BYTES,
        )
    }

    fn read_bytes(&self, target: &FsTarget, max_bytes: u64) -> FsResult<Vec<u8>> {
        read(target, "read", Some(max_bytes))
    }

    fn write_text(
        &self,
        target: &FsTarget,
        text: &str,
        intent: Option<WriteIntent<'_>>,
    ) -> FsResult<WriteOutcome> {
        let _guard = self.lock_mutations()?;
        let metadata = probe(fs::metadata(&target.key), "write", &target.display_path)?;
        if metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.is_file())
        {
            return Err(not_regular(target, "write"));
        }
        let intent = match intent {
            Some(WriteIntent::ReplaceIfVersion(expected)) => {
                let current = metadata
                    .as_ref()
                    .ok_or_else(|| stale(target, "write", "file no longer exists"))?;
                if &version(current) != expected {
                    return Err(stale(target, "write", "file changed since it was read"));
                }
                Some(WriteIntent::ReplaceIfVersion(expected))
            }
            Some(WriteIntent::CreateIfAbsent) if metadata.is_some() => {
                return Err(not_observed(target));
            }
            intent => intent,
        };
        let before = if metadata.is_some() && text.len() < self.diff_basis_limit {
            self.read_bytes(target, (self.diff_basis_limit - 1) as u64)
                .ok()
                .and_then(|raw| decode(target, "read", raw, usize::MAX).ok())
                .map(|text| normalize_line_endings(&text))
        } else {
            None
        };
        let version = publish(target, text, metadata.as_ref(), intent, "write")?;
        Ok(WriteOutcome {
            created: metadata.is_none(),
            version,
            before,
            after: normalize_line_endings(text),
        })
    }

    fn edit_text(
        &self,
        target: &FsTarget,
        request: EditRequest<'_>,
        expected: Option<&FsVersion>,
    ) -> FsResult<EditOutcome> {
        let _guard = self.lock_mutations()?;
        let metadata = probe(fs::metadata(&target.key), "edit", &target.display_path)?
            .ok_or_else(|| stale(target, "edit", "file changed since it was read"))?;
        if !metadata.is_file() {
            return Err(not_regular(target, "edit"));
        }
        let current = version(&metadata);
        if expected.is_some_and(|expected| expected != &current) {
            return Err(stale(target, "edit", "file changed since it was read"));
        }
        let original = decode(target, "edit", read(target, "edit", None)?, usize::MAX)?;
        let before = normalize_line_endings(&original);
        let after = apply_literal_edit(&before, request, &target.display_path)?;
        let sample_end = original
            .char_indices()
            .nth(4096)
            .map_or(original.len(), |(index, _)| index);
        let sample = &original[..sample_end];
        let crlf = sample.matches("\r\n").count();
        let storage = if crlf > sample.matches('\n').count() - crlf {
            std::borrow::Cow::Owned(after.replace('\n', "\r\n"))
        } else {
            std::borrow::Cow::Borrowed(after.as_str())
        };
        let version = publish(
            target,
            &storage,
            Some(&metadata),
            Some(WriteIntent::ReplaceIfVersion(&current)),
            "edit",
        )?;
        Ok(EditOutcome {
            version,
            before,
            after,
        })
    }
}

fn invalid_parent(path: &Path) -> FsError {
    FsError::at(
        FsErrorCode::NotFound,
        "resolve",
        path,
        "a parent path segment is not a directory",
    )
}

fn probe(result: io::Result<Metadata>, verb: &str, path: &Path) -> FsResult<Option<Metadata>> {
    match result {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(FsError::from_io(verb, path, error)),
    }
}

fn info(metadata: &Metadata) -> FsInfo {
    let kind = if metadata.is_file() {
        EntryKind::File
    } else if metadata.is_dir() {
        EntryKind::Directory
    } else if metadata.is_symlink() {
        EntryKind::Symlink
    } else {
        EntryKind::Other
    };
    FsInfo {
        kind,
        size: metadata.len(),
        version: version(metadata),
    }
}

fn version(metadata: &Metadata) -> FsVersion {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FsVersion(format!(
            "{}:{}:{}:{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec()
        ))
    }
    #[cfg(not(unix))]
    FsVersion(format!(
        "{:?}:{:?}:{}",
        metadata.modified().ok(),
        metadata.created().ok(),
        metadata.len()
    ))
}

fn not_regular(target: &FsTarget, verb: &str) -> FsError {
    FsError::at(
        FsErrorCode::NotRegularFile,
        verb,
        &target.display_path,
        "not a regular file",
    )
}

fn stale(target: &FsTarget, verb: &str, detail: &str) -> FsError {
    FsError::at(
        FsErrorCode::StaleVersion,
        verb,
        &target.display_path,
        detail,
    )
}

fn not_observed(target: &FsTarget) -> FsError {
    FsError::new(
        FsErrorCode::NotObserved,
        format!(
            "cannot overwrite existing \"{}\" without reading it first",
            target.display_path.display()
        ),
    )
}

fn open_read(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags, open};
        Ok(File::from(open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?))
    }
    #[cfg(not(unix))]
    File::open(path)
}

fn read(target: &FsTarget, verb: &str, limit: Option<u64>) -> FsResult<Vec<u8>> {
    let from_io = |error| FsError::from_io(verb, &target.display_path, error);
    let preflight = fs::metadata(&target.key).map_err(from_io)?;
    if !preflight.is_file() {
        return Err(not_regular(target, verb));
    }
    let mut file = open_read(&target.key).map_err(from_io)?;
    let metadata = file.metadata().map_err(from_io)?;
    if !metadata.is_file() {
        return Err(not_regular(target, verb));
    }
    let mut result = Vec::new();
    if let Some(max) = limit {
        if metadata.len() > max {
            return Err(FsError::at(
                FsErrorCode::TooLarge,
                verb,
                &target.display_path,
                &format!("{} bytes exceeds the {max}-byte limit", metadata.len()),
            ));
        }
        file.take(max.saturating_add(1))
            .read_to_end(&mut result)
            .map_err(from_io)?;
        if result.len() as u64 > max {
            return Err(FsError::at(
                FsErrorCode::TooLarge,
                verb,
                &target.display_path,
                &format!("content exceeds the {max}-byte limit"),
            ));
        }
    } else {
        file.read_to_end(&mut result).map_err(from_io)?;
    }
    Ok(result)
}

fn decode(target: &FsTarget, verb: &str, bytes: Vec<u8>, sample: usize) -> FsResult<String> {
    if bytes[..bytes.len().min(sample)].contains(&0) {
        return Err(FsError::at(
            FsErrorCode::NotText,
            verb,
            &target.display_path,
            "binary file",
        ));
    }
    let mut text = String::from_utf8(bytes).map_err(|_| {
        FsError::at(
            FsErrorCode::NotText,
            verb,
            &target.display_path,
            "invalid UTF-8 text",
        )
    })?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

fn publish(
    target: &FsTarget,
    text: &str,
    existing: Option<&Metadata>,
    intent: Option<WriteIntent<'_>>,
    verb: &str,
) -> FsResult<FsVersion> {
    let from_io = |error| FsError::from_io(verb, &target.display_path, error);
    let parent = target
        .key
        .parent()
        .ok_or_else(|| not_regular(target, verb))?;
    fs::create_dir_all(parent).map_err(from_io)?;
    let staging_dir = tempfile::tempdir_in(parent).map_err(from_io)?;
    let mut staging = tempfile::NamedTempFile::new_in(staging_dir.path()).map_err(from_io)?;
    staging.write_all(text.as_bytes()).map_err(from_io)?;
    staging.as_file().sync_all().map_err(from_io)?;
    if let Some(metadata) = existing {
        staging
            .as_file()
            .set_permissions(metadata.permissions())
            .map_err(from_io)?;
    }
    let committed = match intent {
        Some(WriteIntent::CreateIfAbsent) => {
            staging.persist_noclobber(&target.key).map_err(|error| {
                if error.error.kind() == io::ErrorKind::AlreadyExists {
                    not_observed(target)
                } else {
                    from_io(error.error)
                }
            })?
        }
        other => {
            if let Some(WriteIntent::ReplaceIfVersion(expected)) = other {
                let actual = probe(fs::metadata(&target.key), verb, &target.display_path)?
                    .ok_or_else(|| {
                        stale(
                            target,
                            verb,
                            if verb == "write" {
                                "file no longer exists"
                            } else {
                                "file changed since it was read"
                            },
                        )
                    })?;
                if &version(&actual) != expected {
                    return Err(stale(target, verb, "file changed since it was read"));
                }
            }
            staging
                .persist(&target.key)
                .map_err(|error| from_io(error.error))?
        }
    };
    committed
        .metadata()
        .map(|metadata| version(&metadata))
        .map_err(|error| {
            FsError::at(
                FsErrorCode::IoError,
                verb,
                &target.display_path,
                &format!("file was published, but its version could not be read: {error}"),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_edits_atomically_with_versions_and_crlf_basis() {
        let root = tempfile::tempdir().unwrap();
        let local = LocalFileSystem::new(root.path(), 64).unwrap();
        let target = local.resolve(Path::new("nested/file.txt")).unwrap();
        assert!(local.stat(&target).unwrap().is_none());
        let created = local
            .write_text(&target, "cat\r\ncat\r\n", Some(WriteIntent::CreateIfAbsent))
            .unwrap();
        assert!(created.created);
        assert_eq!(created.after, "cat\ncat\n");
        let error = local
            .write_text(&target, "overwrite", Some(WriteIntent::CreateIfAbsent))
            .unwrap_err();
        assert_eq!(error.code.as_str(), "FS_NOT_OBSERVED");
        assert_eq!(
            local.stat(&target).unwrap().unwrap().version,
            created.version
        );
        let request = EditRequest {
            old: "cat",
            new: "dog",
            replace_all: false,
        };
        assert_eq!(
            local.edit_text(&target, request, None).unwrap_err().code,
            FsErrorCode::AmbiguousEdit
        );
        let result = local
            .edit_text(
                &target,
                EditRequest {
                    replace_all: true,
                    ..request
                },
                Some(&created.version),
            )
            .unwrap();
        assert_eq!(result.before, "cat\ncat\n");
        assert_eq!(result.after, "dog\ndog\n");
        assert_eq!(local.read_text(&target).unwrap(), "dog\r\ndog\r\n");
        assert_eq!(
            local
                .edit_text(&target, request, Some(&created.version))
                .unwrap_err()
                .code,
            FsErrorCode::StaleVersion
        );
        let replaced = local
            .write_text(
                &target,
                "done",
                Some(WriteIntent::ReplaceIfVersion(&result.version)),
            )
            .unwrap();
        assert_eq!(replaced.before.as_deref(), Some("dog\ndog\n"));
        assert!(!replaced.created);
    }

    #[test]
    fn lists_metadata_and_distinguishes_nontext_missing_and_oversize() {
        let root = tempfile::tempdir().unwrap();
        let local = LocalFileSystem::new(root.path(), 64).unwrap();
        let directory = local.resolve(Path::new(".")).unwrap();
        let file = local.resolve(Path::new("z")).unwrap();
        assert_eq!(
            local.read_text(&file).unwrap_err().code,
            FsErrorCode::NotFound
        );
        fs::write(&file.key, b"x\0").unwrap();
        let alpha = local.resolve(Path::new("a")).unwrap();
        fs::write(&alpha.key, [0xff]).unwrap();
        assert_eq!(
            local.read_bytes(&file, 1).unwrap_err().code,
            FsErrorCode::TooLarge
        );
        assert_eq!(local.read_bytes(&file, 2).unwrap(), b"x\0");
        assert!(
            local
                .read_text(&file)
                .unwrap_err()
                .to_string()
                .ends_with(": binary file")
        );
        assert!(
            local
                .read_text(&alpha)
                .unwrap_err()
                .to_string()
                .ends_with(": invalid UTF-8 text")
        );
        assert_eq!(
            local.read_text(&directory).unwrap_err().code,
            FsErrorCode::NotRegularFile
        );
        assert_eq!(
            local.list_dir(&file).unwrap_err().code,
            FsErrorCode::NotDirectory
        );
        let entries = local.list_dir(&directory).unwrap();
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.name.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "z"]
        );
        assert_eq!(entries[1].info.as_ref().unwrap().size, 2);
    }

    #[cfg(unix)]
    #[test]
    fn resolves_missing_paths_through_links_and_keeps_nofollow_metadata() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("real")).unwrap();
        std::os::unix::fs::symlink("real", root.path().join("alias")).unwrap();
        let local = LocalFileSystem::new(root.path(), 64).unwrap();
        let alias = local.resolve(Path::new("alias/missing")).unwrap();
        let real = local.resolve(Path::new("real/missing")).unwrap();
        assert_eq!(alias.key, real.key);
        assert_ne!(alias.display_path, real.display_path);
        assert_eq!(
            local.lstat(Path::new("alias")).unwrap().unwrap().kind,
            EntryKind::Symlink
        );
        assert_eq!(
            local
                .stat(&local.resolve(Path::new("alias")).unwrap())
                .unwrap()
                .unwrap()
                .kind,
            EntryKind::Directory
        );
    }
}
