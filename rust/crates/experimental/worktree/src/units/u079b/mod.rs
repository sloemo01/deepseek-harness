//! Native Git worktree creation, entry validation, restoration and cleanup primitives.
//!
//! Ported from `packages/experimental/worktree`. The session-projection and
//! sandbox-provider integrations are host composition concerns; this unit owns the
//! exact Git command behavior, path/name validation, output bounds, timeout error
//! codes, filter suppression, remote-fetch rules, and retained-artifact semantics.

use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    thiserror, tokio,
    uuid::Uuid,
};

pub const REMOTE_REFS: &str = "refs/remotes/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorktreeErrorCode {
    WorktreeInvalidArgument,
    WorktreeAlreadyExists,
    WorktreeLocked,
    WorktreeNotFound,
    WorktreeNotEntered,
    WorktreeCommandFailed,
    WorktreeOutputTooLarge,
    WorktreeTimeout,
    WorktreeUnavailable,
}

impl WorktreeErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorktreeInvalidArgument => "WORKTREE_INVALID_ARGUMENT",
            Self::WorktreeAlreadyExists => "WORKTREE_ALREADY_EXISTS",
            Self::WorktreeLocked => "WORKTREE_LOCKED",
            Self::WorktreeNotFound => "WORKTREE_NOT_FOUND",
            Self::WorktreeNotEntered => "WORKTREE_NOT_ENTERED",
            Self::WorktreeCommandFailed => "WORKTREE_COMMAND_FAILED",
            Self::WorktreeOutputTooLarge => "WORKTREE_OUTPUT_TOO_LARGE",
            Self::WorktreeTimeout => "WORKTREE_TIMEOUT",
            Self::WorktreeUnavailable => "WORKTREE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct WorktreeError {
    pub message: String,
    pub code: WorktreeErrorCode,
}

impl WorktreeError {
    pub fn new(message: impl Into<String>, code: WorktreeErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
    fn invalid(message: impl Into<String>) -> Self {
        Self::new(message, WorktreeErrorCode::WorktreeInvalidArgument)
    }
}

pub type WorktreeResult<T> = Result<T, WorktreeError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateWorktreeRequest {
    pub name: Option<String>,
    pub from: Option<String>,
    pub fetch: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedWorktree {
    pub path: String,
    pub branch: String,
    pub base_commit: String,
    pub repository_root: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnterWorktreeRequest {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnteredWorktree {
    pub path: String,
    pub branch: Option<String>,
    pub repository_root: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreateWorktreePhase {
    Fetch,
    Prepare,
    Checkout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreWorktreeRequest {
    pub path: String,
    pub branch: String,
    pub base_commit: String,
    pub repository_root: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoredWorktree {
    pub path: String,
    pub branch_recreated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCreation {
    pub worktree: CreatedWorktree,
    pub owned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCleanup {
    pub revision: u64,
    pub status: WorktreeCleanupStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorktreeCleanupStatus {
    Scheduled,
    Retained,
    Removed,
    Failed,
}

/// Worktree location, generated names, executables and subprocess resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeConfig {
    pub retain_on_archive: bool,
    pub directory: String,
    pub name_prefix: String,
    pub git_command: String,
    pub timeout_ms: u64,
    pub grace_ms: u64,
    pub max_output_bytes: usize,
}

impl Default for WorktreeConfig {
    fn default() -> Self {
        Self {
            retain_on_archive: false,
            directory: ".agents/worktrees".into(),
            name_prefix: "dsh-".into(),
            git_command: "git".into(),
            timeout_ms: 300_000,
            grace_ms: 3_000,
            max_output_bytes: 65_536,
        }
    }
}

impl WorktreeConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !relative_path(&self.directory) {
            return Err(
                "worktree: directory must be a relative directory without dot segments".into(),
            );
        }
        if !relative_path(&format!("{}name", self.name_prefix)) || self.name_prefix.starts_with('-')
        {
            return Err("worktree: namePrefix must produce a relative branch name".into());
        }
        if self.git_command.trim().is_empty() {
            return Err("worktree: gitCommand must not be empty".into());
        }
        for (key, value) in [
            ("timeoutMs", self.timeout_ms),
            ("graceMs", self.grace_ms),
            ("maxOutputBytes", self.max_output_bytes as u64),
        ] {
            if value == 0 || value > 2_147_483_647 {
                return Err(format!(
                    "worktree: {key} must be a positive integer no greater than 2147483647"
                ));
            }
        }
        Ok(())
    }
}

/// Reject path traversal independently of Git's branch-name grammar.
pub fn relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && !value.contains(':')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Generate a branch and checkout name: prefix + first eight hexadecimal digits of
/// the first UUID in the session id + four random hexadecimal digits. Without a UUID
/// the whole session-derived section is random, exactly as in the TypeScript oracle.
pub fn generated_worktree_name(prefix: &str, session_id: &str) -> String {
    let random = Uuid::new_v4().simple().to_string();
    match first_uuid(session_id) {
        Some(uuid) => format!("{}{}-{}", prefix, &uuid[..8].to_lowercase(), &random[..4]),
        None => format!("{}{}", prefix, &random[..8]),
    }
}

fn first_uuid(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    'outer: for start in 0..bytes.len() {
        if start + 36 > bytes.len() {
            break;
        }
        let candidate = &value[start..start + 36];
        for (index, ch) in candidate.char_indices() {
            let valid = match index {
                8 | 13 | 18 | 23 => ch == '-',
                _ => ch.is_ascii_hexdigit(),
            };
            if !valid {
                continue 'outer;
            }
        }
        return Some(candidate.to_owned());
    }
    None
}

#[derive(Clone, Debug)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Native process runner with the worktree service's bounded-output and timeout errors.
pub struct ProcessRunner {
    pub timeout: Duration,
    pub grace: Duration,
    pub max_output_bytes: usize,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(300_000),
            grace: Duration::from_millis(3_000),
            max_output_bytes: 65_536,
        }
    }
}

impl ProcessRunner {
    /// Run argv without a shell. Git selector environment is cleared and prompts,
    /// LFS smudging and lazy fetches are disabled before command-local overrides.
    pub async fn run(
        &self,
        cwd: &Path,
        argv: &[String],
        allowed_exit_codes: &[i32],
        env: &HashMap<String, String>,
    ) -> WorktreeResult<CommandOutput> {
        let mut command = tokio::process::Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in [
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
        ] {
            command.env_remove(key);
        }
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .env("GIT_NO_LAZY_FETCH", "1");
        for (key, value) in env {
            command.env(key, value);
        }
        let child = command.spawn().map_err(|e| {
            WorktreeError::new(
                format!("worktree command failed (spawn): {e}"),
                WorktreeErrorCode::WorktreeCommandFailed,
            )
        })?;
        let output = match tokio::time::timeout(self.timeout, child.wait_with_output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => {
                return Err(WorktreeError::new(
                    format!("worktree command failed (wait): {e}"),
                    WorktreeErrorCode::WorktreeCommandFailed,
                ));
            }
            Err(_) => {
                return Err(WorktreeError::new(
                    format!(
                        "worktree command exceeded {}ms; inspect the repository before retrying",
                        self.timeout.as_millis()
                    ),
                    WorktreeErrorCode::WorktreeTimeout,
                ));
            }
        };
        let stderr = bounded_text(&output.stderr, self.max_output_bytes)?;
        let stdout = bounded_text(&output.stdout, self.max_output_bytes)?;
        let exit_code = output.status.code().unwrap_or(-1);
        if !allowed_exit_codes.contains(&exit_code) {
            return Err(WorktreeError::new(
                format!("worktree command failed ({exit_code}): {}", stderr.trim()),
                WorktreeErrorCode::WorktreeCommandFailed,
            ));
        }
        Ok(CommandOutput {
            stdout,
            stderr,
            exit_code,
        })
    }
}

fn bounded_text(bytes: &[u8], max: usize) -> WorktreeResult<String> {
    if bytes.len() > max {
        return Err(WorktreeError::new(
            "worktree command output exceeds maxOutputBytes",
            WorktreeErrorCode::WorktreeOutputTooLarge,
        ));
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// Git-backed service implementation. It deliberately takes explicit working
/// directories rather than Agent objects; session admission is wired by the host.
pub struct WorktreeService {
    pub config: WorktreeConfig,
    runner: ProcessRunner,
}

impl WorktreeService {
    pub fn new(config: WorktreeConfig) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            runner: ProcessRunner {
                timeout: Duration::from_millis(config.timeout_ms),
                grace: Duration::from_millis(config.grace_ms),
                max_output_bytes: config.max_output_bytes,
            },
            config,
        })
    }

    fn git_argv(&self, args: &[&str]) -> Vec<String> {
        let mut out = vec![
            self.config.git_command.clone(),
            "-c".into(),
            "core.hooksPath=/dev/null".into(),
            "-c".into(),
            "core.fsmonitor=false".into(),
        ];
        out.extend(args.iter().map(|s| (*s).to_owned()));
        out
    }

    async fn git(
        &self,
        directory: &Path,
        args: &[&str],
        allowed: &[i32],
        env: HashMap<String, String>,
    ) -> WorktreeResult<CommandOutput> {
        self.runner
            .run(
                directory,
                &self.git_argv(args),
                if allowed.is_empty() { &[0] } else { allowed },
                &env,
            )
            .await
    }

    pub async fn create(
        &self,
        cwd: &Path,
        session_id: &str,
        request: CreateWorktreeRequest,
        mut on_phase: impl FnMut(CreateWorktreePhase),
    ) -> WorktreeResult<CreatedWorktree> {
        let branch = request
            .name
            .unwrap_or_else(|| generated_worktree_name(&self.config.name_prefix, session_id));
        if !relative_path(&branch) || branch.starts_with('-') {
            return Err(WorktreeError::invalid(
                "worktree name must be a relative Git branch name",
            ));
        }
        let revision = request.from.unwrap_or_else(|| "HEAD".into());
        if revision.is_empty() {
            return Err(WorktreeError::invalid(
                "worktree from must name a local commit, branch, or tag",
            ));
        }
        let fetch = request.fetch == Some(true);
        if fetch && !revision.starts_with(REMOTE_REFS) {
            return Err(WorktreeError::invalid(
                "worktree fetch needs from to name a remote-tracking branch under refs/remotes/",
            ));
        }
        on_phase(if fetch {
            CreateWorktreePhase::Fetch
        } else {
            CreateWorktreePhase::Prepare
        });
        assert_branch_name(self, cwd, &branch, "worktree name").await?;
        let root_output = self
            .git(cwd, &["rev-parse", "--show-toplevel"], &[], HashMap::new())
            .await?;
        let repository_root =
            canonicalize(Path::new(root_output.stdout.trim_end_matches(['\r', '\n'])))?;
        if fetch {
            self.fetch_remote_branch(&repository_root, &revision)
                .await?;
            on_phase(CreateWorktreePhase::Prepare);
        }
        let spec = format!("{revision}^{{commit}}");
        let base = self
            .git(
                &repository_root,
                &["rev-parse", "--verify", "--end-of-options", &spec],
                &[],
                HashMap::new(),
            )
            .await?;
        let base_commit = base.stdout.trim().to_owned();
        let existing_ref = format!("refs/heads/{branch}");
        let existing = self
            .git(
                &repository_root,
                &["show-ref", "--verify", "--quiet", &existing_ref],
                &[0, 1],
                HashMap::new(),
            )
            .await?;
        if existing.exit_code == 0 {
            return Err(WorktreeError::new(
                format!("worktree branch already exists: {branch}"),
                WorktreeErrorCode::WorktreeAlreadyExists,
            ));
        }
        let pool = repository_root.join(&self.config.directory);
        let path = pool.join(&branch);
        if path.exists() {
            return Err(WorktreeError::new(
                format!("worktree path already exists: {}", path.display()),
                WorktreeErrorCode::WorktreeAlreadyExists,
            ));
        }
        let path_text = path.to_string_lossy().into_owned();
        let result = async {
            prepare_directory(&pool, &path)?;
            self.git(
                &repository_root,
                &[
                    "--work-tree",
                    &repository_root.to_string_lossy(),
                    "worktree",
                    "add",
                    "--no-checkout",
                    "-b",
                    &branch,
                    "--",
                    &path_text,
                    &base_commit,
                ],
                &[],
                HashMap::new(),
            )
            .await?;
            let overrides = self.filter_overrides(&path).await?;
            on_phase(CreateWorktreePhase::Checkout);
            self.git(
                &path,
                &[
                    "--work-tree",
                    &path_text,
                    "reset",
                    "--hard",
                    "--no-recurse-submodules",
                    &base_commit,
                ],
                &[],
                overrides,
            )
            .await?;
            Ok::<_, WorktreeError>(())
        }
        .await;
        if let Err(error) = result {
            return Err(WorktreeError::new(
                format!(
                    "Could not finish worktree {branch} at {path_text}. Any created checkout and branch are retained. {}",
                    error.message
                ),
                error.code,
            ));
        }
        Ok(CreatedWorktree {
            path: canonicalize(&path)?.to_string_lossy().into_owned(),
            branch,
            base_commit,
            repository_root: repository_root.to_string_lossy().into_owned(),
        })
    }

    pub async fn enter(
        &self,
        cwd: &Path,
        request: EnterWorktreeRequest,
    ) -> WorktreeResult<EnteredWorktree> {
        if !relative_path(&request.name) {
            return Err(WorktreeError::invalid(
                "worktree name must be a relative path inside the worktree pool",
            ));
        }
        let root_output = self
            .git(cwd, &["rev-parse", "--show-toplevel"], &[], HashMap::new())
            .await?;
        let repository_root =
            canonicalize(Path::new(root_output.stdout.trim_end_matches(['\r', '\n'])))?;
        let pool = repository_root.join(&self.config.directory);
        let target = canonicalize(&pool.join(&request.name))?;
        if !target.starts_with(&pool) {
            return Err(WorktreeError::invalid(
                "worktree name must be a relative path inside the worktree pool",
            ));
        }
        let fields = self.registration(&repository_root, &target).await?;
        let Some(fields) = fields else {
            return Err(WorktreeError::new(
                format!(
                    "cannot enter worktree {:?}: {} holds no registered worktree of that name",
                    request.name,
                    pool.display()
                ),
                WorktreeErrorCode::WorktreeNotFound,
            ));
        };
        let branch = fields
            .iter()
            .find_map(|field| field.strip_prefix("branch refs/heads/").map(str::to_owned));
        Ok(EnteredWorktree {
            path: target.to_string_lossy().into_owned(),
            branch,
            repository_root: repository_root.to_string_lossy().into_owned(),
        })
    }

    pub async fn restore(
        &self,
        request: RestoreWorktreeRequest,
        mut on_phase: impl FnMut(CreateWorktreePhase),
    ) -> WorktreeResult<RestoredWorktree> {
        on_phase(CreateWorktreePhase::Prepare);
        let path = PathBuf::from(&request.path);
        if path.exists() {
            return Err(WorktreeError::new(
                format!("worktree path already exists: {}", request.path),
                WorktreeErrorCode::WorktreeAlreadyExists,
            ));
        }
        if !relative_path(&request.branch) || request.branch.starts_with('-') {
            return Err(WorktreeError::invalid(
                "worktree branch must be a relative Git branch name",
            ));
        }
        if !(request.base_commit.len() == 40 || request.base_commit.len() == 64)
            || !request.base_commit.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(WorktreeError::invalid(
                "worktree baseCommit must be a full commit object name",
            ));
        }
        let root = canonicalize(Path::new(&request.repository_root))?;
        let pool = canonicalize(&root.join(&self.config.directory))
            .unwrap_or_else(|_| root.join(&self.config.directory));
        if !path.is_absolute() || !path.starts_with(&pool) {
            return Err(WorktreeError::invalid(
                "worktree restoration must use a canonical directory inside the configured pool of the source checkout root",
            ));
        }
        assert_branch_name(self, &root, &request.branch, "worktree branch").await?;
        let spec = format!("{}^{{commit}}", request.base_commit);
        self.git(
            &root,
            &["rev-parse", "--verify", "--end-of-options", &spec],
            &[],
            HashMap::new(),
        )
        .await?;
        if let Some(fields) = self.registration(&root, &path).await? {
            if fields
                .iter()
                .any(|field| field == "locked" || field.starts_with("locked "))
            {
                return Err(WorktreeError::new(
                    format!("worktree is locked: {}", request.path),
                    WorktreeErrorCode::WorktreeLocked,
                ));
            }
            self.git(
                &root,
                &["worktree", "remove", "--", &request.path],
                &[],
                HashMap::new(),
            )
            .await?;
        }
        let branch_ref = format!("refs/heads/{}", request.branch);
        let existing = self
            .git(
                &root,
                &["show-ref", "--verify", "--quiet", &branch_ref],
                &[0, 1],
                HashMap::new(),
            )
            .await?;
        let branch_recreated = existing.exit_code != 0;
        let result = async {
            prepare_directory(&pool, &path)?;
            if branch_recreated {
                self.git(
                    &root,
                    &[
                        "--work-tree",
                        &root.to_string_lossy(),
                        "worktree",
                        "add",
                        "--no-checkout",
                        "-b",
                        &request.branch,
                        "--",
                        &request.path,
                        &request.base_commit,
                    ],
                    &[],
                    HashMap::new(),
                )
                .await?;
            } else {
                self.git(
                    &root,
                    &[
                        "--work-tree",
                        &root.to_string_lossy(),
                        "worktree",
                        "add",
                        "--no-checkout",
                        "--",
                        &request.path,
                        &request.branch,
                    ],
                    &[],
                    HashMap::new(),
                )
                .await?;
            }
            let overrides = self.filter_overrides(&path).await?;
            on_phase(CreateWorktreePhase::Checkout);
            self.git(
                &path,
                &[
                    "--work-tree",
                    &request.path,
                    "reset",
                    "--hard",
                    "--no-recurse-submodules",
                    "HEAD",
                ],
                &[],
                overrides,
            )
            .await?;
            Ok::<_, WorktreeError>(())
        }
        .await;
        if let Err(error) = result {
            return Err(WorktreeError::new(
                format!(
                    "Could not restore worktree {} at {}. Any created checkout and branch are retained. {}",
                    request.branch, request.path, error.message
                ),
                error.code,
            ));
        }
        Ok(RestoredWorktree {
            path: request.path,
            branch_recreated,
        })
    }

    /// Fetch one remote branch into its remote-tracking branch, without tags,
    /// submodules, FETCH_HEAD, or automatic maintenance.
    pub async fn fetch_remote_branch(
        &self,
        repository_root: &Path,
        reference: &str,
    ) -> WorktreeResult<()> {
        let rest = reference.strip_prefix(REMOTE_REFS).unwrap_or("");
        let listed = self
            .git(repository_root, &["remote"], &[], HashMap::new())
            .await?;
        let mut remotes: Vec<&str> = listed
            .stdout
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        remotes.sort_by_key(|b| std::cmp::Reverse(b.len()));
        let remote = remotes.into_iter().find(|name| rest.starts_with(&format!("{name}/")))
            .ok_or_else(|| WorktreeError::invalid(format!("worktree from is not a remote-tracking branch of a configured remote: {reference}")))?;
        let branch = &rest[remote.len() + 1..];
        if !relative_path(branch) {
            return Err(WorktreeError::invalid(format!(
                "worktree from is not a remote-tracking branch of a configured remote: {reference}"
            )));
        }
        let refspec = format!("+refs/heads/{branch}:{reference}");
        self.git(
            repository_root,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                "--end-of-options",
                remote,
                &refspec,
            ],
            &[],
            HashMap::new(),
        )
        .await?;
        Ok(())
    }

    /// Read the NUL-terminated `git worktree list --porcelain -z` registration for a target.
    pub async fn registration(
        &self,
        repository_root: &Path,
        target: &Path,
    ) -> WorktreeResult<Option<Vec<String>>> {
        let output = self
            .git(
                repository_root,
                &["worktree", "list", "--porcelain", "-z"],
                &[],
                HashMap::new(),
            )
            .await?;
        let target_text = target.to_string_lossy();
        for record in output.stdout.split('\0') {
            if record.starts_with(&format!("worktree {target_text}"))
                || record.contains(&format!("\nworktree {target_text}"))
            {
                return Ok(Some(record.split('\n').map(str::to_owned).collect()));
            }
        }
        // Porcelain records are separated by blank lines but fields themselves are NUL-terminated.
        let fields: Vec<&str> = output
            .stdout
            .split('\0')
            .filter(|field| !field.is_empty())
            .collect();
        let mut current: Vec<&str> = Vec::new();
        for field in fields {
            if field.starts_with("worktree ") && !current.is_empty() {
                if current
                    .iter()
                    .any(|f| *f == format!("worktree {target_text}"))
                {
                    return Ok(Some(current.iter().map(|s| s.to_string()).collect()));
                }
                current.clear();
            }
            current.push(field);
        }
        if current
            .iter()
            .any(|f| *f == format!("worktree {target_text}"))
        {
            return Ok(Some(current.iter().map(|s| s.to_string()).collect()));
        }
        Ok(None)
    }

    /// Environment overriding every configured clean/smudge/process filter without changing Git config.
    pub async fn filter_overrides(&self, path: &Path) -> WorktreeResult<HashMap<String, String>> {
        let configured = self
            .git(
                path,
                &[
                    "config",
                    "--null",
                    "--name-only",
                    "--get-regexp",
                    "^filter\\.",
                ],
                &[0, 1],
                HashMap::new(),
            )
            .await?;
        let mut drivers = std::collections::BTreeSet::new();
        for key in configured.stdout.split('\0') {
            if let Some(separator) = key.rfind('.') {
                if separator > "filter.".len()
                    && ["clean", "smudge", "process", "required"]
                        .iter()
                        .any(|attribute| *attribute == &key[separator + 1..])
                {
                    drivers.insert(key["filter.".len()..separator].to_owned());
                }
            }
        }
        let mut env = HashMap::from([(
            "GIT_CONFIG_COUNT".to_owned(),
            (drivers.len() * 4).to_string(),
        )]);
        let mut index = 0;
        for driver in drivers {
            for attribute in ["clean", "smudge", "process", "required"] {
                env.insert(
                    format!("GIT_CONFIG_KEY_{index}"),
                    format!("filter.{driver}.{attribute}"),
                );
                env.insert(
                    format!("GIT_CONFIG_VALUE_{index}"),
                    if attribute == "required" {
                        "false".into()
                    } else {
                        String::new()
                    },
                );
                index += 1;
            }
        }
        Ok(env)
    }
}

async fn assert_branch_name(
    service: &WorktreeService,
    directory: &Path,
    branch: &str,
    field: &str,
) -> WorktreeResult<()> {
    let reference = format!("refs/heads/{branch}");
    let checked = service
        .git(
            directory,
            &["check-ref-format", &reference],
            &[0, 1],
            HashMap::new(),
        )
        .await?;
    if checked.exit_code != 0 {
        return Err(WorktreeError::invalid(format!(
            "{field} must be a valid Git branch name"
        )));
    }
    Ok(())
}

/// Allocate the checkout directory exclusively inside the pool, creating a
/// self-ignoring pool when it is new. This is the native equivalent of PREPARE_DIRECTORY.
pub fn prepare_directory(pool: &Path, destination: &Path) -> WorktreeResult<()> {
    if let Some(parent) = pool.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    let created = match std::fs::create_dir(pool) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && pool.is_dir() => false,
        Err(e) => return Err(io_error(e)),
    };
    if created {
        std::fs::write(pool.join(".gitignore"), "*\n").map_err(io_error)?;
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    std::fs::create_dir(destination).map_err(io_error)?;
    Ok(())
}

fn io_error(error: std::io::Error) -> WorktreeError {
    WorktreeError::new(
        format!("worktree command failed (filesystem): {error}"),
        WorktreeErrorCode::WorktreeCommandFailed,
    )
}

fn canonicalize(path: &Path) -> WorktreeResult<PathBuf> {
    std::fs::canonicalize(path).map_err(io_error)
}

/// Remove a checkout registration and directory through Git. `force` matches the
/// archive reclamation path only after cleanliness inspection has succeeded.
pub async fn remove_checkout(
    repository_root: &Path,
    path: &Path,
    force: bool,
) -> WorktreeResult<()> {
    let service =
        WorktreeService::new(WorktreeConfig::default()).map_err(|m| WorktreeError::invalid(m))?;
    let target = path.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.extend(["--", &target]);
    service
        .git(repository_root, &args, &[], HashMap::new())
        .await?;
    Ok(())
}

pub fn is_within(path: &Path, root: &Path) -> bool {
    let canonical_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    canonical_path.starts_with(canonical_root)
}

pub fn path_is_relative_inside_pool(path: &Path) -> bool {
    path.components()
        .all(|component| matches!(component, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_rejects_traversal() {
        assert!(relative_path("abc/def"));
        assert!(!relative_path("../x"));
        assert!(!relative_path("a/../x"));
        assert!(!relative_path("a\\x"));
    }

    #[test]
    fn generated_name_uses_session_uuid_prefix() {
        let name =
            generated_worktree_name("dsh-", "session-123e4567-e89b-42d3-a456-426614174000-x");
        assert!(name.starts_with("dsh-123e4567-"), "{name}");
        assert_eq!(name.len(), "dsh-123e4567-".len() + 4);
    }
}
