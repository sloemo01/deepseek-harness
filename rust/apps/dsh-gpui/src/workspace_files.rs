//! Workspace-file backend and native-open integration glue for the GPUI shell.
//!
//! This module is deliberately outside the migration units: it binds their
//! public filesystem, workspace, document and open-in-app contracts to the
//! concrete desktop process. Filesystem access is workspace-relative and the
//! OS launch path uses the verified host catalog rather than shelling out to
//! caller-supplied commands.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use dsh_api_workspace_files::units::u008b::{
    WorkspaceDirectoryEntry, WorkspaceEntryType, cut_page_text, list_directory,
    resolve_workspace_child, search_listed_files,
};
use dsh_client_ui_open_in_app::units::u169a::{
    outcome::{OpenInAppOutcome, OpenInAppPathFailure},
    view::OpenTargetOperation,
};
use dsh_client_ui_sidebar_files::units::u162a::{
    EntryKind as NavigatorEntryKind, WorkspaceEntry, default_exclude_paths, matches_search_rule,
    validate_search_rule,
};
use dsh_fs_fs::{EntryKind as FsEntryKind, FileSystem, FsTarget, WriteIntent};
use dsh_fs_fs_local::LocalFileSystem;
use dsh_host_open_in_app::units::u007b::{
    OpenInAppInternals, OpenInAppLaunch, OpenInAppLaunchOutcome, OpenInAppResolvedLaunch,
    open_in_app_catalog, open_resolved_in_app, resolve_locator,
};
use dsh_workspace_workspace::units::u036b::fully_qualified_workspace_path_on_host;

const SCAN_LISTING_CAP: usize = 4_096;
const SEARCH_LISTING_CAP: usize = 20_000;
const SEARCH_RESULT_CAP: usize = 500;
const MAX_RECURSIVE_DEPTH: usize = 64;
pub const TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
pub const BINARY_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct WorkspaceScan {
    pub entries: Vec<WorkspaceEntry>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOperationKind {
    NewFile,
    NewFolder,
    Rename,
    Delete,
}

pub struct WorkspaceBackend {
    root: PathBuf,
    fs: LocalFileSystem,
}

impl WorkspaceBackend {
    /// Bind a backend to one explicit workspace root. Workspace-owned callers
    /// pass the controller's canonical path; relative spellings remain only for
    /// the process-local manual fallback.
    pub fn for_root(path: impl AsRef<Path>) -> Result<Arc<Self>, String> {
        let raw = path.as_ref();
        let raw = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|error| format!("current directory unavailable: {error}"))?
                .join(raw)
        };
        let spelling = raw.to_string_lossy().into_owned();
        if !fully_qualified_workspace_path_on_host(&spelling) {
            return Err(format!(
                "Workspace path is not fully qualified: '{spelling}'"
            ));
        }
        let canonical = fs::canonicalize(&spelling)
            .map_err(|error| format!("Workspace path '{spelling}' does not resolve: {error}"))?;
        let root = PathBuf::from(canonical);
        let fs = LocalFileSystem::new(&root, 256 * 1024)
            .map_err(|error| format!("workspace filesystem unavailable: {error}"))?;
        Ok(Arc::new(Self { root, fs }))
    }

    /// Explicit process-launch fallback: `DSH_WORKSPACE` when present, then the
    /// process cwd. Workspace/session resolution replaces this binding once an
    /// active Session is known.
    pub fn current() -> Result<Arc<Self>, String> {
        let raw = std::env::var_os("DSH_WORKSPACE")
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .ok_or_else(|| "no current directory is available".to_string())?;
        Self::for_root(raw)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_title(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    fn root_target(&self) -> FsTarget {
        FsTarget {
            key: self.root.clone(),
            display_path: self.root.clone(),
        }
    }

    fn join_relative(parent: &str, name: &str) -> String {
        if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}/{name}")
        }
    }

    fn target_for(&self, workspace_path: &str) -> Result<FsTarget, String> {
        let absolute = self.absolute_child(workspace_path)?;
        self.fs
            .resolve(&absolute)
            .map_err(|error| format!("resolve {workspace_path}: {error}"))
    }

    /// Lexically resolve a workspace child, then verify the nearest existing
    /// canonical ancestor still belongs to the canonical workspace root. This
    /// rejects `..`, NULs, separators with platform escape meaning, and symlink
    /// escapes without requiring the final path to exist.
    pub fn absolute_child(&self, workspace_path: &str) -> Result<PathBuf, String> {
        let candidate =
            resolve_workspace_child(&self.root, workspace_path).map_err(|error| error.detail)?;
        let mut existing = candidate.as_path();
        let mut missing = Vec::new();
        loop {
            if existing.exists() {
                break;
            }
            let Some((name, parent)) = existing.file_name().zip(existing.parent()) else {
                return Err(format!("path '{workspace_path}' has no existing ancestor"));
            };
            missing.push(name);
            existing = parent;
        }
        let canonical = fs::canonicalize(existing)
            .map_err(|error| format!("canonicalize {}: {error}", existing.display()))?;
        if !canonical.starts_with(&self.root) {
            return Err(format!("path '{workspace_path}' escapes the workspace"));
        }
        let mut checked = canonical;
        for part in missing.into_iter().rev() {
            checked.push(part);
        }
        Ok(checked)
    }

    /// Accept either a workspace-relative reference or an absolute path beneath
    /// the workspace and return the canonical workspace-relative spelling.
    pub fn workspace_relative(&self, path: &str) -> Option<String> {
        let path = path.replace('\\', "/");
        if path.starts_with('/') {
            let candidate = fs::canonicalize(&path).ok()?;
            let relative = candidate.strip_prefix(&self.root).ok()?;
            return Some(relative.to_string_lossy().replace('\\', "/"));
        }
        self.absolute_child(&path).ok()?;
        Some(path.trim_matches('/').to_string())
    }

    fn convert_child(
        &self,
        parent: &str,
        entry: &dsh_fs_fs::DirEntry,
    ) -> Option<(WorkspaceEntry, bool)> {
        let name = entry.name.to_string_lossy().into_owned();
        let path = Self::join_relative(parent, &name);
        let info = entry.info.as_ref()?;
        let (kind, directory) = match info.kind {
            FsEntryKind::File => (NavigatorEntryKind::File, false),
            FsEntryKind::Directory => (NavigatorEntryKind::Directory, true),
            // Symlinks are presented as leaves. Following directory links in the
            // tree could cycle outside the lexical parent structure.
            FsEntryKind::Symlink | FsEntryKind::Other => (NavigatorEntryKind::File, false),
        };
        Some((WorkspaceEntry { path, name, kind }, directory))
    }

    fn list_workspace_dir(&self, workspace_path: &str) -> Result<Vec<WorkspaceEntry>, String> {
        let target = if workspace_path.is_empty() {
            self.root_target()
        } else {
            self.target_for(workspace_path)?
        };
        let children = self
            .fs
            .list_dir(&target)
            .map_err(|error| format!("list {workspace_path}: {error}"))?;
        let wire_entries = children
            .iter()
            .filter_map(|entry| {
                let converted = self.convert_child(workspace_path, entry)?;
                Some(WorkspaceDirectoryEntry {
                    name: converted.0.name.clone(),
                    kind: match converted.0.kind {
                        NavigatorEntryKind::File => WorkspaceEntryType::File,
                        NavigatorEntryKind::Directory => WorkspaceEntryType::Directory,
                    },
                    size: entry.info.as_ref().map(|info| info.size),
                })
            })
            .collect::<Vec<_>>();
        // The API projection owns the product's stable ordering and bounded
        // listing semantics; zip is valid because both inputs are name ordered.
        let projected = list_directory(workspace_path, wire_entries, SCAN_LISTING_CAP);
        let mut out = Vec::new();
        for (projected_entry, child) in projected.entries.iter().zip(children.iter()) {
            if projected_entry.name != child.name.to_string_lossy() {
                continue;
            }
            if let Some((converted, _)) = self.convert_child(workspace_path, child) {
                out.push(converted);
            }
        }
        Ok(out)
    }

    /// Read the root and every explicitly expanded directory. This mirrors the
    /// product's lazy directory-node behavior instead of recursively walking a
    /// workspace merely to paint a collapsed tree.
    pub fn scan_visible(&self, expanded_dirs: &[String]) -> Result<WorkspaceScan, String> {
        let mut by_path = BTreeMap::new();
        let mut truncated = false;
        for entry in self.list_workspace_dir("")? {
            truncated |= by_path.insert(entry.path.clone(), entry).is_some();
        }
        for directory in expanded_dirs {
            if directory.is_empty() {
                continue;
            }
            match self.list_workspace_dir(directory) {
                Ok(entries) => {
                    for entry in entries {
                        if by_path.len() >= SCAN_LISTING_CAP {
                            truncated = true;
                            break;
                        }
                        by_path.insert(entry.path.clone(), entry);
                    }
                }
                Err(error) => return Err(error),
            }
            if truncated {
                break;
            }
        }
        Ok(WorkspaceScan {
            entries: by_path.into_values().collect(),
            truncated,
        })
    }

    fn recursively_collect(
        &self,
        directory: &str,
        depth: usize,
        files: &mut Vec<String>,
        truncated: &mut bool,
    ) -> Result<(), String> {
        if depth > MAX_RECURSIVE_DEPTH || *truncated {
            return Ok(());
        }
        for entry in self.list_workspace_dir(directory)? {
            if files.len() >= SEARCH_LISTING_CAP {
                *truncated = true;
                return Ok(());
            }
            let excluded = default_exclude_paths().iter().any(|rule| {
                validate_search_rule(rule).is_ok() && matches_search_rule(rule, &entry.path)
            });
            if excluded {
                continue;
            }
            match entry.kind {
                NavigatorEntryKind::File => files.push(entry.path),
                NavigatorEntryKind::Directory => {
                    self.recursively_collect(&entry.path, depth + 1, files, truncated)?;
                }
            }
        }
        Ok(())
    }

    /// Run the workspace-search API projection over a bounded recursive host
    /// listing and return entries in the navigator's shape.
    pub fn search_entries(&self, query: &str) -> Result<WorkspaceScan, String> {
        let mut files = Vec::new();
        let mut truncated = false;
        self.recursively_collect("", 0, &mut files, &mut truncated)?;
        let excluded = default_exclude_paths()
            .iter()
            .map(|path| (*path).to_string())
            .collect::<Vec<_>>();
        let result = search_listed_files(
            files,
            query,
            &excluded,
            SEARCH_RESULT_CAP,
            SEARCH_LISTING_CAP,
        );
        truncated |= result.truncated || result.incomplete;
        // `tree_rows` is hierarchy-driven: a nested match is invisible unless
        // every ancestor directory is also present. Search results therefore
        // synthesize those ancestor nodes while preserving the matched leaf.
        let mut entries = BTreeMap::new();
        for found in result.matches {
            let path = found.path;
            let mut ancestors = Vec::new();
            let mut current = path.as_str();
            while let Some((parent, _)) = current.rsplit_once('/') {
                if !parent.is_empty() {
                    ancestors.push(parent.to_string());
                }
                current = parent;
            }
            for directory in ancestors {
                entries
                    .entry(directory.clone())
                    .or_insert_with(|| WorkspaceEntry {
                        name: directory
                            .rsplit('/')
                            .next()
                            .unwrap_or(directory.as_str())
                            .to_string(),
                        kind: NavigatorEntryKind::Directory,
                        path: directory,
                    });
            }
            entries.insert(
                path.clone(),
                WorkspaceEntry {
                    name: path.rsplit('/').next().unwrap_or(path.as_str()).to_string(),
                    kind: match found.kind {
                        WorkspaceEntryType::File => NavigatorEntryKind::File,
                        WorkspaceEntryType::Directory | WorkspaceEntryType::Other => {
                            NavigatorEntryKind::Directory
                        }
                    },
                    path,
                },
            );
        }
        Ok(WorkspaceScan {
            entries: entries.into_values().collect(),
            truncated,
        })
    }

    pub fn read_bytes(
        &self,
        workspace_path: &str,
        max_bytes: u64,
    ) -> Result<(Vec<u8>, String), String> {
        let target = self.target_for(workspace_path)?;
        let bytes = self
            .fs
            .read_bytes(&target, max_bytes)
            .map_err(|error| format!("read {workspace_path}: {error}"))?;
        let version = self
            .fs
            .stat(&target)
            .map_err(|error| format!("stat {workspace_path}: {error}"))?
            .map(|info| info.version.0)
            .unwrap_or_default();
        Ok((bytes, version))
    }

    pub fn read_text_page(
        &self,
        workspace_path: &str,
    ) -> Result<(String, usize, bool, String), String> {
        let (bytes, version) = self.read_bytes(workspace_path, TEXT_PREVIEW_BYTES)?;
        if bytes.contains(&0) {
            return Err(format!("{workspace_path}: binary file"));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| format!("{workspace_path}: invalid UTF-8 text"))?;
        let (page, lines, eof) =
            cut_page_text(&text, 1, 10_000, TEXT_PREVIEW_BYTES, workspace_path)
                .map_err(|error| error.detail)?;
        Ok((page, lines as usize, eof, version))
    }

    pub fn exists(&self, workspace_path: &str) -> bool {
        self.target_for(workspace_path)
            .ok()
            .and_then(|target| self.fs.stat(&target).ok().flatten())
            .is_some()
    }

    /// Version token used by refresh polls. The token is backend-owned rather
    /// than fabricated from timestamps in the shell.
    pub fn version(&self, workspace_path: &str) -> Result<Option<String>, String> {
        let target = self.target_for(workspace_path)?;
        self.fs
            .stat(&target)
            .map(|info| info.map(|info| info.version.0))
            .map_err(|error| format!("stat {workspace_path}: {error}"))
    }

    fn unique_destination(&self, directory: &Path, name: &str) -> PathBuf {
        let path = Path::new(name);
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("file");
        let extension = path.extension().and_then(|value| value.to_str());
        for index in 0..10_000usize {
            let candidate_name = if index == 0 {
                name.to_string()
            } else {
                match extension {
                    Some(extension) => format!("{stem} {index}.{extension}"),
                    None => format!("{stem} {index}"),
                }
            };
            let candidate = directory.join(candidate_name);
            if !candidate.exists() {
                return candidate;
            }
        }
        directory.join(format!("{stem}-imported"))
    }

    fn copy_recursive(source: &Path, destination: &Path) -> Result<(), String> {
        let metadata = fs::symlink_metadata(source)
            .map_err(|error| format!("stat {}: {error}", source.display()))?;
        if metadata.is_dir() {
            fs::create_dir(destination)
                .map_err(|error| format!("create {}: {error}", destination.display()))?;
            for child in fs::read_dir(source)
                .map_err(|error| format!("read {}: {error}", source.display()))?
            {
                let child = child.map_err(|error| format!("read {}: {error}", source.display()))?;
                Self::copy_recursive(&child.path(), &destination.join(child.file_name()))?;
            }
        } else if metadata.is_file() {
            fs::copy(source, destination).map_err(|error| {
                format!(
                    "copy {} to {}: {error}",
                    source.display(),
                    destination.display()
                )
            })?;
        } else {
            return Err(format!(
                "{} is not a regular file or directory",
                source.display()
            ));
        }
        Ok(())
    }

    /// Import OS drop paths into a workspace directory with collision-safe
    /// names. The source is read-only; imports never move or mutate it.
    pub fn import_paths(
        &self,
        paths: &[PathBuf],
        destination_dir: &str,
    ) -> Result<Vec<String>, String> {
        let directory = self.absolute_child(destination_dir)?;
        if !directory.is_dir() {
            return Err(format!(
                "drop destination '{destination_dir}' is not a directory"
            ));
        }
        let mut imported = Vec::new();
        for source in paths {
            let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let destination = self.unique_destination(&directory, name);
            Self::copy_recursive(source, &destination)?;
            let relative = destination
                .strip_prefix(&self.root)
                .map_err(|_| format!("import escaped workspace: {}", destination.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            imported.push(relative);
        }
        Ok(imported)
    }

    pub fn perform_operation(
        &self,
        kind: FileOperationKind,
        workspace_path: &str,
        draft: &str,
    ) -> Result<String, String> {
        match kind {
            FileOperationKind::NewFile => {
                let target = self.target_for(workspace_path)?;
                self.fs
                    .write_text(&target, "", Some(WriteIntent::CreateIfAbsent))
                    .map_err(|error| format!("create {workspace_path}: {error}"))?;
                Ok(format!("Created {workspace_path}"))
            }
            FileOperationKind::NewFolder => {
                let target = self.absolute_child(workspace_path)?;
                fs::create_dir(&target)
                    .map_err(|error| format!("create directory {workspace_path}: {error}"))?;
                Ok(format!("Created {workspace_path}"))
            }
            FileOperationKind::Rename => {
                let from = self.absolute_child(workspace_path)?;
                let name = draft.trim();
                if name.is_empty() || name.contains(['/', '\\']) {
                    return Err("enter a simple file name".into());
                }
                let Some(parent) = from.parent() else {
                    return Err("workspace root cannot be renamed".into());
                };
                let to = parent.join(name);
                if to.exists() {
                    return Err(format!("{name} already exists"));
                }
                fs::rename(&from, &to)
                    .map_err(|error| format!("rename {workspace_path}: {error}"))?;
                Ok(format!("Renamed to {name}"))
            }
            FileOperationKind::Delete => {
                let target = self.absolute_child(workspace_path)?;
                let metadata = fs::symlink_metadata(&target)
                    .map_err(|error| format!("stat {workspace_path}: {error}"))?;
                if metadata.is_dir() {
                    fs::remove_dir_all(&target)
                        .map_err(|error| format!("delete {workspace_path}: {error}"))?;
                } else {
                    fs::remove_file(&target)
                        .map_err(|error| format!("delete {workspace_path}: {error}"))?;
                }
                Ok(format!("Deleted {workspace_path}"))
            }
        }
    }
}

async fn resolve_catalog_app(app_id: &str) -> Option<OpenInAppResolvedLaunch> {
    let internals = OpenInAppInternals::default();
    let catalog = open_in_app_catalog();
    let app = catalog.iter().find(|app| app.id == app_id)?;
    let spec = app.platforms.get(&internals.platform)?;
    let mut launches = Vec::new();
    for locator in &spec.locators {
        if let Some(launch) = resolve_locator(locator, &internals, &HashMap::new(), &[]).await {
            launches.push(launch);
        }
    }
    let launch = launches.first()?.clone();
    let fallback_launch = launches.get(1).cloned();
    Some(OpenInAppResolvedLaunch {
        launch,
        fallback_launch,
        icon: None,
    })
}

/// Application ids whose catalog locators resolve to verified launch artifacts
/// on this host, in catalog order.
pub async fn available_open_apps() -> Vec<String> {
    let internals = OpenInAppInternals::default();
    let mut out = Vec::new();
    for app in open_in_app_catalog() {
        let Some(spec) = app.platforms.get(&internals.platform) else {
            continue;
        };
        let mut resolved = false;
        for locator in &spec.locators {
            if resolve_locator(locator, &internals, &HashMap::new(), &[])
                .await
                .is_some()
            {
                resolved = true;
                break;
            }
        }
        if resolved {
            out.push(app.id);
        }
    }
    out
}

async fn wait_success(command: &mut tokio::process::Command) -> bool {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|status| status.success())
        .unwrap_or(false)
}

async fn reveal_in_file_manager(path: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        return wait_success(tokio::process::Command::new("open").arg("-R").arg(path)).await;
    }
    #[cfg(target_os = "windows")]
    {
        return wait_success(
            tokio::process::Command::new("explorer.exe").arg(format!("/select,{path}")),
        )
        .await;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = Path::new(path)
            .parent()
            .unwrap_or_else(|| Path::new(path))
            .to_string_lossy()
            .into_owned();
        return wait_success(tokio::process::Command::new("xdg-open").arg(parent)).await;
    }
    #[allow(unreachable_code)]
    false
}

/// Execute the open-in-app split-button operation against the verified host
/// catalog. This function is designed to run on the desktop host runtime.
pub async fn open_target_path(path: &str, operation: OpenTargetOperation) -> OpenInAppOutcome {
    match operation {
        OpenTargetOperation::Reveal => {
            if reveal_in_file_manager(path).await {
                OpenInAppOutcome::Revealed
            } else {
                OpenInAppOutcome::Failed(OpenInAppPathFailure::RevealError)
            }
        }
        OpenTargetOperation::Default | OpenTargetOperation::Application(_) => {
            let application = match operation {
                OpenTargetOperation::Application(id) => Some(id),
                _ => None,
            };
            let resolved = if let Some(id) = application.as_deref() {
                resolve_catalog_app(id).await
            } else {
                Some(OpenInAppResolvedLaunch {
                    launch: OpenInAppLaunch::ShellOpen,
                    fallback_launch: None,
                    icon: None,
                })
            };
            let Some(resolved) = resolved else {
                return OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError);
            };
            match open_resolved_in_app(&resolved, path).await {
                OpenInAppLaunchOutcome::Launched => OpenInAppOutcome::Opened,
                OpenInAppLaunchOutcome::Missing | OpenInAppLaunchOutcome::Failed => {
                    OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError)
                }
            }
        }
    }
}
