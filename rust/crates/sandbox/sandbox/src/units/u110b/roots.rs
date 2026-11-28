//! Writable-root derivation shared by every enforcement dialect.

use super::{HarnessError, SandboxExecutionPolicy, SandboxMode};
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::ops::Deref;
use std::path::{Component, Path, PathBuf};

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

#[cfg(target_os = "linux")]
fn is_eloop(error: &io::Error) -> bool {
    error.raw_os_error() == Some(40)
}

#[cfg(target_os = "macos")]
fn is_eloop(error: &io::Error) -> bool {
    error.raw_os_error() == Some(62)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn is_eloop(_: &io::Error) -> bool {
    false
}

/** Format an inspection failure the way Node's `String(error)` renders it. */
fn node_io_error_string(error: &io::Error, syscall: &str, path: &Path) -> String {
    let (code, description) = match error.kind() {
        io::ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        io::ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        io::ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        io::ErrorKind::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        _ if is_eloop(error) => ("ELOOP", "too many symbolic links encountered"),
        _ => {
            return format!("Error: {}, {} '{}'", error, syscall, path.to_string_lossy());
        }
    };
    format!(
        "Error: {code}: {description}, {syscall} '{}'",
        path.to_string_lossy()
    )
}

/// A workspace root or explicit directory grant cannot be enforced without
/// changing the caller's selected path.
#[derive(Debug)]
pub struct SandboxInvalidRootError {
    inner: HarnessError,
}

impl SandboxInvalidRootError {
    /**
     * Construct the exact model of the TypeScript error. `subject` names the
     * role of the path in the policy and defaults to
     * `additional writable directory`.
     */
    pub fn new(path: impl AsRef<Path>, detail: impl Into<String>, subject: Option<&str>) -> Self {
        let path = path.as_ref().to_string_lossy();
        let subject = subject.unwrap_or("additional writable directory");
        Self {
            inner: HarnessError::named(
                "SandboxInvalidRootError",
                format!(
                    "Invalid {subject} {}: {}",
                    json_string(&path),
                    detail.into()
                ),
                "SANDBOX_INVALID_ROOT",
            ),
        }
    }

    /// Construct the error with its default subject.
    pub fn additional(path: impl AsRef<Path>, detail: impl Into<String>) -> Self {
        Self::new(path, detail, None)
    }

    /// Borrow the generic harness-error representation.
    pub fn as_harness_error(&self) -> &HarnessError {
        &self.inner
    }
}

impl Deref for SandboxInvalidRootError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SandboxInvalidRootError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl Error for SandboxInvalidRootError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

fn lexical_parts(path: &Path) -> (Option<OsString>, bool, Vec<OsString>) {
    let mut prefix = None;
    let mut rooted = false;
    let mut parts = Vec::<OsString>::new();
    for component in path.components() {
        match component {
            Component::Prefix(value) => prefix = Some(value.as_os_str().to_os_string()),
            Component::RootDir => rooted = true,
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.last().is_some_and(|part| part != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..".into());
                }
            }
            Component::Normal(part) => parts.push(part.to_os_string()),
        }
    }
    (prefix, rooted, parts)
}

/**
 * Node's `path.relative(a, b) === ''` test first applies `path.resolve` to
 * both sides, then compares them after the platform's lexical normalization
 * and separator/case rules. Rust `Path` equality neither resolves relative
 * input nor collapses `..` on all inputs, so both steps are explicit.
 */
fn node_resolved_parts(path: &Path) -> (Option<OsString>, bool, Vec<OsString>) {
    if path.is_absolute() {
        return lexical_parts(path);
    }
    match std::env::current_dir() {
        Ok(cwd) => lexical_parts(&cwd.join(path)),
        Err(_) => lexical_parts(path),
    }
}

fn node_relative_is_empty(path: &Path, physical: &Path) -> bool {
    let path = node_resolved_parts(path);
    let physical = node_resolved_parts(physical);
    #[cfg(windows)]
    {
        fn lower(
            parts: &(Option<OsString>, bool, Vec<OsString>),
        ) -> (Option<String>, bool, Vec<String>) {
            (
                parts
                    .0
                    .as_ref()
                    .map(|part| part.to_string_lossy().to_lowercase()),
                parts.1,
                parts
                    .2
                    .iter()
                    .map(|part| part.to_string_lossy().to_lowercase())
                    .collect(),
            )
        }
        lower(&path) == lower(&physical)
    }
    #[cfg(not(windows))]
    {
        path == physical
    }
}

/** Resolve an existing directory, rejecting aliases that differ under the host's path comparison. */
fn additional_root(path: &Path) -> Result<PathBuf, SandboxInvalidRootError> {
    let physical = path.canonicalize().map_err(|error| {
        SandboxInvalidRootError::additional(
            path,
            format!(
                "cannot read the directory: {}",
                node_io_error_string(&error, "realpath", path)
            ),
        )
    })?;
    let directory = match physical.metadata() {
        Ok(metadata) => metadata.is_dir(),
        Err(error) => {
            return Err(SandboxInvalidRootError::additional(
                path,
                format!(
                    "cannot read the directory: {}",
                    node_io_error_string(&error, "stat", &physical)
                ),
            ));
        }
    };
    if !directory {
        return Err(SandboxInvalidRootError::additional(
            path,
            "expected an existing directory",
        ));
    }
    if !node_relative_is_empty(path, &physical) {
        return Err(SandboxInvalidRootError::additional(
            path,
            format!(
                "use the physical directory path {}; symlinked grants are not supported",
                json_string(&physical.to_string_lossy())
            ),
        ));
    }
    Ok(physical)
}

/**
 * Resolve a granted root to the path the enforcement layer actually compares:
 * canonical (symlinks resolved). Return the spelling as-is when resolution
 * fails; a missing root matches nothing until it exists.
 */
pub fn canonical_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn push_unique(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if !roots.contains(&root) {
        roots.push(root);
    }
}

fn workspace_writable_root_parts<'a>(
    mode: SandboxMode,
    workspace_root: &'a Path,
    additional_writable_roots: impl IntoIterator<Item = &'a Path>,
) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
    if mode != SandboxMode::WorkspaceWrite {
        return Ok(Vec::new());
    }
    let mut roots = vec![canonical_path(workspace_root)];
    for extra in additional_writable_roots {
        push_unique(&mut roots, additional_root(extra)?);
    }
    Ok(roots)
}

/**
 * The workspace-owned writable roots — the policy's workspace root plus its
 * explicit extra directories, as a canonical, deduplicated allow-list. Empty
 * under `read-only` and `danger-full-access`.
 */
pub fn workspace_writable_roots(
    policy: &SandboxExecutionPolicy,
) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
    workspace_writable_root_parts(
        policy.mode,
        Path::new(&policy.workspace_root),
        policy
            .additional_writable_roots
            .iter()
            .flatten()
            .map(Path::new),
    )
}

/**
 * The roots one confined execution may write under — the workspace-owned roots,
 * host `/tmp`, and the per-user platform temp dir, canonical and deduplicated.
 */
pub fn writable_roots(
    policy: &SandboxExecutionPolicy,
) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
    if policy.mode != SandboxMode::WorkspaceWrite {
        return Ok(Vec::new());
    }
    let mut roots = workspace_writable_roots(policy)?;
    for extra in [PathBuf::from("/tmp"), std::env::temp_dir()] {
        push_unique(&mut roots, canonical_path(extra));
    }
    Ok(roots)
}

pub(crate) fn workspace_writable_roots_from_parts<'a>(
    mode: SandboxMode,
    workspace_root: &'a Path,
    additional_writable_roots: impl IntoIterator<Item = &'a Path>,
) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
    workspace_writable_root_parts(mode, workspace_root, additional_writable_roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(prefix: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{unique}-{}",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        fs::create_dir_all(&path).unwrap();
        path.canonicalize().unwrap()
    }

    fn policy(root: &Path, extra: Vec<String>) -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode: SandboxMode::WorkspaceWrite,
            workspace_root: root.to_string_lossy().into_owned(),
            additional_writable_roots: (!extra.is_empty()).then_some(extra),
            session_id: None,
        }
    }

    #[test]
    fn canonical_path_resolves_existing_paths_and_preserves_missing_spelling() {
        let dir = temp_dir("dsh-roots-canonical");
        assert_eq!(canonical_path(&dir), dir.canonicalize().unwrap());
        let missing = Path::new("/does/not/exist/anywhere-xyz");
        assert_eq!(canonical_path(missing), missing);
    }

    #[test]
    fn workspace_write_deduplicates_physical_extra_directories() {
        let workspace = temp_dir("dsh-roots-workspace");
        let extra = temp_dir("dsh-roots-extra");
        let extra_string = extra.to_string_lossy().into_owned();
        let roots = workspace_writable_roots(&policy(
            &workspace,
            vec![extra_string.clone(), extra_string],
        ))
        .unwrap();
        assert_eq!(roots, vec![workspace.canonicalize().unwrap(), extra]);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_extra_directory_is_rejected_with_physical_path_detail() {
        let workspace = temp_dir("dsh-roots-workspace");
        let extra = temp_dir("dsh-roots-extra");
        let alias = workspace.join("alias");
        std::os::unix::fs::symlink(&extra, &alias).unwrap();
        let error = workspace_writable_roots(&policy(
            &workspace,
            vec![alias.to_string_lossy().into_owned()],
        ))
        .unwrap_err();
        assert_eq!(error.code, "SANDBOX_INVALID_ROOT");
        assert!(
            error
                .to_string()
                .contains("use the physical directory path")
        );
        assert!(
            error
                .to_string()
                .contains("symlinked grants are not supported")
        );
    }

    #[test]
    fn lexical_dotdot_alias_that_resolves_to_same_directory_is_not_a_symlink_grant() {
        let extra = temp_dir("dsh-roots-extra");
        let mut alias = extra.clone();
        alias.push("..");
        alias.push(extra.file_name().unwrap());
        assert!(node_relative_is_empty(
            &alias,
            &extra.canonicalize().unwrap()
        ));
        let workspace = temp_dir("dsh-roots-workspace");
        let roots = workspace_writable_roots(&policy(
            &workspace,
            vec![alias.to_string_lossy().into_owned()],
        ))
        .unwrap();
        assert_eq!(roots, vec![workspace.canonicalize().unwrap(), extra]);
    }

    #[test]
    fn node_relative_normalization_clamps_parents_at_an_absolute_root() {
        assert!(node_relative_is_empty(
            Path::new("/../tmp"),
            Path::new("/tmp")
        ));
        assert!(!node_relative_is_empty(
            Path::new("../tmp"),
            Path::new("/tmp")
        ));
        let cwd = std::env::current_dir().unwrap();
        assert!(node_relative_is_empty(
            Path::new("relative-extra"),
            &cwd.join("relative-extra")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn relative_extra_directory_spellings_follow_node_path_resolve_semantics() {
        fn relative_path(from: &Path, to: &Path) -> PathBuf {
            let from = from.components().collect::<Vec<_>>();
            let to = to.components().collect::<Vec<_>>();
            let common = from
                .iter()
                .zip(to.iter())
                .take_while(|(left, right)| left == right)
                .count();
            let mut relative = PathBuf::new();
            for _ in common..from.len() {
                relative.push("..");
            }
            for component in &to[common..] {
                relative.push(component.as_os_str());
            }
            relative
        }

        let cwd = std::env::current_dir().unwrap();
        let workspace = temp_dir("dsh-roots-workspace");
        let extra = temp_dir("dsh-roots-extra");
        let relative = relative_path(&cwd, &extra);
        assert!(relative.is_relative());
        let roots = workspace_writable_roots(&policy(
            &workspace,
            vec![relative.to_string_lossy().into_owned()],
        ))
        .unwrap();
        assert_eq!(roots, vec![workspace.canonicalize().unwrap(), extra]);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_loop_inspection_error_uses_node_eloop_text() {
        let workspace = temp_dir("dsh-roots-loop");
        let loop_path = workspace.join("loop");
        std::os::unix::fs::symlink(&loop_path, &loop_path).unwrap();
        let error = workspace_writable_roots(&policy(
            &workspace,
            vec![loop_path.to_string_lossy().into_owned()],
        ))
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Error: ELOOP: too many symbolic links encountered, realpath '"),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn long_component_inspection_error_uses_node_enametoolong_text() {
        let workspace = temp_dir("dsh-roots-long");
        let long = workspace.join("x".repeat(300));
        let error = workspace_writable_roots(&policy(
            &workspace,
            vec![long.to_string_lossy().into_owned()],
        ))
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Error: ENAMETOOLONG: name too long, realpath '"),
            "{error}"
        );
    }

    #[test]
    fn invalid_extra_roots_fail_and_are_checked_each_call() {
        let workspace = temp_dir("dsh-roots-workspace");
        let file = workspace.join("file.txt");
        fs::write(&file, "file").unwrap();
        let missing = workspace.join("extra");
        for path in [&file, &file.join("child"), &missing] {
            let error = workspace_writable_roots(&policy(
                &workspace,
                vec![path.to_string_lossy().into_owned()],
            ))
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .starts_with("Invalid additional writable directory")
            );
        }
        fs::create_dir(&missing).unwrap();
        assert_eq!(
            workspace_writable_roots(&policy(
                &workspace,
                vec![missing.to_string_lossy().into_owned()],
            ))
            .unwrap(),
            vec![
                workspace.canonicalize().unwrap(),
                missing.canonicalize().unwrap()
            ]
        );
        fs::remove_dir(&missing).unwrap();
        assert!(
            workspace_writable_roots(&policy(
                &workspace,
                vec![missing.to_string_lossy().into_owned()],
            ))
            .unwrap_err()
            .to_string()
            .contains(
                "cannot read the directory: Error: ENOENT: no such file or directory, realpath '"
            )
        );
    }

    #[test]
    fn read_only_grants_nothing_without_touching_extra_roots() {
        let mut policy = policy(Path::new("/ws"), vec!["/definitely-missing-extra".into()]);
        policy.mode = SandboxMode::ReadOnly;
        assert_eq!(
            workspace_writable_roots(&policy).unwrap(),
            Vec::<PathBuf>::new()
        );
        assert_eq!(writable_roots(&policy).unwrap(), Vec::<PathBuf>::new());
    }

    #[test]
    fn writable_roots_include_workspace_and_temp_areas_deduplicated() {
        let workspace = temp_dir("dsh-roots-workspace");
        let writable = writable_roots(&policy(&workspace, Vec::new())).unwrap();
        assert!(writable.contains(&workspace.canonicalize().unwrap()));
        assert!(writable.contains(&canonical_path("/tmp")));
        assert!(writable.contains(&canonical_path(std::env::temp_dir())));
        let mut unique = writable.clone();
        unique.dedup();
        let mut sorted = writable.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), writable.len());
    }
}
