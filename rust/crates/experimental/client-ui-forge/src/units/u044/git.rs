//! Native Git execution and checkout inspection.
use super::{
    branch_name::LOCAL_REF_PREFIX,
    parse::{GitRemote, parse_name, parse_remotes, parse_top_level},
    types::{Config, ForgeCheckout},
};
use regex::Regex;
use std::{
    collections::HashMap,
    fmt::{Display, Formatter},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
const PREFIX: [&str; 5] = [
    "--no-optional-locks",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];
const SCRUB: [&str; 15] = [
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub checkout: ForgeCheckout,
    pub common_dir: String,
    pub upstream: Option<String>,
    pub remotes: Vec<GitRemote>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    Spawn(String),
    Timeout,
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
            Self::Spawn(m) | Self::InvalidOutput(m) => write!(f, "{m}"),
            Self::Timeout => write!(f, "git operation timed out"),
            Self::Failed {
                name,
                code,
                diagnostic,
            } => write!(f, "git {name} failed ({code}): {diagnostic}"),
            Self::OutputTooLarge { name } => write!(f, "git {name} output exceeds maxOutputBytes"),
        }
    }
}
impl std::error::Error for GitError {}
pub type GitResult<T> = Result<T, GitError>;
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no diagnostic")
        .into()
}
#[derive(Clone, Debug)]
pub struct NativeGit {
    pub directory: String,
    pub git_command: String,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}
impl NativeGit {
    pub fn new(directory: impl Into<String>, config: &Config) -> Self {
        Self {
            directory: directory.into(),
            git_command: config.git_command.clone(),
            timeout: Duration::from_millis(config.git_timeout_ms),
            max_output_bytes: config.max_output_bytes,
        }
    }
    pub fn with_output_limit(&self, bytes: usize) -> Self {
        Self {
            max_output_bytes: bytes,
            ..self.clone()
        }
    }
    pub fn run(
        &self,
        name: &str,
        args: &[&str],
        allowed: &[i32],
        overrides: &HashMap<String, String>,
    ) -> GitResult<GitOutput> {
        let mut c = Command::new(&self.git_command);
        c.args(PREFIX).args(args).current_dir(&self.directory);
        for k in SCRUB {
            c.env_remove(k);
        }
        c.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_COUNT", overrides.len().to_string());
        for (i, (k, v)) in overrides.iter().enumerate() {
            c.env(format!("GIT_CONFIG_KEY_{i}"), k)
                .env(format!("GIT_CONFIG_VALUE_{i}"), v);
        }
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = c
            .spawn()
            .map_err(|e| GitError::Spawn(format!("git {name} cannot start: {e}")))?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() >= self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait_with_output();
                    return Err(GitError::Timeout);
                }
                Ok(None) => sleep(Duration::from_millis(5)),
                Err(e) => return Err(GitError::Spawn(format!("git {name} cannot be waited: {e}"))),
            }
        }
        let out = child
            .wait_with_output()
            .map_err(|e| GitError::Spawn(format!("git {name} output cannot be read: {e}")))?;
        let code = out.status.code().unwrap_or(-1);
        if out.stdout.len() > self.max_output_bytes || out.stderr.len() > self.max_output_bytes {
            return Err(GitError::OutputTooLarge { name: name.into() });
        }
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !allowed.contains(&code) {
            return Err(GitError::Failed {
                name: name.into(),
                code: out
                    .status
                    .code()
                    .map_or_else(|| "signal".into(), |c| c.to_string()),
                diagnostic: first_line(&stderr),
            });
        }
        Ok(GitOutput {
            stdout,
            stderr,
            exit_code: code,
        })
    }
    pub fn ok(&self, name: &str, args: &[&str]) -> GitResult<GitOutput> {
        self.run(name, args, &[0], &HashMap::new())
    }
}
fn canonical(path: &str, cwd: &str) -> String {
    let p = std::path::PathBuf::from(path);
    let a = if p.is_absolute() {
        p
    } else {
        std::path::Path::new(cwd).join(p)
    };
    std::fs::canonicalize(&a)
        .unwrap_or(a)
        .to_string_lossy()
        .into_owned()
}
fn current_branch(g: &NativeGit) -> GitResult<Option<String>> {
    let h = g.run(
        "symbolic-ref",
        &["symbolic-ref", "--quiet", "HEAD"],
        &[0, 1],
        &HashMap::new(),
    )?;
    Ok(if h.exit_code == 0 {
        parse_name(&h.stdout).and_then(|r| r.strip_prefix(LOCAL_REF_PREFIX).map(str::to_string))
    } else {
        None
    })
}
fn head_commit(g: &NativeGit) -> GitResult<Option<String>> {
    let h = g.run(
        "head",
        &["rev-parse", "--short", "HEAD"],
        &[0, 128],
        &HashMap::new(),
    )?;
    Ok(if h.exit_code == 0 {
        parse_name(&h.stdout)
    } else {
        None
    })
}
/// Inspect the checkout containing `directory`; `Ok(None)` means it is not inside a work tree.
pub fn inspect_checkout(config: &Config, directory: &str) -> GitResult<Option<Inspection>> {
    let git = NativeGit::new(directory, config);
    let top = git.run(
        "rev-parse",
        &["rev-parse", "--show-toplevel"],
        &[0, 128],
        &HashMap::new(),
    )?;
    if top.exit_code != 0 {
        let re = Regex::new(r"(?i)not a git repository|must be run in a work tree").unwrap();
        if re.is_match(&top.stderr) {
            return Ok(None);
        }
        return Err(GitError::Failed {
            name: "rev-parse".into(),
            code: "128".into(),
            diagnostic: first_line(&top.stderr),
        });
    }
    let top =
        parse_top_level(&top.stdout).map_err(|e: &str| GitError::InvalidOutput(e.to_string()))?;
    let root = canonical(&top, directory);
    let common_raw = git.ok(
        "common-dir",
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let git_raw = git.ok(
        "git-dir",
        &["rev-parse", "--path-format=absolute", "--git-dir"],
    )?;
    let common_dir = canonical(
        &parse_top_level(&common_raw.stdout)
            .map_err(|e: &str| GitError::InvalidOutput(e.to_string()))?,
        directory,
    );
    let git_dir = canonical(
        &parse_top_level(&git_raw.stdout)
            .map_err(|e: &str| GitError::InvalidOutput(e.to_string()))?,
        directory,
    );
    let branch = current_branch(&git)?;
    let commit = head_commit(&git)?;
    let up = git.run(
        "upstream",
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
        &[0, 128],
        &HashMap::new(),
    )?;
    let upstream = if up.exit_code == 0 {
        parse_name(&up.stdout)
    } else {
        None
    };
    let remotes = parse_remotes(&git.ok("remote", &["remote", "-v"])?.stdout);
    Ok(Some(Inspection {
        checkout: ForgeCheckout {
            root,
            branch,
            linked: git_dir != common_dir,
            commit,
        },
        common_dir,
        upstream,
        remotes,
    }))
}
/// Whether `refs/heads/<branch>` exists.
pub fn has_branch(config: &Config, root: &str, branch: &str) -> GitResult<bool> {
    let git = NativeGit::new(root, config);
    let r = format!("refs/heads/{branch}");
    Ok(git
        .run(
            "show-ref",
            &["show-ref", "--verify", "--quiet", &r],
            &[0, 1],
            &HashMap::new(),
        )?
        .exit_code
        == 0)
}
