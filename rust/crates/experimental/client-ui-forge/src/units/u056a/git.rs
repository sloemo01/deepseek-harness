//! Native Git execution and checkout inspection.
//!
//! `git.ts` runs through the harness subprocess/sandbox capability seam. That
//! seam is owned by another migration lane, so this unit defines the narrow
//! [`GitExecutionWorld`] facade it needs: executable resolution, optional
//! confinement, and bounded spawn/collect. [`DirectExecutionWorld`] implements
//! the unconfined native world used by tests and by the initial GPUI host.

use std::fmt::{Display, Formatter};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;

use super::cancel::Cancellation;
use crate::units::u044::branch_name::LOCAL_REF_PREFIX;
use crate::units::u044::parse::{GitRemote, parse_name, parse_remotes, parse_top_level};
use crate::units::u044::types::{Config, ForgeCheckout};

/// Arguments before every subcommand: no index refresh writes, hooks, or filesystem monitor.
pub const GIT_PREFIX: [&str; 5] = [
    "--no-optional-locks",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];

/// Repository/configuration/replacement-ref selectors scrubbed from the inherited environment.
pub const GIT_SCRUBBED_ENV: [&str; 15] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CEILING_DIRECTORIES",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_ATTR_SOURCE",
];

/// Fixed environment values from the TypeScript oracle.
pub const GIT_FIXED_ENV: [(&str, &str); 4] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("LC_ALL", "C"),
];

/// Resolved Git executable and process limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitConfig {
    pub git_command: String,
    pub git_timeout_ms: u64,
    pub grace_ms: u64,
    pub max_output_bytes: usize,
}

impl From<&Config> for GitConfig {
    fn from(config: &Config) -> Self {
        Self {
            git_command: config.git_command.clone(),
            git_timeout_ms: config.git_timeout_ms,
            grace_ms: config.grace_ms,
            max_output_bytes: config.max_output_bytes,
        }
    }
}

/// Checkout facts with the upstream and remotes used to recognize the code host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub checkout: ForgeCheckout,
    pub common_dir: String,
    pub upstream: Option<String>,
    pub remotes: Vec<GitRemote>,
}

/// Complete output of one Git command that exited with an allowed code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    Resolve(String),
    Spawn(String),
    Timeout(String),
    Cancelled(String),
    Failed {
        name: String,
        code: String,
        diagnostic: String,
    },
    OutputTooLarge {
        name: String,
    },
    InvalidOutput(String),
}

impl Display for GitError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Resolve(message) | Self::Spawn(message) | Self::InvalidOutput(message) => {
                write!(f, "{message}")
            }
            Self::Timeout(name) => write!(f, "git {name} timed out"),
            Self::Cancelled(reason) => write!(f, "{reason}"),
            Self::Failed {
                name,
                code,
                diagnostic,
            } => write!(f, "git {name} failed ({code}): {diagnostic}"),
            Self::OutputTooLarge { name } => {
                write!(f, "git {name} output exceeds maxOutputBytes")
            }
        }
    }
}

impl std::error::Error for GitError {}

pub type GitResult<T> = Result<T, GitError>;

/// First non-empty trimmed line, or the exact fallback used by the oracle.
pub fn first_line(text: &str) -> String {
    text.split(['\r', '\n'])
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_string()
}

/// Sandboxing facts the subprocess seam supplies. The Git port only needs the
/// mode and workspace root to decide whether to confine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxMode {
    DangerFullAccess,
    Confined,
}

/// One bounded process execution request after policy resolution.
#[derive(Clone, Debug)]
pub struct GitExecutionRequest {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: String,
    pub config_overrides: Vec<(String, String)>,
    pub timeout: Duration,
    pub grace: Duration,
    pub max_output_bytes: usize,
    pub name: String,
    pub signal: Cancellation,
}

/// Narrow cross-lane subprocess/sandbox facade consumed by this unit.
pub trait GitExecutionWorld: Send + Sync {
    fn resolve_executable(&self, command: &str) -> GitResult<PathBuf>;
    fn confine(&self, argv: Vec<String>, policy: &SandboxExecutionPolicy)
    -> GitResult<Vec<String>>;
    fn execute(&self, request: GitExecutionRequest) -> GitResult<GitOutput>;
}

/// Direct native process world. It implements resolution and exact environment,
/// prefix, capture, cancellation, and output-limit behavior, but deliberately
/// does not pretend to provide OS sandbox confinement.
pub struct DirectExecutionWorld;

impl GitExecutionWorld for DirectExecutionWorld {
    fn resolve_executable(&self, command: &str) -> GitResult<PathBuf> {
        resolve_executable(command)
    }

    fn confine(
        &self,
        argv: Vec<String>,
        policy: &SandboxExecutionPolicy,
    ) -> GitResult<Vec<String>> {
        if policy.mode == SandboxMode::Confined {
            return Err(GitError::Spawn(
                "git execution requires the sandbox confinement service".to_string(),
            ));
        }
        Ok(argv)
    }

    fn execute(&self, request: GitExecutionRequest) -> GitResult<GitOutput> {
        execute_bounded(&request)
    }
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(windows)]
fn executable(path: &Path) -> bool {
    path.is_file()
}

fn resolve_executable(command: &str) -> GitResult<PathBuf> {
    let path = PathBuf::from(command);
    if path.is_absolute() || command.contains(std::path::MAIN_SEPARATOR) {
        return if executable(&path) {
            Ok(path)
        } else {
            Err(GitError::Resolve(format!(
                "git executable {command:?} is not executable"
            )))
        };
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join(command);
            if executable(&candidate) {
                return Ok(candidate);
            }
            #[cfg(windows)]
            for extension in ["exe", "cmd", "bat"] {
                let candidate = directory.join(format!("{command}.{extension}"));
                if executable(&candidate) {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(GitError::Resolve(format!(
        "git executable {command:?} was not found"
    )))
}

struct StreamCapture {
    text: String,
    lossy: bool,
}

fn capture_stream(
    mut stream: impl Read + Send + 'static,
    max: usize,
) -> thread::JoinHandle<StreamCapture> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut total = 0usize;
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    total = total.saturating_add(read);
                    if bytes.len() < max {
                        let remaining = max - bytes.len();
                        bytes.extend_from_slice(&chunk[..read.min(remaining)]);
                    }
                }
                Err(_) => break,
            }
        }
        let lossy = total > max;
        StreamCapture {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            lossy,
        }
    })
}

fn spawn_command(request: &GitExecutionRequest) -> GitResult<Child> {
    let mut command = Command::new(&request.program);
    command
        .args(&request.args)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in GIT_SCRUBBED_ENV {
        command.env_remove(key);
    }
    for (key, value) in GIT_FIXED_ENV {
        command.env(key, value);
    }
    command.env(
        "GIT_CONFIG_COUNT",
        request.config_overrides.len().to_string(),
    );
    for (index, (key, value)) in request.config_overrides.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), key)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    command
        .spawn()
        .map_err(|error| GitError::Spawn(format!("git {} cannot start: {error}", request.name)))
}

fn execute_bounded(request: &GitExecutionRequest) -> GitResult<GitOutput> {
    let mut child = spawn_command(request)?;
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    let stdout_reader = capture_stream(stdout, request.max_output_bytes);
    let stderr_reader = capture_stream(stderr, request.max_output_bytes);
    let started = Instant::now();
    let status = loop {
        if request.signal.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError::Cancelled(request.signal.reason()));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= request.timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::Timeout(request.name.clone()));
            }
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::Spawn(format!(
                    "git {} cannot be waited: {error}",
                    request.name
                )));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or(StreamCapture {
        text: String::new(),
        lossy: true,
    });
    let stderr = stderr_reader.join().unwrap_or(StreamCapture {
        text: String::new(),
        lossy: true,
    });
    if stdout.lossy {
        return Err(GitError::OutputTooLarge {
            name: request.name.clone(),
        });
    }
    Ok(GitOutput {
        stdout: stdout.text,
        stderr: stderr.text,
        exit_code: status.code().unwrap_or(-1),
    })
}

/// Git runner bound to one directory, policy, cancellation token, and execution world.
pub struct NativeGit<'a> {
    pub world: &'a dyn GitExecutionWorld,
    pub config: &'a GitConfig,
    pub policy: SandboxExecutionPolicy,
    pub directory: String,
    pub signal: Cancellation,
}

impl NativeGit<'_> {
    /// Run one subcommand with optional command-local configuration.
    pub fn run(
        &self,
        name: &str,
        args: &[&str],
        allowed_exit_codes: &[i32],
        config_overrides: &[(String, String)],
    ) -> GitResult<GitOutput> {
        self.signal.check().map_err(GitError::Cancelled)?;
        let program = self.world.resolve_executable(&self.config.git_command)?;
        let mut argv = vec![program.to_string_lossy().into_owned()];
        argv.extend(GIT_PREFIX.iter().map(|arg| (*arg).to_string()));
        argv.extend(args.iter().map(|arg| (*arg).to_string()));
        let argv = if self.policy.mode == SandboxMode::DangerFullAccess {
            argv
        } else {
            self.world.confine(argv, &self.policy)?
        };
        let program = PathBuf::from(argv.first().cloned().unwrap_or_default());
        let output = self.world.execute(GitExecutionRequest {
            program,
            args: argv.into_iter().skip(1).collect(),
            cwd: self.directory.clone(),
            config_overrides: config_overrides.to_vec(),
            timeout: Duration::from_millis(self.config.git_timeout_ms),
            grace: Duration::from_millis(self.config.grace_ms),
            max_output_bytes: self.config.max_output_bytes,
            name: name.to_string(),
            signal: self.signal.clone(),
        })?;
        if !allowed_exit_codes.contains(&output.exit_code) {
            return Err(GitError::Failed {
                name: name.to_string(),
                code: if output.exit_code < 0 {
                    "signal".to_string()
                } else {
                    output.exit_code.to_string()
                },
                diagnostic: first_line(&output.stderr),
            });
        }
        Ok(output)
    }

    pub fn ok(&self, name: &str, args: &[&str]) -> GitResult<GitOutput> {
        self.run(name, args, &[0], &[])
    }
}

/// Bind the Git runner to one execution world and directory.
pub fn git_in<'a>(
    world: &'a dyn GitExecutionWorld,
    config: &'a GitConfig,
    policy: SandboxExecutionPolicy,
    directory: impl Into<String>,
    signal: Cancellation,
) -> NativeGit<'a> {
    NativeGit {
        world,
        config,
        policy,
        directory: directory.into(),
        signal,
    }
}

/// Canonical process path of a path Git printed, resolved relative to the checkout it ran in.
pub fn canonical_process_path(path: &str, cwd: &str) -> String {
    let path = PathBuf::from(path);
    let absolute = if path.is_absolute() {
        path
    } else {
        Path::new(cwd).join(path)
    };
    std::fs::canonicalize(&absolute)
        .unwrap_or(absolute)
        .to_string_lossy()
        .into_owned()
}

/// Read the checked-out local branch, including an unborn one.
pub fn current_branch(git: &NativeGit<'_>) -> GitResult<Option<String>> {
    let head = git.run(
        "symbolic-ref",
        &["symbolic-ref", "--quiet", "HEAD"],
        &[0, 1],
        &[],
    )?;
    Ok(if head.exit_code == 0 {
        parse_name(&head.stdout)
            .and_then(|reference| reference.strip_prefix(LOCAL_REF_PREFIX).map(str::to_string))
    } else {
        None
    })
}

/// Read the abbreviated commit HEAD names; `None` while the branch has no commit.
pub fn head_commit(git: &NativeGit<'_>) -> GitResult<Option<String>> {
    let head = git.run("head", &["rev-parse", "--short", "HEAD"], &[0, 128], &[])?;
    Ok(if head.exit_code == 0 {
        parse_name(&head.stdout)
    } else {
        None
    })
}

/// Run one Git command under the fixed prefix, scrubbed environment, sandbox policy,
/// cancellation, timeout, output budget, and allowed-exit-code rules.
pub fn run_git(
    world: &dyn GitExecutionWorld,
    config: &GitConfig,
    policy: SandboxExecutionPolicy,
    cwd: &str,
    name: &str,
    args: &[&str],
    signal: Cancellation,
    allowed_exit_codes: &[i32],
    config_overrides: &[(String, String)],
) -> GitResult<GitOutput> {
    git_in(world, config, policy, cwd, signal).run(name, args, allowed_exit_codes, config_overrides)
}

/// Inspect the checkout containing `directory`; `Ok(None)` means it is not inside a work tree.
pub fn inspect_checkout(
    world: &dyn GitExecutionWorld,
    config: &GitConfig,
    policy: SandboxExecutionPolicy,
    directory: &str,
    signal: Cancellation,
) -> GitResult<Option<Inspection>> {
    let git = git_in(world, config, policy.clone(), directory, signal.clone());
    let top = git.run(
        "rev-parse",
        &["rev-parse", "--show-toplevel"],
        &[0, 128],
        &[],
    )?;
    if top.exit_code != 0 {
        let not_a_checkout = Regex::new(r"(?i)not a git repository|must be run in a work tree")
            .expect("checkout diagnostic regex");
        if not_a_checkout.is_match(&top.stderr) {
            return Ok(None);
        }
        return Err(GitError::Failed {
            name: "rev-parse".to_string(),
            code: top.exit_code.to_string(),
            diagnostic: first_line(&top.stderr),
        });
    }
    let top =
        parse_top_level(&top.stdout).map_err(|error| GitError::InvalidOutput(error.into()))?;

    // Match the oracle's concurrent read fan-out. Each runner shares the same
    // execution world, directory, policy, and cancellation token.
    type Facts = GitResult<(
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        GitOutput,
        GitOutput,
    )>;
    let facts: Facts = thread::scope(|scope| {
        let root_task = scope.spawn(|| Ok(canonical_process_path(&top, directory)));
        let common_task = scope.spawn(|| {
            let output = git.ok(
                "common-dir",
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )?;
            let path = parse_top_level(&output.stdout)
                .map_err(|error| GitError::InvalidOutput(error.into()))?;
            Ok(canonical_process_path(&path, directory))
        });
        let dir_task = scope.spawn(|| {
            let output = git.ok(
                "git-dir",
                &["rev-parse", "--path-format=absolute", "--git-dir"],
            )?;
            let path = parse_top_level(&output.stdout)
                .map_err(|error| GitError::InvalidOutput(error.into()))?;
            Ok(canonical_process_path(&path, directory))
        });
        let branch_task = scope.spawn(|| current_branch(&git));
        let commit_task = scope.spawn(|| head_commit(&git));
        let upstream_task = scope.spawn(|| {
            git.run(
                "upstream",
                &[
                    "rev-parse",
                    "--abbrev-ref",
                    "--symbolic-full-name",
                    "@{upstream}",
                ],
                &[0, 128],
                &[],
            )
        });
        let remotes_task = scope.spawn(|| git.ok("remote", &["remote", "-v"]));
        Ok((
            root_task.join().expect("root task")?,
            common_task.join().expect("common-dir task")?,
            dir_task.join().expect("git-dir task")?,
            branch_task.join().expect("branch task")?,
            commit_task.join().expect("head task")?,
            upstream_task.join().expect("upstream task")?,
            remotes_task.join().expect("remote task")?,
        ))
    });
    let (root, common_dir, git_dir, branch, commit, upstream, remotes) = facts?;
    Ok(Some(Inspection {
        checkout: ForgeCheckout {
            root,
            branch,
            linked: git_dir != common_dir,
            commit,
        },
        common_dir,
        upstream: if upstream.exit_code == 0 {
            parse_name(&upstream.stdout)
        } else {
            None
        },
        remotes: parse_remotes(&remotes.stdout),
    }))
}

/// Report whether `refs/heads/<branch>` exists.
pub fn has_branch(
    world: &dyn GitExecutionWorld,
    config: &GitConfig,
    policy: SandboxExecutionPolicy,
    repository_root: &str,
    branch: &str,
    signal: Cancellation,
) -> GitResult<bool> {
    let policy = SandboxExecutionPolicy {
        workspace_root: Some(repository_root.to_string()),
        ..policy
    };
    let git = git_in(world, config, policy, repository_root, signal);
    let reference = format!("refs/heads/{branch}");
    Ok(git
        .run(
            "show-ref",
            &["show-ref", "--verify", "--quiet", &reference],
            &[0, 1],
            &[],
        )?
        .exit_code
        == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> GitConfig {
        GitConfig {
            git_command: "git".into(),
            git_timeout_ms: 5_000,
            grace_ms: 100,
            max_output_bytes: 1024 * 1024,
        }
    }

    fn policy() -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode: SandboxMode::DangerFullAccess,
            workspace_root: None,
        }
    }

    fn temp_repo() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dsh-forge-git-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&root)
                .env("LC_ALL", "C")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "forge@example.invalid"]);
        git(&["config", "user.name", "Forge"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-m", "initial"]);
        root
    }

    #[test]
    fn first_line_matches_oracle() {
        assert_eq!(first_line("\n  fatal: nope  \nnext"), "fatal: nope");
        assert_eq!(first_line("\n\n"), "no diagnostic");
    }

    #[test]
    fn inspects_a_real_checkout_and_branch() {
        let root = temp_repo();
        let inspection = inspect_checkout(
            &DirectExecutionWorld,
            &config(),
            policy(),
            root.to_str().unwrap(),
            Cancellation::new(),
        )
        .unwrap()
        .expect("checkout");
        assert_eq!(inspection.checkout.branch.as_deref(), Some("main"));
        assert!(!inspection.checkout.linked);
        assert!(inspection.checkout.commit.is_some());
        assert!(
            has_branch(
                &DirectExecutionWorld,
                &config(),
                policy(),
                root.to_str().unwrap(),
                "main",
                Cancellation::new(),
            )
            .unwrap()
        );
        assert!(
            !has_branch(
                &DirectExecutionWorld,
                &config(),
                policy(),
                root.to_str().unwrap(),
                "missing",
                Cancellation::new(),
            )
            .unwrap()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn non_checkout_is_none() {
        let root = std::env::temp_dir().join(format!(
            "dsh-forge-noncheckout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        assert!(
            inspect_checkout(
                &DirectExecutionWorld,
                &config(),
                policy(),
                root.to_str().unwrap(),
                Cancellation::new(),
            )
            .unwrap()
            .is_none()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
