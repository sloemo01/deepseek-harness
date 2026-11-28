//! Git working-tree snapshots, tree diffs, and ignore checks.
//!
//! Ported from `packages/deliverables/workspace-changes/src/git.ts`. The
//! TypeScript package receives a subprocess capability; this unit owns a
//! native process runner with the same command contract, environment scrub,
//! timeout, cancellation, and bounded tail-output behavior.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Notify;

use super::numstat::{NumstatEntry, parse_numstat};
use super::paths::{canonical_path, is_inside, relative_path, to_posix};

/// Milliseconds a git child gets to exit after termination starts.
const TERMINATE_GRACE_MS: u64 = 2_000;
/// Retained stderr tail for diagnostics.
const STDERR_TAIL_BYTES: usize = 16 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Cooperative cancellation token equivalent to the source's `AbortSignal`.
#[derive(Clone, Debug, Default)]
pub struct Cancellation {
    inner: Arc<CancellationInner>,
}

#[derive(Debug, Default)]
struct CancellationInner {
    cancelled: AtomicBool,
    notify: Notify,
}

impl Cancellation {
    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            self.inner.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            self.inner.notify.notified().await;
        }
    }

    /// Combine two cancellation sources into one token. The returned second
    /// token stops the small forwarding task when the operation finishes.
    pub fn combine(a: &Cancellation, b: &Cancellation) -> (Cancellation, Cancellation) {
        let combined = Cancellation::default();
        if a.is_cancelled() || b.is_cancelled() {
            combined.cancel();
        }
        let done = Cancellation::default();
        let forward = combined.clone();
        let stop = done.clone();
        let first = a.clone();
        let second = b.clone();
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::select! {
                () = first.cancelled() => forward.cancel(),
                () = second.cancelled() => forward.cancel(),
                () = stop.cancelled() => {}
            }
        });
        (combined, done)
    }
}

/// Settled git command facts; a nonzero exit is a result, not an exception.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GitRunResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// True when stdout exceeded the output cap and lost its head.
    pub truncated: bool,
}

/// Per-command spawn facts.
#[derive(Clone, Debug, Default)]
pub struct GitRunOptions {
    pub cwd: String,
    pub env: Option<HashMap<String, String>>,
    pub stdin: Option<String>,
    /// In-memory stdout cap for this command, replacing the runner's cap.
    pub max_bytes: Option<usize>,
}

impl GitRunOptions {
    pub fn in_cwd(cwd: impl Into<String>) -> Self {
        Self {
            cwd: cwd.into(),
            env: None,
            stdin: None,
            max_bytes: None,
        }
    }

    pub fn with_env(mut self, env: HashMap<String, String>) -> Self {
        self.env = Some(env);
        self
    }

    pub fn with_stdin(mut self, stdin: String) -> Self {
        self.stdin = Some(stdin);
        self
    }

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }
}

/// Bounds every git command runs under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLimits {
    /// Milliseconds before a command is terminated.
    pub timeout_ms: u64,
    /// In-memory stdout cap in bytes.
    pub output_max_bytes: usize,
}

/// Runs one resolved git executable with scrubbed environment, timeout, and bounded output.
#[derive(Clone, Debug)]
pub struct GitRunner {
    executable: String,
    limits: GitLimits,
}

/// Git operation failure.
#[derive(Debug)]
pub enum GitError {
    Io(std::io::Error),
    Failed(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Failed(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for GitError {}

impl From<std::io::Error> for GitError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub type GitResult<T> = Result<T, GitError>;

async fn read_tail<R>(mut reader: R, cap: usize) -> std::io::Result<(Vec<u8>, bool)>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut tail = VecDeque::with_capacity(cap.min(8192));
    let mut total = 0usize;
    let mut chunk = [0u8; 8192];
    loop {
        let read = reader.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        total += read;
        if cap != 0 {
            for byte in &chunk[..read] {
                if tail.len() == cap {
                    tail.pop_front();
                }
                tail.push_back(*byte);
            }
        }
    }
    Ok((tail.into_iter().collect(), total > cap))
}

enum ChildOutcome {
    Exited(std::io::Result<std::process::ExitStatus>),
    TimedOut,
    Aborted,
}

impl GitRunner {
    pub fn new(executable: impl Into<String>, limits: GitLimits) -> Self {
        Self {
            executable: executable.into(),
            limits,
        }
    }

    /// Run `git <args>` to completion.
    pub async fn run(
        &self,
        args: &[&str],
        options: GitRunOptions,
        signal: &Cancellation,
    ) -> GitResult<GitRunResult> {
        let mut command = Command::new(&self.executable);
        command
            .args(args)
            .current_dir(&options.cwd)
            .stdin(if options.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_CONFIG_COUNT", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C");
        // Match the subprocess credential scrub for ambient indexed Git configuration.
        for (key, _) in std::env::vars() {
            if key.starts_with("GIT_CONFIG_KEY_") || key.starts_with("GIT_CONFIG_VALUE_") {
                command.env_remove(key);
            }
        }
        if let Some(env) = &options.env {
            command.envs(env);
        }
        let mut child = command.spawn().map_err(|error| {
            GitError::Failed(format!("spawn {} failed: {error}", self.executable))
        })?;
        if let Some(input) = options.stdin
            && let Some(mut stdin) = child.stdin.take()
        {
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let _ = stdin.write_all(input.as_bytes()).await;
                let _ = stdin.shutdown().await;
            });
        }
        let stdout_cap = options.max_bytes.unwrap_or(self.limits.output_max_bytes);
        let stdout_task = child
            .stdout
            .take()
            .map(|stdout| tokio::spawn(read_tail(stdout, stdout_cap)));
        let stderr_task = child
            .stderr
            .take()
            .map(|stderr| tokio::spawn(read_tail(stderr, STDERR_TAIL_BYTES)));

        let outcome = {
            let wait = child.wait();
            tokio::pin!(wait);
            tokio::select! {
                result = &mut wait => ChildOutcome::Exited(result),
                () = tokio::time::sleep(Duration::from_millis(self.limits.timeout_ms)) => ChildOutcome::TimedOut,
                () = signal.cancelled() => ChildOutcome::Aborted,
            }
        };

        let status = match outcome {
            ChildOutcome::Exited(result) => result?,
            ChildOutcome::TimedOut | ChildOutcome::Aborted => {
                let timed_out = matches!(outcome, ChildOutcome::TimedOut);
                // The subprocess runtime terminates politely first, then uses the
                // grace window before force-killing. On Unix there is no standard
                // SIGTERM primitive, so use the platform `kill` utility rather than
                // skipping straight to SIGKILL.
                #[cfg(unix)]
                if let Some(pid) = child.id() {
                    let _ = std::process::Command::new("kill")
                        .arg("-TERM")
                        .arg(pid.to_string())
                        .status();
                }
                #[cfg(not(unix))]
                let _ = child.start_kill();
                let grace =
                    tokio::time::timeout(Duration::from_millis(TERMINATE_GRACE_MS), child.wait())
                        .await;
                if grace.is_err() {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
                let command_text = format!("git {}", args.join(" "));
                return Err(GitError::Failed(if timed_out {
                    format!(
                        "{command_text} timed out after {}ms",
                        self.limits.timeout_ms
                    )
                } else {
                    format!("{command_text} was aborted")
                }));
            }
        };

        let stdout = match stdout_task {
            Some(task) => task
                .await
                .map_err(|error| GitError::Failed(error.to_string()))??,
            None => (Vec::new(), false),
        };
        let stderr = match stderr_task {
            Some(task) => task
                .await
                .map_err(|error| GitError::Failed(error.to_string()))??,
            None => (Vec::new(), false),
        };
        Ok(GitRunResult {
            exit_code: status.code(),
            stdout: String::from_utf8_lossy(&stdout.0).into_owned(),
            stderr: String::from_utf8_lossy(&stderr.0).into_owned(),
            truncated: stdout.1,
        })
    }
}

/// Reject a failed command with its stderr.
fn ok(result: GitRunResult, what: &str) -> GitResult<GitRunResult> {
    if result.exit_code != Some(0) {
        return Err(GitError::Failed(format!(
            "{what} failed: {}",
            result.stderr.trim()
        )));
    }
    Ok(result)
}

/// The repository enclosing a session working directory and the private directory its snapshots write to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitWorkspace {
    /// Repository top-level directory.
    pub root: String,
    /// Absolute git directory holding the repository's index.
    pub git_dir: String,
    /// Private directory holding snapshot objects and scratch indexes.
    pub scratch: String,
    /// Environment routing object writes to the private store.
    pub env: HashMap<String, String>,
    /// Work-tree paths a snapshot must skip.
    pub excludes: Vec<String>,
}

fn resolve_path(cwd: &str, value: &str) -> String {
    if Path::new(value).is_absolute() {
        value.to_string()
    } else {
        Path::new(cwd).join(value).to_string_lossy().into_owned()
    }
}

/// Locate the repository enclosing a working directory and prepare its private snapshot directory.
pub async fn locate_git_workspace<F, Fut>(
    git: &GitRunner,
    cwd: &str,
    scratch: F,
    signal: &Cancellation,
) -> GitResult<Option<GitWorkspace>>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String, GitError>>,
{
    let found = git
        .run(
            &[
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-path",
                "objects",
            ],
            GitRunOptions::in_cwd(cwd),
            signal,
        )
        .await?;
    if found.exit_code == Some(128)
        && found
            .stderr
            .to_ascii_lowercase()
            .contains("not a git repository")
    {
        return Ok(None);
    }
    let found = ok(found, "git rev-parse")?;
    let lines: Vec<String> = found
        .stdout
        .split('\n')
        .filter(|line| !line.is_empty())
        .map(|line| resolve_path(cwd, line))
        .collect();
    if lines.len() < 3 {
        return Err(GitError::Failed(
            "git rev-parse failed: incomplete output".to_string(),
        ));
    }
    let root = lines[0].clone();
    let git_dir = lines[1].clone();
    let repository_objects = lines[2].clone();
    // git reports the canonical root; compare the private directory in the same spelling.
    let directory = canonical_path(&scratch().await?).await;
    let objects = Path::new(&directory)
        .join("objects")
        .to_string_lossy()
        .into_owned();
    tokio::fs::create_dir_all(&objects).await?;
    let excludes = if is_inside(&root, &directory) {
        vec![to_posix(&relative_path(&root, &directory))]
    } else {
        Vec::new()
    };
    let env = HashMap::from([
        ("GIT_OBJECT_DIRECTORY".to_string(), objects),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".to_string(),
            repository_objects,
        ),
    ]);
    Ok(Some(GitWorkspace {
        root,
        git_dir,
        scratch: directory,
        env,
        excludes,
    }))
}

fn unique_child(directory: &str, prefix: &str) -> PathBuf {
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Path::new(directory).join(format!("{prefix}{}-{}", std::process::id(), nonce))
}

/// Write the complete work tree as a tree object through a private index.
pub async fn snapshot_tree(
    git: &GitRunner,
    workspace: &GitWorkspace,
    signal: &Cancellation,
) -> GitResult<String> {
    let scratch = unique_child(&workspace.scratch, "index-");
    tokio::fs::create_dir_all(&scratch).await?;
    let result = async {
        let index = scratch.join("index");
        // A repository without an index yet (fresh `git init`) starts from scratch.
        match tokio::fs::copy(Path::new(&workspace.git_dir).join("index"), &index).await {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(GitError::Io(error)),
        }
        let mut env = workspace.env.clone();
        env.insert(
            "GIT_INDEX_FILE".to_string(),
            index.to_string_lossy().into_owned(),
        );
        let mut args = vec!["add", "--all", "--ignore-errors"];
        let mut owned_excludes = Vec::new();
        if !workspace.excludes.is_empty() {
            args.push("--");
            args.push(".");
            for path in &workspace.excludes {
                owned_excludes.push(format!(":(exclude){path}"));
            }
            for path in &owned_excludes {
                args.push(path);
            }
        }
        let added = git
            .run(
                &args,
                GitRunOptions::in_cwd(&workspace.root).with_env(env.clone()),
                signal,
            )
            .await?;
        // `--ignore-errors` reports skipped unreadable files through exit code 1.
        if added.exit_code != Some(1) {
            ok(added, &format!("git add in {}", workspace.root))?;
        }
        let written = git
            .run(
                &["write-tree"],
                GitRunOptions::in_cwd(&workspace.root).with_env(env),
                signal,
            )
            .await?;
        Ok(ok(written, "git write-tree")?.stdout.trim().to_string())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    result
}

/// A blob one snapshot tree holds at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeBlob {
    pub oid: String,
    /// Object size in bytes.
    pub size: usize,
}

/// The blob a snapshot tree holds at one path.
pub async fn tree_blob(
    git: &GitRunner,
    workspace: &GitWorkspace,
    tree: &str,
    path: &str,
    signal: &Cancellation,
) -> GitResult<Option<TreeBlob>> {
    let mut env = workspace.env.clone();
    env.insert("GIT_LITERAL_PATHSPECS".to_string(), "1".to_string());
    let result = ok(
        git.run(
            &["ls-tree", "-z", "-l", tree, "--", path],
            GitRunOptions::in_cwd(&workspace.root).with_env(env),
            signal,
        )
        .await?,
        "git ls-tree",
    )?;
    let entry = result.stdout.split('\0').next().unwrap_or("");
    let Some(tab) = entry.find('\t') else {
        return Ok(None);
    };
    let header = &entry[..tab];
    let parts: Vec<&str> = header.split_whitespace().collect();
    if parts.len() != 4
        || !parts[0].chars().all(|ch| ch.is_ascii_digit())
        || parts[1] != "blob"
        || !parts[2]
            .chars()
            .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch))
    {
        return Ok(None);
    }
    let Ok(size) = parts[3].parse::<usize>() else {
        return Ok(None);
    };
    Ok(Some(TreeBlob {
        oid: parts[2].to_string(),
        size,
    }))
}

/// The text of one blob whose size `tree_blob` reported within the cap.
pub async fn blob_text(
    git: &GitRunner,
    workspace: &GitWorkspace,
    oid: &str,
    max_bytes: usize,
    signal: &Cancellation,
) -> GitResult<String> {
    let result = ok(
        git.run(
            &["cat-file", "blob", oid],
            GitRunOptions::in_cwd(&workspace.root)
                .with_env(workspace.env.clone())
                .with_max_bytes(max_bytes),
            signal,
        )
        .await?,
        "git cat-file",
    )?;
    if result.truncated {
        return Err(GitError::Failed(format!(
            "blob {oid} exceeds {max_bytes} bytes"
        )));
    }
    Ok(result.stdout)
}

/// Per-file line counts between two snapshot trees, with renames detected.
pub async fn diff_trees(
    git: &GitRunner,
    workspace: &GitWorkspace,
    before: &str,
    after: &str,
    signal: &Cancellation,
) -> GitResult<Vec<NumstatEntry>> {
    if before == after {
        return Ok(Vec::new());
    }
    let result = ok(
        git.run(
            &["diff-tree", "-r", "-M", "-z", "--numstat", before, after],
            GitRunOptions::in_cwd(&workspace.root).with_env(workspace.env.clone()),
            signal,
        )
        .await?,
        "git diff-tree",
    )?;
    if result.truncated {
        return Err(GitError::Failed(
            "git diff-tree output exceeded the configured cap".to_string(),
        ));
    }
    parse_numstat(&result.stdout).map_err(GitError::Failed)
}

/// Work-tree directories the index records as gitlinks.
pub async fn gitlink_paths(
    git: &GitRunner,
    workspace: &GitWorkspace,
    signal: &Cancellation,
) -> GitResult<HashSet<String>> {
    let result = ok(
        git.run(
            &["ls-files", "-z", "--stage"],
            GitRunOptions::in_cwd(&workspace.root).with_env(workspace.env.clone()),
            signal,
        )
        .await?,
        "git ls-files",
    )?;
    let mut links = HashSet::new();
    for entry in result.stdout.split('\0') {
        if entry.starts_with("160000 ")
            && let Some(tab) = entry.find('\t')
        {
            links.insert(entry[tab + 1..].to_string());
        }
    }
    Ok(links)
}

/// The subset of work-tree paths that the repository ignores.
pub async fn ignored_paths(
    git: &GitRunner,
    workspace: &GitWorkspace,
    paths: &[String],
    signal: &Cancellation,
) -> GitResult<HashSet<String>> {
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let stdin = format!("{}\0", paths.join("\0"));
    let result = git
        .run(
            &["check-ignore", "-z", "--stdin"],
            GitRunOptions::in_cwd(&workspace.root)
                .with_env(workspace.env.clone())
                .with_stdin(stdin),
            signal,
        )
        .await?;
    if result.exit_code == Some(1) {
        return Ok(HashSet::new());
    }
    Ok(ok(result, "git check-ignore")?
        .stdout
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn git_version_runs_and_is_not_truncated() {
        let runner = GitRunner::new(
            "git",
            GitLimits {
                timeout_ms: 30_000,
                output_max_bytes: 1024,
            },
        );
        let result = runner
            .run(
                &["--version"],
                GitRunOptions::in_cwd(std::env::temp_dir().to_string_lossy()),
                &Cancellation::default(),
            )
            .await
            .unwrap();
        assert_eq!(result.exit_code, Some(0));
        assert!(result.stdout.contains("git version"));
        assert!(!result.truncated);
    }

    #[tokio::test]
    async fn stdout_tail_is_truncated() {
        let runner = GitRunner::new(
            "git",
            GitLimits {
                timeout_ms: 30_000,
                output_max_bytes: 8,
            },
        );
        let result = runner
            .run(
                &["--version"],
                GitRunOptions::in_cwd(std::env::temp_dir().to_string_lossy()),
                &Cancellation::default(),
            )
            .await
            .unwrap();
        assert!(result.truncated);
        assert!(result.stdout.len() <= 8);
    }
}
