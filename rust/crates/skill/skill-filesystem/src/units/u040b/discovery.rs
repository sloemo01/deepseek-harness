//! Skill root discovery, Markdown loading, project-root lookup, and filesystem-service use.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsh_prelude::tokio;

use crate::units::u040b::frontmatter::{
    optional_metadata, optional_string, parse_frontmatter, parse_invocation_policy, string_field,
};
use crate::units::u040b::model::{
    AbortSignal, FileSystem, FileSystemError, FsDirEntry, FsEntryKind, FsInfo, FsTarget,
    LocalLocator, ParsedSkill, Result, SKILL_READ_FAILED, SkillCandidate, SkillFilesystemError,
    SkillLogger, SkillResourceBase, SkillRoot, SkillRootEntry, SkillSummary, SkillText,
    is_skill_name,
};
use crate::units::u040b::paths::{is_absent_io_error, is_absent_skill_path_code, resolve_path};

fn service_failure(error: FileSystemError) -> SkillFilesystemError {
    if let Some(code) = error.code.clone() {
        SkillFilesystemError::with_source(error.to_string(), code, error)
    } else {
        SkillFilesystemError::new(error.to_string())
    }
}

fn io_failure(error: io::Error) -> SkillFilesystemError {
    SkillFilesystemError::new(error.to_string())
}

fn throw_if_aborted(signal: Option<&AbortSignal>) -> Result<()> {
    if let Some(signal) = signal {
        signal.throw_if_aborted()?;
    }
    Ok(())
}

fn absent_service_error(error: &FileSystemError) -> bool {
    is_absent_skill_path_code(error.code.as_deref())
}

/// Resolve and list one directory through the filesystem service without translating errors.
pub async fn fs_list_dir(
    fs: Arc<dyn FileSystem>,
    path: &str,
) -> std::result::Result<Vec<FsDirEntry>, FileSystemError> {
    let target = fs.resolve(path).await?;
    fs.list_dir(&target).await
}

/// Format the filesystem-service text-read diagnostic embedded in skip warnings.
pub fn fs_read_error_message(target: &FsTarget, error: &FileSystemError) -> String {
    format!(
        "failed to read text file at {}: {error}",
        target.display_path
    )
}

/// Check a structured filesystem error code, equivalent to the TypeScript `code` probe.
pub fn has_error_code(error: &FileSystemError, code: &str) -> bool {
    error.code.as_deref() == Some(code)
}

/// Whether a host filesystem error means the path is absent.
pub fn is_absent_skill_path_error(error: &FileSystemError) -> bool {
    absent_service_error(error)
}

/// Whether a process-local I/O error means the path is absent.
pub fn is_absent_path_error(error: &io::Error) -> bool {
    is_absent_io_error(error)
}

/// JavaScript `String(error)` equivalent for displayable failures.
pub fn error_message(error: &dyn std::fmt::Display) -> String {
    error.to_string()
}

/// Read a skill Markdown file through the host filesystem service when one is present,
/// falling back to the process-local filesystem for trusted host roots or no service.
pub async fn read_skill_text(
    fs: Option<Arc<dyn FileSystem>>,
    path: impl AsRef<Path>,
    signal: Option<AbortSignal>,
    trusted_host: bool,
    logger: &dyn SkillLogger,
) -> Result<Option<SkillText>> {
    throw_if_aborted(signal.as_ref())?;
    let path = path.as_ref().to_path_buf();
    if let Some(fs) = fs.filter(|_| !trusted_host) {
        return read_skill_text_from_file_system(fs, path, signal, logger).await;
    }
    let resolved_path = match tokio::fs::canonicalize(&path).await {
        Ok(path) => path,
        Err(error) => {
            throw_if_aborted(signal.as_ref())?;
            if is_absent_io_error(&error) {
                return Ok(None);
            }
            return Err(SkillFilesystemError::with_source(
                format!("failed to read skill file {}: {error}", path.display()),
                SKILL_READ_FAILED,
                error,
            ));
        }
    };
    let read_result = if let Some(cancellation) = signal.clone() {
        tokio::select! {
            result = tokio::fs::read(&resolved_path) => result,
            _ = cancellation.cancelled() => return Err(SkillFilesystemError::aborted()),
        }
    } else {
        tokio::fs::read(&resolved_path).await
    };
    let bytes = match read_result {
        Ok(bytes) => bytes,
        Err(error) => {
            throw_if_aborted(signal.as_ref())?;
            if is_absent_io_error(&error) {
                return Ok(None);
            }
            return Err(SkillFilesystemError::with_source(
                format!("failed to read skill file {}: {error}", path.display()),
                SKILL_READ_FAILED,
                error,
            ));
        }
    };
    throw_if_aborted(signal.as_ref())?;
    Ok(Some(SkillText {
        path: resolved_path,
        content: String::from_utf8_lossy(&bytes).into_owned(),
    }))
}

pub async fn read_skill_text_from_file_system(
    fs: Arc<dyn FileSystem>,
    path: PathBuf,
    signal: Option<AbortSignal>,
    logger: &dyn SkillLogger,
) -> Result<Option<SkillText>> {
    throw_if_aborted(signal.as_ref())?;
    let path_string = path.to_string_lossy().into_owned();
    let target = match fs.resolve(&path_string).await {
        Ok(target) => target,
        Err(error) => {
            throw_if_aborted(signal.as_ref())?;
            if absent_service_error(&error) {
                return Ok(None);
            }
            return Err(service_failure(error));
        }
    };
    throw_if_aborted(signal.as_ref())?;
    let info = match fs.stat(&target, signal.clone()).await {
        Ok(info) => info,
        Err(error) => {
            throw_if_aborted(signal.as_ref())?;
            if absent_service_error(&error) {
                return Ok(None);
            }
            return Err(service_failure(error));
        }
    };
    if info.is_none_or(|info: FsInfo| info.kind != FsEntryKind::File) {
        return Ok(None);
    }
    match fs.read_text(&target, signal.clone()).await {
        Ok(content) => {
            throw_if_aborted(signal.as_ref())?;
            Ok(Some(SkillText {
                path: PathBuf::from(fs.process_path(&target)),
                content,
            }))
        }
        Err(error) => {
            throw_if_aborted(signal.as_ref())?;
            if absent_service_error(&error) {
                return Ok(None);
            }
            if error.code.as_deref() == Some("FS_NOT_TEXT") {
                logger.warn(&format!(
                    "skill file {} ignored: failed to read text file at {}: {error}",
                    path.display(),
                    target.display_path
                ));
                return Ok(None);
            }
            Err(service_failure(error))
        }
    }
}

/// Parse one skill file. Invalid or absent files are skipped with the same warning text;
/// filesystem failures propagate so one root is marked incomplete rather than empty.
pub async fn parse_skill_file(
    path: impl AsRef<Path>,
    fs: Option<Arc<dyn FileSystem>>,
    signal: Option<AbortSignal>,
    trusted_host: bool,
    logger: &dyn SkillLogger,
) -> Result<Option<ParsedSkill>> {
    let path = path.as_ref().to_path_buf();
    let raw = read_skill_text(fs, &path, signal.clone(), trusted_host, logger).await?;
    throw_if_aborted(signal.as_ref())?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let document = match parse_frontmatter(&raw.content) {
        Ok(document) => document,
        Err(error) => {
            logger.warn(&format!(
                "skill file {} ignored: invalid YAML frontmatter: {error}",
                path.display()
            ));
            return Ok(None);
        }
    };
    let Some(document) = document else {
        logger.warn(&format!(
            "skill file {} ignored: missing YAML frontmatter",
            path.display()
        ));
        return Ok(None);
    };
    let name = string_field(&document.data, "name");
    let description = string_field(&document.data, "description");
    let (Some(name), Some(description)) = (name, description) else {
        logger.warn(&format!(
            "skill file {} ignored: frontmatter requires name and description",
            path.display()
        ));
        return Ok(None);
    };
    if !is_skill_name(&name) {
        logger.warn(&format!(
            "skill file {} ignored: invalid skill name \"{name}\"",
            path.display()
        ));
        return Ok(None);
    }
    let invocation = match parse_invocation_policy(&document.data) {
        Ok(invocation) => invocation,
        Err(error) => {
            logger.warn(&format!(
                "skill file {} ignored: invalid invocation frontmatter: {error}",
                path.display()
            ));
            return Ok(None);
        }
    };
    Ok(Some(ParsedSkill {
        name,
        description,
        when_to_use: optional_string(&document.data, "whenToUse"),
        invocation,
        metadata: optional_metadata(&document.data),
        path: raw.path,
        content: document.body.trim().to_owned(),
    }))
}

pub async fn list_skill_root_entries_from_file_system(
    root: &SkillRoot,
    fs: Arc<dyn FileSystem>,
) -> Result<Vec<SkillRootEntry>> {
    let target = match fs.resolve(&root.path).await {
        Ok(target) => target,
        Err(error) => {
            if absent_service_error(&error) {
                return Ok(Vec::new());
            }
            return Err(service_failure(error));
        }
    };
    let entries = match fs.list_dir(&target).await {
        Ok(entries) => entries,
        Err(error) => {
            if absent_service_error(&error) {
                return Ok(Vec::new());
            }
            return Err(service_failure(error));
        }
    };
    Ok(entries.into_iter().map(entry_from_fs).collect())
}

pub fn entry_from_fs(entry: FsDirEntry) -> SkillRootEntry {
    SkillRootEntry {
        name: entry.name,
        kind: entry.kind,
        path: PathBuf::from(entry.target.display_path),
    }
}

pub async fn node_entry_kind(
    full_path: &Path,
    initial: FsEntryKind,
    logger: &dyn SkillLogger,
) -> FsEntryKind {
    match initial {
        FsEntryKind::Directory => FsEntryKind::Directory,
        FsEntryKind::File => FsEntryKind::File,
        FsEntryKind::Symlink => match tokio::fs::metadata(full_path).await {
            Ok(info) if info.is_dir() => FsEntryKind::Directory,
            Ok(info) if info.is_file() => FsEntryKind::File,
            Ok(_) => FsEntryKind::Other,
            Err(error) => {
                logger.warn(&format!(
                    "skill entry {} ignored: failed to follow symbolic link: {error}",
                    full_path.display()
                ));
                FsEntryKind::Other
            }
        },
        FsEntryKind::Other => FsEntryKind::Other,
    }
}

pub async fn list_skill_root_entries_from_node(
    root: &SkillRoot,
    logger: &dyn SkillLogger,
) -> Result<Vec<SkillRootEntry>> {
    let mut entries = match tokio::fs::read_dir(&root.path).await {
        Ok(entries) => entries,
        Err(error) => {
            if is_absent_io_error(&error) {
                return Ok(Vec::new());
            }
            return Err(io_failure(error));
        }
    };
    let mut result = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(io_failure)? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = Path::new(&root.path).join(&name);
        let initial = match entry.file_type().await {
            Ok(kind) if kind.is_dir() => FsEntryKind::Directory,
            Ok(kind) if kind.is_file() => FsEntryKind::File,
            Ok(kind) if kind.is_symlink() => FsEntryKind::Symlink,
            Ok(_) => FsEntryKind::Other,
            Err(error) => return Err(io_failure(error)),
        };
        let kind = node_entry_kind(&path, initial, logger).await;
        result.push(SkillRootEntry { name, kind, path });
    }
    Ok(result)
}

/// List one root through the filesystem service unless the root is trusted host content.
pub async fn list_skill_root_entries(
    root: &SkillRoot,
    fs: Option<Arc<dyn FileSystem>>,
    logger: &dyn SkillLogger,
) -> Result<Vec<SkillRootEntry>> {
    if let Some(fs) = fs.filter(|_| root.trusted_host != Some(true)) {
        return list_skill_root_entries_from_file_system(root, fs).await;
    }
    list_skill_root_entries_from_node(root, logger).await
}

/// Discover directory-bundle and flat Markdown skills directly under one root.
pub async fn discover_root(
    root: &SkillRoot,
    fs: Option<Arc<dyn FileSystem>>,
    provider: &str,
    logger: &dyn SkillLogger,
) -> Result<Vec<SkillCandidate>> {
    let mut entries = list_skill_root_entries(root, fs.clone(), logger).await?;
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let mut skills = Vec::new();
    for entry in entries {
        if root.skip_system == Some(true) && entry.name == ".system" {
            continue;
        }
        let locator = match entry.kind {
            FsEntryKind::Directory => Some(LocalLocator {
                path: entry.path.join("SKILL.md").to_string_lossy().into_owned(),
                directory: entry.path.to_string_lossy().into_owned(),
            }),
            FsEntryKind::File if entry.name.ends_with(".md") => Some(LocalLocator {
                path: entry.path.to_string_lossy().into_owned(),
                directory: root.path.clone(),
            }),
            _ => None,
        };
        let Some(locator) = locator else {
            continue;
        };
        let parsed = parse_skill_file(
            &locator.path,
            fs.clone(),
            None,
            root.trusted_host == Some(true),
            logger,
        )
        .await?;
        let Some(parsed) = parsed else {
            continue;
        };
        skills.push(SkillCandidate {
            summary: SkillSummary {
                path: Some(parsed.path.to_string_lossy().into_owned()),
                name: parsed.name,
                description: parsed.description,
                when_to_use: parsed.when_to_use,
                invocation: parsed.invocation,
                source: root.source.clone(),
                provider: provider.to_owned(),
                resource_base: Some(SkillResourceBase::Directory {
                    path: locator.directory.clone(),
                }),
            },
            rank: root.rank,
            locator,
            metadata: parsed.metadata,
        });
    }
    Ok(skills)
}

pub async fn path_exists_in_file_system(path: &Path, fs: Arc<dyn FileSystem>) -> bool {
    let Ok(target) = fs.resolve(&path.to_string_lossy()).await else {
        return false;
    };
    fs.stat(&target, None).await.ok().flatten().is_some()
}

pub async fn path_exists_in_node(path: &Path) -> bool {
    tokio::fs::metadata(path).await.is_ok()
}

pub async fn path_exists(path: impl AsRef<Path>, fs: Option<Arc<dyn FileSystem>>) -> bool {
    if let Some(fs) = fs {
        path_exists_in_file_system(path.as_ref(), fs).await
    } else {
        path_exists_in_node(path.as_ref()).await
    }
}

/// Find the nearest ancestor containing `.git`; without one, use the original cwd.
pub async fn find_project_root(cwd: impl AsRef<Path>, fs: Option<Arc<dyn FileSystem>>) -> PathBuf {
    let cwd = resolve_path(cwd);
    let mut current = cwd.clone();
    loop {
        if path_exists(current.join(".git"), fs.clone()).await {
            return current;
        }
        let Some(parent) = current.parent().map(Path::to_path_buf) else {
            return cwd;
        };
        if parent == current {
            return cwd;
        }
        current = parent;
    }
}
