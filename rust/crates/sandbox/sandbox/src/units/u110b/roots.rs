//! Writable-root derivation shared by every enforcement dialect.

use super::{HarnessError, SandboxExecutionPolicy, SandboxMode};
use std::error::Error;
use std::fmt;
use std::ops::Deref;
use std::path::{Component, Path, PathBuf};

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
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

fn lexically_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

/**
 * Node's `path.relative(a, b) === ''` test compares the two paths after the
 * platform's lexical normalization and separator/case rules. Rust `Path`
 * equality does not collapse `..` on all inputs, so normalize explicitly.
 */
fn node_relative_is_empty(path: &Path, physical: &Path) -> bool {
    let path = lexically_normalized(path);
    let physical = lexically_normalized(physical);
    #[cfg(windows)]
    {
        path.to_string_lossy().to_lowercase() == physical.to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        path == physical
    }
}

/** Resolve an existing directory, rejecting aliases that differ under the host's path comparison. */
fn additional_root(path: &Path) -> Result<PathBuf, SandboxInvalidRootError> {
    let physical = path.canonicalize().map_err(|error| {
        SandboxInvalidRootError::additional(path, format!("cannot read the directory: {error}"))
    })?;
    if !physical.is_dir() {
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
            .contains("cannot read the directory")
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
