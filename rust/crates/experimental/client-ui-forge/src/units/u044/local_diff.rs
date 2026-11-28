//! Local checkout diffs, fork points, commit listings, and bounded file reads.
use super::{
    branch_name::branch_label,
    commit_range::{RangeStart, range_start},
    diff::{
        ParsedDiffFile, decode_text, oversized_untracked_file, parse_diff, parse_numstat,
        untracked_file,
    },
    git::{GitError, GitOutput, Inspection, NativeGit},
    layers::{ATTRIBUTES_PATH, FileLayers},
    parse::{BASE_REF_PREFIXES, parse_base_branches, parse_name, remote_order},
    types::*,
};
use regex::Regex;
use std::{
    collections::HashMap,
    fmt::{Display, Formatter},
    fs,
    path::{Component, Path},
};
const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%aI%x00%s%x1e";
const DIFF: [&str; 11] = [
    "-c",
    "core.quotePath=false",
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--submodule=short",
    "--ignore-submodules=dirty",
    "--no-color",
    "-M",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkPoint {
    pub commit: String,
    pub label: String,
    pub worktree: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffError {
    Git(GitError),
    Io(String),
    TooLarge(String),
    FilterConfig(String),
    NoForkPoint,
    BaseMissing(String),
    CommitsMissing(String),
    CommitsNotLinear(String),
    OutsideCheckout(String),
    Binary(String),
}
impl Display for DiffError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Git(e) => write!(f, "{e}"),
            Self::Io(m)
            | Self::TooLarge(m)
            | Self::FilterConfig(m)
            | Self::BaseMissing(m)
            | Self::CommitsMissing(m)
            | Self::CommitsNotLinear(m) => write!(f, "{m}"),
            Self::NoForkPoint => write!(
                f,
                "The checkout has no fork point to compare its branch with"
            ),
            Self::OutsideCheckout(p) => {
                write!(f, "forge-panel: {p:?} is not a path inside the checkout")
            }
            Self::Binary(p) => write!(f, "forge-panel: {p} is binary"),
        }
    }
}
impl std::error::Error for DiffError {}
impl From<GitError> for DiffError {
    fn from(v: GitError) -> Self {
        Self::Git(v)
    }
}
pub type DiffResult<T> = Result<T, DiffError>;
fn commit_valid(v: &str) -> bool {
    Regex::new(r"^(?:[0-9a-f]{40}|[0-9a-f]{64})$")
        .unwrap()
        .is_match(v)
}
fn diff_filter_overrides(git: &NativeGit) -> DiffResult<HashMap<String, String>> {
    let out = git
        .run(
            "filters",
            &[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                "^filter\\.",
            ],
            &[0, 1],
            &HashMap::new(),
        )
        .map_err(|e| {
            DiffError::FilterConfig(format!(
                "Cannot read complete Git filter configuration; comparison was not run: {e}"
            ))
        })?;
    let mut o = HashMap::new();
    for key in out.stdout.split('\0') {
        if !(key.ends_with(".clean") || key.ends_with(".process")) {
            continue;
        }
        if let Some((d, _)) = key.rsplit_once('.') {
            o.insert(format!("{d}.clean"), String::new());
            o.insert(format!("{d}.process"), String::new());
            o.insert(format!("{d}.required"), "false".into());
        }
    }
    Ok(o)
}
fn run_diff(
    git: &NativeGit,
    range: &[&str],
    overrides: &HashMap<String, String>,
) -> DiffResult<GitOutput> {
    let mut a = DIFF.to_vec();
    a.extend(range.iter().copied());
    a.push("--");
    git.run("diff", &a, &[0], overrides).map_err(|e| match e {
        GitError::OutputTooLarge { name } => {
            DiffError::TooLarge(format!("git {name} output exceeds maxDiffBytes"))
        }
        x => DiffError::Git(x),
    })
}
/// Automatic fork point: created worktree base, else merge base with the first recognized remote HEAD.
pub fn fork_point(
    git: &NativeGit,
    inspection: &Inspection,
    created: Option<&ForgeSessionWorktree>,
) -> DiffResult<Option<ForkPoint>> {
    if let Some(c) = created.filter(|c| c.path == inspection.checkout.root) {
        let label = c
            .from
            .as_deref()
            .map(branch_label)
            .unwrap_or(&c.base_commit[..c.base_commit.len().min(7)])
            .to_string();
        return Ok(Some(ForkPoint {
            commit: c.base_commit.clone(),
            label,
            worktree: true,
        }));
    }
    for remote in remote_order(inspection.upstream.as_deref(), &inspection.remotes) {
        let r = format!("refs/remotes/{}/HEAD", remote.name);
        let h = git.run(
            "remote-head",
            &["symbolic-ref", "--quiet", "--short", &r],
            &[0, 1, 128],
            &HashMap::new(),
        )?;
        let Some(base) = (h.exit_code == 0).then(|| parse_name(&h.stdout)).flatten() else {
            continue;
        };
        let m = git.run(
            "merge-base",
            &["merge-base", "HEAD", &base],
            &[0, 1, 128],
            &HashMap::new(),
        )?;
        let commit = if m.exit_code == 0 {
            parse_name(&m.stdout)
        } else {
            None
        };
        return Ok(commit.map(|commit| ForkPoint {
            commit,
            label: base,
            worktree: false,
        }));
    }
    Ok(None)
}
/// Merge-base fork point for a chosen full branch ref.
pub fn chosen_fork_point(git: &NativeGit, reference: &str) -> DiffResult<Option<ForkPoint>> {
    let Some(prefix) = BASE_REF_PREFIXES
        .into_iter()
        .find(|p| reference.starts_with(p) && reference.len() > p.len())
    else {
        return Err(DiffError::BaseMissing(format!(
            "forge-panel: {reference:?} is not a branch ref"
        )));
    };
    let name = &reference[prefix.len()..];
    let present = git.run(
        "show-ref",
        &["show-ref", "--verify", "--quiet", reference],
        &[0, 1],
        &HashMap::new(),
    )?;
    if present.exit_code != 0 {
        return Err(DiffError::BaseMissing(format!(
            "The base branch {name} does not exist"
        )));
    }
    let m = git.run(
        "merge-base",
        &["merge-base", "HEAD", reference],
        &[0, 1, 128],
        &HashMap::new(),
    )?;
    let commit = if m.exit_code == 0 {
        parse_name(&m.stdout)
    } else {
        None
    };
    Ok(commit.map(|commit| ForkPoint {
        commit,
        label: name.into(),
        worktree: false,
    }))
}
/// Automatic, remote, and local base branches in Git's recency ordering.
pub fn base_branches(
    git: &NativeGit,
    inspection: &Inspection,
    created: Option<&ForgeSessionWorktree>,
    query: &str,
    limit: usize,
) -> DiffResult<ForgeBaseBranches> {
    let fork = fork_point(git, inspection, created)?;
    let refs = git.ok(
        "base-branches",
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%00%(symref)",
            BASE_REF_PREFIXES[0],
            BASE_REF_PREFIXES[1],
        ],
    )?;
    let (remote, local) = parse_base_branches(
        &refs.stdout,
        inspection.checkout.branch.as_deref(),
        query,
        limit,
    );
    Ok(ForgeBaseBranches {
        automatic: fork.map(|f| ForgeAutomaticBase {
            name: f.label,
            worktree: f.worktree,
        }),
        remote,
        local,
    })
}
fn read_file(root: &str, path: &str, max: usize) -> DiffResult<Vec<u8>> {
    if !inside_checkout(path) {
        return Err(DiffError::OutsideCheckout(path.into()));
    }
    let b =
        fs::read(Path::new(root).join(path)).map_err(|e| DiffError::Io(format!("{path}: {e}")))?;
    if b.len() > max {
        return Err(DiffError::TooLarge(format!("{path} exceeds maxDiffBytes")));
    }
    Ok(b)
}
fn empty_tree(git: &NativeGit) -> DiffResult<String> {
    Ok(git
        .ok("empty-tree", &["hash-object", "-t", "tree", "--stdin"])?
        .stdout
        .trim()
        .into())
}
fn head_or_empty_tree(git: &NativeGit) -> DiffResult<String> {
    let h = git.run(
        "head",
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        &[0, 1],
        &HashMap::new(),
    )?;
    if h.exit_code == 0 {
        Ok("HEAD".into())
    } else {
        empty_tree(git)
    }
}
fn untracked_files(
    git: &NativeGit,
    root: &str,
    config: &Config,
) -> DiffResult<(Vec<ParsedDiffFile>, usize)> {
    let listed = git
        .run(
            "untracked",
            &["ls-files", "--others", "--exclude-standard", "-z"],
            &[0],
            &HashMap::new(),
        )
        .map_err(|e| match e {
            GitError::OutputTooLarge { .. } => {
                DiffError::TooLarge("untracked file list exceeds maxDiffBytes".into())
            }
            x => DiffError::Git(x),
        })?;
    let paths: Vec<&str> = listed
        .stdout
        .split('\0')
        .filter(|p| !p.is_empty() && !p.ends_with('/'))
        .collect();
    let mut files = Vec::new();
    for path in paths.iter().take(config.max_untracked_files) {
        match read_file(root, path, config.max_diff_bytes) {
            Ok(c) => files.push(untracked_file(path, &c)),
            Err(DiffError::TooLarge(_)) => files.push(oversized_untracked_file(path)),
            Err(DiffError::Io(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok((
        files,
        paths.len().saturating_sub(config.max_untracked_files),
    ))
}
/// Read tracked and untracked changes of one local scope.
pub fn local_diff(
    config: &Config,
    root: &str,
    fork: Option<&ForkPoint>,
    scope: &ForgeLocalScope,
    layers: &FileLayers,
) -> DiffResult<ForgeLocalDiff> {
    let git = NativeGit::new(root, config).with_output_limit(config.max_diff_bytes);
    let mut range: Vec<String> = Vec::new();
    match scope {
        ForgeLocalScope::Branch { commits, .. } => {
            let Some(f) = fork else {
                return Err(DiffError::NoForkPoint);
            };
            if let Some(c) = commits {
                return commits_diff(&git, f, c, layers);
            }
            range.push(f.commit.clone())
        }
        ForgeLocalScope::Uncommitted => range.push(head_or_empty_tree(&git)?),
        ForgeLocalScope::Unstaged => {}
        ForgeLocalScope::Staged => {
            range.push("--cached".into());
            range.push(head_or_empty_tree(&git)?)
        }
    }
    let overrides = diff_filter_overrides(&git)?;
    let rr: Vec<&str> = range.iter().map(String::as_str).collect();
    let tracked = parse_diff(&run_diff(&git, &rr, &overrides)?.stdout);
    if matches!(scope, ForgeLocalScope::Staged) {
        let spec = format!(":{ATTRIBUTES_PATH}");
        let shown = git.run("attributes", &["show", &spec], &[0, 128], &HashMap::new())?;
        return Ok(ForgeLocalDiff {
            base: None,
            files: layers.classify(
                &tracked,
                if shown.exit_code == 0 {
                    &shown.stdout
                } else {
                    ""
                },
            ),
            omitted: 0,
        });
    }
    let (untracked, omitted) = untracked_files(&git, root, config)?;
    let attrs = read_file(root, ATTRIBUTES_PATH, config.max_diff_bytes)
        .ok()
        .and_then(|b| decode_text(&b))
        .unwrap_or_default();
    let mut all = tracked;
    all.extend(untracked);
    Ok(ForgeLocalDiff {
        base: (matches!(scope, ForgeLocalScope::Branch { .. }) && fork.is_some())
            .then(|| fork.unwrap().label.clone()),
        files: layers.classify(&all, &attrs),
        omitted: omitted as u64,
    })
}
fn commits_diff(
    git: &NativeGit,
    fork: &ForkPoint,
    chosen: &ForgeCommitRange,
    layers: &FileLayers,
) -> DiffResult<ForgeLocalDiff> {
    if !commit_valid(&chosen.from) || !commit_valid(&chosen.to) {
        return Err(DiffError::CommitsMissing(
            "The chosen commits are not full object names".into(),
        ));
    }
    let commits = branch_commits(git, fork, None)?;
    let start = range_start(&commits, chosen).map_err(|e| match e {
        RangeStart::Missing => {
            DiffError::CommitsMissing("The chosen commits are no longer on the branch".into())
        }
        RangeStart::NotLinear => DiffError::CommitsNotLinear(
            "The chosen commits are not one run of first parents".into(),
        ),
    })?;
    let parent = match &start.parent {
        Some(p) => p.clone(),
        None => empty_tree(git)?,
    };
    let overrides = diff_filter_overrides(git)?;
    let files = parse_diff(&run_diff(git, &[&parent, &chosen.to], &overrides)?.stdout);
    let spec = format!("{}:{ATTRIBUTES_PATH}", chosen.to);
    let shown = git.run("attributes", &["show", &spec], &[0, 128], &HashMap::new())?;
    Ok(ForgeLocalDiff {
        base: Some(fork.label.clone()),
        files: layers.classify(
            &files,
            if shown.exit_code == 0 {
                &shown.stdout
            } else {
                ""
            },
        ),
        omitted: 0,
    })
}
fn branch_commits(
    git: &NativeGit,
    fork: &ForkPoint,
    limit: Option<usize>,
) -> DiffResult<Vec<ForgeCommit>> {
    let count = limit.map(|n| format!("--max-count={n}"));
    let range = format!("{}..HEAD", fork.commit);
    let mut a = vec!["log", "--no-show-signature", "--topo-order", "--reverse"];
    if let Some(c) = count.as_deref() {
        a.push(c)
    }
    a.extend([LOG_FORMAT, range.as_str(), "--"]);
    let out = git.ok("log", &a)?;
    let mut commits = Vec::new();
    for record in out.stdout.split('\u{1e}') {
        let f: Vec<&str> = record
            .strip_prefix('\n')
            .unwrap_or(record)
            .split('\0')
            .collect();
        if f.len() != 5 {
            continue;
        }
        commits.push(ForgeCommit {
            sha: f[0].into(),
            parent: f[1].split_whitespace().next().map(str::to_string),
            author: (!f[2].is_empty()).then(|| f[2].into()),
            authored_at: f[3].into(),
            title: f[4].into(),
        })
    }
    Ok(commits)
}
/// List the newest commits beyond the fork point, parents before children.
pub fn local_commits(
    git: &NativeGit,
    fork: &ForkPoint,
    limit: usize,
) -> DiffResult<ForgeLocalCommits> {
    let head = git
        .ok("head", &["rev-parse", "--verify", "HEAD"])?
        .stdout
        .trim()
        .into();
    let listed = branch_commits(git, fork, Some(limit + 1))?;
    let truncated = listed.len() > limit;
    let commits = listed.into_iter().skip(usize::from(truncated)).collect();
    Ok(ForgeLocalCommits {
        head_sha: head,
        commits,
        truncated,
    })
}
/// Measure the branch scope for the panel card.
pub fn local_changes(
    config: &Config,
    inspection: &Inspection,
    created: Option<&ForgeSessionWorktree>,
) -> DiffResult<Option<ForgeLocalChanges>> {
    let git = NativeGit::new(&inspection.checkout.root, config);
    let Some(fork) = fork_point(&git, inspection, created)? else {
        return Ok(None);
    };
    let overrides = diff_filter_overrides(&git)?;
    let mut a = DIFF.to_vec();
    a.extend(["--numstat", "-z", &fork.commit, "--"]);
    let n = git.run("numstat", &a, &[0], &overrides)?;
    let limited = git.with_output_limit(config.max_diff_bytes);
    let (untracked, _) = untracked_files(&limited, &inspection.checkout.root, config)?;
    let mut files = parse_numstat(&n.stdout);
    files.extend(untracked.iter().map(|f| ForgeChangedFile {
        path: f.path.clone(),
        additions: f.additions,
        deletions: 0,
        binary: f.binary,
    }));
    Ok(Some(ForgeLocalChanges {
        base: fork.label,
        files,
    }))
}
/// Read the new side of one file in a scope.
pub fn local_text(
    config: &Config,
    root: &str,
    scope: &ForgeLocalScope,
    path: &str,
) -> DiffResult<String> {
    if !inside_checkout(path) {
        return Err(DiffError::OutsideCheckout(path.into()));
    }
    let commit = match scope {
        ForgeLocalScope::Staged => Some(""),
        ForgeLocalScope::Branch {
            commits: Some(r), ..
        } => Some(r.to.as_str()),
        _ => None,
    };
    if let Some(commit) = commit {
        if !commit.is_empty() && !commit_valid(commit) {
            return Err(DiffError::CommitsMissing(
                "The chosen commit is not a full object name".into(),
            ));
        }
        let git = NativeGit::new(root, config).with_output_limit(config.max_diff_bytes);
        let spec = format!("{commit}:{path}");
        let shown = git.run("show", &["show", &spec], &[0], &HashMap::new())?;
        return if shown.stdout.as_bytes().iter().take(8000).any(|b| *b == 0) {
            Err(DiffError::Binary(path.into()))
        } else {
            Ok(shown.stdout)
        };
    }
    let b = read_file(root, path, config.max_diff_bytes)?;
    decode_text(&b).ok_or_else(|| DiffError::Binary(path.into()))
}
/// Read the old side of one changed file, or `None` when absent or binary.
pub fn local_old_text(
    config: &Config,
    root: &str,
    scope: &ForgeLocalScope,
    fork: Option<&ForkPoint>,
    path: &str,
) -> DiffResult<Option<String>> {
    if !inside_checkout(path) {
        return Err(DiffError::OutsideCheckout(path.into()));
    }
    let revision = match scope {
        ForgeLocalScope::Branch { commits, .. } => {
            let Some(f) = fork else {
                return Err(DiffError::NoForkPoint);
            };
            if let Some(r) = commits {
                if !commit_valid(&r.from) {
                    return Err(DiffError::CommitsMissing(
                        "The chosen commit is not a full object name".into(),
                    ));
                }
                format!("{}^", r.from)
            } else {
                f.commit.clone()
            }
        }
        ForgeLocalScope::Unstaged => String::new(),
        ForgeLocalScope::Uncommitted | ForgeLocalScope::Staged => "HEAD".into(),
    };
    let git = NativeGit::new(root, config).with_output_limit(config.max_diff_bytes);
    let spec = format!("{revision}:{path}");
    let shown = git.run("show", &["show", &spec], &[0, 128], &HashMap::new())?;
    if shown.exit_code != 0 || shown.stdout.as_bytes().iter().take(8000).any(|b| *b == 0) {
        return Ok(None);
    }
    Ok(Some(shown.stdout))
}
/// Count commits the checkout has beyond a change request's head.
pub fn ahead_of(git: &NativeGit, branch: &str, commit: &str) -> DiffResult<Option<u64>> {
    let h = git.run(
        "symbolic-ref",
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        &[0, 1, 128],
        &HashMap::new(),
    )?;
    if h.exit_code != 0 || parse_name(&h.stdout).as_deref() != Some(branch) {
        return Ok(None);
    }
    let obj = format!("{commit}^{{commit}}");
    let p = git.run(
        "cat-file",
        &["cat-file", "-e", &obj],
        &[0, 1, 128],
        &HashMap::new(),
    )?;
    if p.exit_code != 0 {
        return Ok(None);
    }
    let range = format!("{commit}..HEAD");
    Ok(git
        .ok("rev-list", &["rev-list", "--count", &range])?
        .stdout
        .trim()
        .parse()
        .ok())
}
fn inside_checkout(path: &str) -> bool {
    if path.is_empty()
        || path.contains('\0')
        || path.starts_with('/')
        || Regex::new(r"^[A-Za-z]:").unwrap().is_match(path)
    {
        return false;
    }
    !Path::new(path)
        .components()
        .any(|p| matches!(p, Component::ParentDir))
        && !path.split('\\').any(|p| p == "..")
}
