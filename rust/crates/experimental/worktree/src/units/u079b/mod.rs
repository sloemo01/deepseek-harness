//! Git worktree allocation, creation/entry/restore projection, conservative
//! reclamation, and stable machine-routable errors.
//!
//! Cordis tool/service registration is intentionally outside this module. The
//! public facade accepts a narrow `GitRunner` so native, SSH, and sandboxed
//! execution worlds can each execute the same commands in their own authority.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

/// Every stable worktree failure class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorktreeErrorCode {
    #[serde(rename = "WORKTREE_INVALID_ARGUMENT")]
    InvalidArgument,
    #[serde(rename = "WORKTREE_ALREADY_EXISTS")]
    AlreadyExists,
    #[serde(rename = "WORKTREE_LOCKED")]
    Locked,
    #[serde(rename = "WORKTREE_NOT_FOUND")]
    NotFound,
    #[serde(rename = "WORKTREE_NOT_ENTERED")]
    NotEntered,
    #[serde(rename = "WORKTREE_COMMAND_FAILED")]
    CommandFailed,
    #[serde(rename = "WORKTREE_OUTPUT_TOO_LARGE")]
    OutputTooLarge,
    #[serde(rename = "WORKTREE_TIMEOUT")]
    Timeout,
    #[serde(rename = "WORKTREE_UNAVAILABLE")]
    Unavailable,
}

/// Worktree failure carrying a stable routing code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeError {
    pub message: String,
    pub code: WorktreeErrorCode,
}

impl WorktreeError {
    pub fn new(code: WorktreeErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl fmt::Display for WorktreeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for WorktreeError {}

/// A new checkout from a local revision, or a remote-tracking branch fetched first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreateWorktreeRequest {
    pub name: Option<String>,
    pub from: Option<String>,
    pub fetch: bool,
}

/// Committed Git baseline and resulting working directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedWorktree {
    pub path: PathBuf,
    pub branch: String,
    pub base_commit: String,
    pub repository_root: PathBuf,
}

/// An existing checkout in the pool of the calling checkout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnterWorktreeRequest {
    pub name: String,
}

/// An existing checkout entered by a Session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnteredWorktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub repository_root: PathBuf,
}

/// User-visible creation/restoration stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CreateWorktreePhase {
    Fetch,
    Prepare,
    Checkout,
}

/// A removed checkout to check out again at its recorded directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreWorktreeRequest {
    pub path: PathBuf,
    pub branch: String,
    pub base_commit: String,
    pub repository_root: PathBuf,
}

/// Outcome of one restoration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredWorktree {
    pub path: PathBuf,
    pub branch_recreated: bool,
}

/// One checkout in a Session log and whether that Session created it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCreation {
    pub worktree: CreatedWorktree,
    pub owned: bool,
}

/// State of one archive-triggered cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeCleanupStatus {
    Scheduled,
    Retained,
    Removed,
    Failed,
}

/// Process-local state of one cleanup revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCleanup {
    pub revision: u64,
    pub status: WorktreeCleanupStatus,
}

/// One Session record relevant to worktree projection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WorktreeRecord {
    #[serde(rename = "plugin:worktree/created")]
    Created { worktree: CreatedWorktree },
    #[serde(rename = "plugin:worktree/entered")]
    Entered { worktree: EnteredWorktree },
    #[serde(rename = "plugin:worktree/exited")]
    Exited,
    #[serde(rename = "plugin:worktree/restored")]
    Restored { worktree: RestoredWorktree },
}

/// Durable worktree state reconstructed by folding Session records.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorktreeProjection {
    pub creations: Vec<CreatedWorktree>,
    pub entered: Option<EnteredWorktree>,
}

impl WorktreeProjection {
    /// Fold records in log order; creation is append-only and entry is current state.
    pub fn fold(records: impl IntoIterator<Item = WorktreeRecord>) -> Self {
        let mut projection = Self::default();
        for record in records {
            match record {
                WorktreeRecord::Created { worktree } => {
                    if !projection
                        .creations
                        .iter()
                        .any(|item| item.path == worktree.path)
                    {
                        projection.creations.push(worktree);
                    }
                }
                WorktreeRecord::Entered { worktree } => projection.entered = Some(worktree),
                WorktreeRecord::Exited => projection.entered = None,
                WorktreeRecord::Restored { .. } => {}
            }
        }
        projection
    }

    /// Resolve the worktree currently entered, failing with the exact public class when absent.
    pub fn entered(&self) -> Result<&EnteredWorktree, WorktreeError> {
        self.entered.as_ref().ok_or_else(|| {
            WorktreeError::new(
                WorktreeErrorCode::NotEntered,
                "The Session's working directory lies in no worktree its log records, so there is none to exit",
            )
        })
    }
}

/// Validate Git branch/worktree name syntax before invoking Git.
pub fn validate_worktree_name(name: &str) -> Result<(), WorktreeError> {
    let invalid = name.is_empty()
        || name.len() > 160
        || name.starts_with('-')
        || name.ends_with('/')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains('@')
        || name.contains(char::is_whitespace)
        || name.chars().any(|character| {
            matches!(character, ':' | '?' | '*' | '[' | '\\' | '^' | '~') || character.is_control()
        })
        || name
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with('.'));
    if invalid {
        return Err(WorktreeError::new(
            WorktreeErrorCode::InvalidArgument,
            format!(
                "Invalid worktree branch name {name:?}; choose a Git branch name without spaces or revision syntax"
            ),
        ));
    }
    Ok(())
}

/// Generate a pool-local name from a session UUID plus random hex.
pub fn generated_worktree_name(session_id: &str, random_hex: &str) -> String {
    let compact_session = session_id
        .chars()
        .filter(|character| character.is_ascii_hexdigit())
        .take(8)
        .collect::<String>();
    let compact_random = random_hex
        .chars()
        .filter(|character| character.is_ascii_hexdigit())
        .take(8)
        .collect::<String>();
    format!("dsh-{compact_session}-{compact_random}")
}

/// Captured command process result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Command policy shared by local and remote execution worlds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitCommandPolicy {
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for GitCommandPolicy {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            max_output_bytes: 1024 * 1024,
        }
    }
}

async fn capped<R>(pipe: &mut R, cap: usize) -> Result<Vec<u8>, WorktreeError>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut output = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = pipe.read(&mut chunk).await.map_err(|error| {
            WorktreeError::new(WorktreeErrorCode::CommandFailed, error.to_string())
        })?;
        if read == 0 {
            break;
        }
        if output.len() + read > cap {
            return Err(WorktreeError::new(
                WorktreeErrorCode::OutputTooLarge,
                "Git command output exceeded the configured maxOutputBytes",
            ));
        }
        output.extend_from_slice(&chunk[..read]);
    }
    Ok(output)
}

/// Run one Git command in a repository without inheriting hook/session environment.
pub async fn run_git(
    repository: &Path,
    arguments: &[&str],
    policy: GitCommandPolicy,
) -> Result<CommandOutput, WorktreeError> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| {
        WorktreeError::new(
            WorktreeErrorCode::CommandFailed,
            format!("Unable to start git: {error}"),
        )
    })?;
    let mut stdout_pipe = child.stdout.take().expect("piped stdout");
    let mut stderr_pipe = child.stderr.take().expect("piped stderr");
    let stdout_task =
        tokio::spawn(async move { capped(&mut stdout_pipe, policy.max_output_bytes).await });
    let stderr_task =
        tokio::spawn(async move { capped(&mut stderr_pipe, policy.max_output_bytes).await });
    let wait = timeout(policy.timeout, child.wait()).await;
    let status = match wait {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            return Err(WorktreeError::new(
                WorktreeErrorCode::CommandFailed,
                error.to_string(),
            ));
        }
        Err(_) => {
            let _ = child.kill().await;
            return Err(WorktreeError::new(
                WorktreeErrorCode::Timeout,
                "Git command exceeded the configured timeoutMs; its effects are unknown, inspect the repository before retrying",
            ));
        }
    };
    let stdout = stdout_task.await.map_err(|error| {
        WorktreeError::new(WorktreeErrorCode::CommandFailed, error.to_string())
    })??;
    let stderr = stderr_task.await.map_err(|error| {
        WorktreeError::new(WorktreeErrorCode::CommandFailed, error.to_string())
    })??;
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_owned();
        return Err(WorktreeError::new(
            WorktreeErrorCode::CommandFailed,
            format!(
                "git {} exited with status {}{}",
                arguments.join(" "),
                status.code().unwrap_or(-1),
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            ),
        ));
    }
    Ok(CommandOutput {
        status: status.code().unwrap_or(0),
        stdout,
        stderr,
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Resolve canonical repository root.
pub async fn repository_root(
    cwd: &Path,
    policy: GitCommandPolicy,
) -> Result<PathBuf, WorktreeError> {
    let output = run_git(cwd, &["rev-parse", "--show-toplevel"], policy).await?;
    Ok(PathBuf::from(text(&output.stdout)))
}

/// Resolve one revision to a commit object name.
pub async fn resolve_revision(
    repository: &Path,
    revision: &str,
    policy: GitCommandPolicy,
) -> Result<String, WorktreeError> {
    if revision.trim().is_empty() || revision.starts_with('-') {
        return Err(WorktreeError::new(
            WorktreeErrorCode::InvalidArgument,
            format!("Invalid revision {revision:?}"),
        ));
    }
    let output = run_git(
        repository,
        &["rev-parse", "--verify", &format!("{revision}^{{commit}}")],
        policy,
    )
    .await?;
    Ok(text(&output.stdout))
}

/// Create a worktree branch and checkout atomically as far as Git provides.
pub async fn create_worktree(
    repository: &Path,
    request: &CreateWorktreeRequest,
    random_hex: &str,
    session_id: &str,
    policy: GitCommandPolicy,
) -> Result<CreatedWorktree, WorktreeError> {
    let root = repository_root(repository, policy).await?;
    let name = request
        .name
        .clone()
        .unwrap_or_else(|| generated_worktree_name(session_id, random_hex));
    validate_worktree_name(&name)?;
    if request.fetch {
        let from = request.from.as_deref().ok_or_else(|| {
            WorktreeError::new(
                WorktreeErrorCode::InvalidArgument,
                "fetch:true requires a remote-tracking branch in `from`",
            )
        })?;
        let stripped = from.strip_prefix("refs/remotes/").ok_or_else(|| {
            WorktreeError::new(
                WorktreeErrorCode::InvalidArgument,
                "fetch:true requires from to name refs/remotes/<remote>/<branch>",
            )
        })?;
        let mut parts = stripped.splitn(2, '/');
        let remote = parts.next().unwrap_or_default();
        let branch = parts.next().unwrap_or_default();
        if remote.is_empty() || branch.is_empty() {
            return Err(WorktreeError::new(
                WorktreeErrorCode::InvalidArgument,
                "fetch:true requires from to name refs/remotes/<remote>/<branch>",
            ));
        }
        run_git(
            &root,
            &[
                "fetch",
                "--no-tags",
                remote,
                &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}"),
            ],
            policy,
        )
        .await?;
    }
    let revision = request.from.as_deref().unwrap_or("HEAD");
    let base_commit = resolve_revision(&root, revision, policy).await?;
    let path = root
        .parent()
        .unwrap_or_else(|| Path::new("/"))
        .join(format!("{name}.worktree"));
    if path.exists() {
        return Err(WorktreeError::new(
            WorktreeErrorCode::AlreadyExists,
            format!(
                "Checkout path {} already exists; choose another name or reuse it",
                path.display()
            ),
        ));
    }
    let output = run_git(
        &root,
        &[
            "worktree",
            "add",
            "-b",
            &name,
            path.to_str().unwrap_or(&name),
            &base_commit,
        ],
        policy,
    )
    .await;
    if let Err(error) = output {
        if error.message.contains("already exists") {
            return Err(WorktreeError::new(
                WorktreeErrorCode::AlreadyExists,
                format!(
                    "Branch {name:?} already exists; choose another name or reuse the existing checkout"
                ),
            ));
        }
        return Err(error);
    }
    Ok(CreatedWorktree {
        path,
        branch: name,
        base_commit,
        repository_root: root,
    })
}

/// List registered worktree checkouts in NUL-separated porcelain output.
pub fn parse_worktree_list(output: &[u8]) -> Vec<(PathBuf, Option<String>, bool)> {
    let text = String::from_utf8_lossy(output);
    text.split("\n\n")
        .filter_map(|block| {
            let mut path = None;
            let mut branch = None;
            let mut locked = false;
            for line in block.lines() {
                if let Some(value) = line.strip_prefix("worktree ") {
                    path = Some(PathBuf::from(value));
                }
                if let Some(value) = line.strip_prefix("branch ") {
                    branch = Some(
                        value
                            .strip_prefix("refs/heads/")
                            .unwrap_or(value)
                            .to_owned(),
                    );
                }
                if line == "locked" || line.starts_with("locked ") {
                    locked = true;
                }
            }
            path.map(|path| (path, branch, locked))
        })
        .collect()
}

/// Enter a registered pool worktree by name.
pub async fn enter_worktree(
    repository: &Path,
    request: &EnterWorktreeRequest,
    policy: GitCommandPolicy,
) -> Result<EnteredWorktree, WorktreeError> {
    validate_worktree_name(&request.name)?;
    let root = repository_root(repository, policy).await?;
    let output = run_git(&root, &["worktree", "list", "--porcelain", "-z"], policy).await?;
    // Porcelain -z is newline oriented for record separators in common Git versions; parsing both forms is conservative.
    let normalized = if output.stdout.contains(&0) {
        output
            .stdout
            .iter()
            .map(|byte| if *byte == 0 { b'\n' } else { *byte })
            .collect::<Vec<_>>()
    } else {
        output.stdout
    };
    for (path, branch, _) in parse_worktree_list(&normalized) {
        if path.file_name().and_then(|name| name.to_str()) == Some(request.name.as_str()) {
            return Ok(EnteredWorktree {
                path,
                branch,
                repository_root: root,
            });
        }
    }
    Err(WorktreeError::new(
        WorktreeErrorCode::NotFound,
        format!(
            "The pool of the checkout the Session works in holds no registered worktree named {:?}",
            request.name
        ),
    ))
}

/// Whether removal is conservative enough to attempt automatically.
pub fn removal_is_safe(
    path: &Path,
    branch_exists: bool,
    locked: bool,
    has_changes: bool,
    has_untracked: bool,
) -> Result<(), WorktreeError> {
    if locked {
        return Err(WorktreeError::new(
            WorktreeErrorCode::Locked,
            format!(
                "Git keeps {} locked; unlock it before cleanup",
                path.display()
            ),
        ));
    }
    if !branch_exists || has_changes || has_untracked {
        return Err(WorktreeError::new(
            WorktreeErrorCode::NotFound,
            format!(
                "{} is retained because its branch or checkout contents are not fully replaceable",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_names_are_pool_safe() {
        let name = generated_worktree_name("550e8400-e29b-41d4-a716-446655440000", "abcdef123456");
        assert_eq!(name, "dsh-550e8400-abcdef12");
        validate_worktree_name(&name).unwrap();
    }

    #[test]
    fn projection_tracks_entry() {
        let created = CreatedWorktree {
            path: "/tmp/w".into(),
            branch: "b".into(),
            base_commit: "c".into(),
            repository_root: "/tmp/r".into(),
        };
        let entered = EnteredWorktree {
            path: created.path.clone(),
            branch: Some("b".into()),
            repository_root: created.repository_root.clone(),
        };
        let projection = WorktreeProjection::fold([
            WorktreeRecord::Created { worktree: created },
            WorktreeRecord::Entered { worktree: entered },
            WorktreeRecord::Exited,
        ]);
        assert!(projection.entered.is_none());
    }
}
