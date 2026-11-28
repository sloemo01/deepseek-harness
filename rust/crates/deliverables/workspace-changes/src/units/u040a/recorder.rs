//! Per-session turn recorder: snapshots, captures around file-tool edits, the
//! turn-end diff, and records kept until disposal.
//!
//! Ported from `packages/deliverables/workspace-changes/src/recorder.ts`. The
//! TypeScript recorder calls `Session.append`; the native port keeps that exact
//! commit point behind the narrow [`WorkspaceChangeEmitter`] seam so the core
//! session implementation can be connected without duplicating recorder logic.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::tokio;
use dsh_prelude::tokio::sync::{mpsc, oneshot};
use dsh_prelude::tokio::task::JoinHandle;

use super::capture::{Capture, capture_file, same_capture};
use super::compare::compare_text;
use super::git::{
    Cancellation, GitError, GitRunner, GitWorkspace, blob_text, diff_trees, gitlink_paths,
    ignored_paths, locate_git_workspace, snapshot_tree, tree_blob,
};
use super::numstat::NumstatEntry;
use super::paths::{
    canonical_path, compare_display, display_path_of, durable_path_of, is_inside,
    is_temporary_path, relative_path, temporary_roots_default, to_posix,
};
use super::types::{
    WorkspaceChangedFile, WorkspaceChangesSummary, WorkspaceFileDiff, WorkspaceSnapshot,
};

/// Emits the `workspace/changes` session event and returns its sequence number.
///
/// This is the narrow integration seam owned by the session runtime. The event
/// payload remains exactly `{ turn }`; only the sequence is needed by records.
#[async_trait]
pub trait WorkspaceChangeEmitter: Send + Sync {
    async fn append_workspace_changes(&self, turn: u64) -> u64;
}

/// Resolves the git runner lazily. Resolution is part of the recorder path so
/// plugin startup does not probe git before the first eligible turn.
#[async_trait]
pub trait GitResolver: Send + Sync {
    async fn resolve(&self) -> Option<Arc<GitRunner>>;
}

/// Git availability supplied to recorders.
#[derive(Clone)]
pub enum GitSource {
    /// A pre-resolved runner, or `None` when git is unavailable.
    Ready(Option<Arc<GitRunner>>),
    /// A lazy resolver shared by every recorder of one plugin instance.
    Lazy(Arc<dyn GitResolver>),
}

impl GitSource {
    async fn resolve(&self) -> Option<Arc<GitRunner>> {
        match self {
            Self::Ready(git) => git.clone(),
            Self::Lazy(resolver) => resolver.resolve().await,
        }
    }
}

/// Facts shared by every recorder of one plugin instance.
pub struct RecorderEnvironment {
    /// Resolves to the runner, or no snapshot is taken when it resolves to `None`.
    pub git: GitSource,
    /// Directory that receives each session's temporary directory.
    pub temp_root: String,
    /// Maximum files carried by one summary.
    pub max_files: usize,
    /// Inclusive byte cap on a captured copy and snapshot blob comparison read.
    pub max_file_bytes: usize,
    /// Milliseconds a line comparison may run before whole-file replacement.
    pub diff_timeout_ms: u64,
    /// Failure reporter; a failed turn records nothing and the next turn retries.
    pub warn: Arc<dyn Fn(String) + Send + Sync>,
}

impl Clone for RecorderEnvironment {
    fn clone(&self) -> Self {
        Self {
            git: self.git.clone(),
            temp_root: self.temp_root.clone(),
            max_files: self.max_files,
            max_file_bytes: self.max_file_bytes,
            diff_timeout_ms: self.diff_timeout_ms,
            warn: self.warn.clone(),
        }
    }
}

/// Canonical paths every comparison and display uses.
#[derive(Clone, Debug)]
struct Paths {
    cwd: String,
    home: String,
    temporary_roots: Vec<String>,
}

/// The repository enclosing the working directory and the runner that snapshots it.
#[derive(Clone)]
struct Repository {
    git: Arc<GitRunner>,
    workspace: GitWorkspace,
}

/// The turn-start snapshot of a located repository.
#[derive(Clone)]
struct Baseline {
    repository: Repository,
    tree: String,
}

#[derive(Clone)]
enum BaselineState {
    None,
    Failed,
    Snapshot(Baseline),
}

/// Where one readable side of a listed file's content lives.
#[derive(Clone)]
enum ContentSource {
    Snapshot {
        repository: Repository,
        tree: String,
        path: String,
    },
    Absent,
    File {
        file: String,
    },
}

impl ContentSource {
    fn from_capture(capture: &Capture) -> Option<Self> {
        match capture {
            Capture::Absent => Some(Self::Absent),
            Capture::File { file, .. } => Some(Self::File { file: file.clone() }),
            Capture::Oversized => None,
        }
    }
}

/// What a listed file's comparison is served from.
#[derive(Clone)]
enum FileSources {
    RefusalBinary,
    RefusalOversized,
    Sources {
        before: ContentSource,
        after: ContentSource,
    },
}

/// A served summary with content sources index-aligned with `summary.files`.
struct TurnRecord {
    summary: WorkspaceChangesSummary,
    sources: Vec<FileSources>,
}

/// Everything one turn accumulates.
struct TurnState {
    turn: u64,
    cwd: String,
    paths: Option<Paths>,
    baseline: BaselineState,
    captures: HashMap<String, Capture>,
    last_tool_result_seq: i64,
    attempted_after_seq: i64,
    recorded_after_seq: i64,
}

fn fresh_state(turn: u64, cwd: String) -> TurnState {
    TurnState {
        turn,
        cwd,
        paths: None,
        baseline: BaselineState::None,
        captures: HashMap::new(),
        last_tool_result_seq: -1,
        attempted_after_seq: -1,
        recorded_after_seq: -1,
    }
}

/// A listed file with the sources of its two sides.
struct Listed {
    file: WorkspaceChangedFile,
    sources: FileSources,
}

#[derive(Debug)]
enum SideText {
    Missing,
    Text(String),
    Oversized,
}

/// Recorder operation failure.
#[derive(Debug)]
pub enum RecorderError {
    Io(std::io::Error),
    Git(GitError),
    Worker(String),
}

impl std::fmt::Display for RecorderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Git(error) => write!(f, "{error}"),
            Self::Worker(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for RecorderError {}

impl From<std::io::Error> for RecorderError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<GitError> for RecorderError {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

enum Command {
    Start {
        turn: u64,
        cwd: String,
    },
    Capture {
        path: String,
    },
    Observe {
        turn: u64,
        seq: i64,
    },
    End {
        turn: u64,
    },
    Stopping {
        turn: u64,
        done: oneshot::Sender<()>,
    },
    Settled {
        done: oneshot::Sender<()>,
    },
    Dispose {
        done: oneshot::Sender<()>,
    },
}

struct Counts {
    added: usize,
    deleted: usize,
    binary: bool,
    oversized: Option<bool>,
}

impl From<&NumstatEntry> for Counts {
    fn from(entry: &NumstatEntry) -> Self {
        Self {
            added: entry.added,
            deleted: entry.deleted,
            binary: entry.binary,
            oversized: None,
        }
    }
}

fn is_binary(capture: &Capture) -> bool {
    matches!(capture, Capture::File { binary: true, .. })
}

fn changed_file(paths: &Paths, root: &str, absolute: &str, counts: Counts) -> WorkspaceChangedFile {
    WorkspaceChangedFile {
        path: durable_path_of(absolute, &paths.cwd),
        display: display_path_of(absolute, &paths.cwd, root, &paths.home),
        added: counts.added,
        deleted: counts.deleted,
        binary: counts.binary.then_some(true),
        oversized: counts
            .oversized
            .filter(|oversized| *oversized)
            .map(|_| true),
    }
}

fn resolve_under(root: &str, path: &str) -> String {
    if Path::new(path).is_absolute() {
        path.to_string()
    } else {
        Path::new(root).join(path).to_string_lossy().into_owned()
    }
}

struct Worker {
    state: TurnState,
    host: Option<(String, Vec<String>)>,
    repositories: HashMap<String, Repository>,
    scratch: Option<String>,
    records: Arc<RwLock<HashMap<u64, TurnRecord>>>,
    emitter: Arc<dyn WorkspaceChangeEmitter>,
    env: RecorderEnvironment,
    lifetime: Cancellation,
}

impl Worker {
    fn warn_unless_disposed(&self, error: impl std::fmt::Display) {
        if !self.lifetime.is_cancelled() {
            (self.env.warn)(format!("workspace-changes: {error}"));
        }
    }

    async fn scratch_dir(&mut self) -> Result<String, RecorderError> {
        if let Some(scratch) = &self.scratch {
            return Ok(scratch.clone());
        }
        let root = Path::new(&self.env.temp_root);
        tokio::fs::create_dir_all(root).await?;
        for nonce in 0..1000u32 {
            let candidate = root
                .join(format!(
                    "dsh-workspace-changes-{}-{}",
                    std::process::id(),
                    nonce
                ))
                .to_string_lossy()
                .into_owned();
            match tokio::fs::create_dir(&candidate).await {
                Ok(()) => {
                    self.scratch = Some(candidate.clone());
                    return Ok(candidate);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(RecorderError::Worker(
            "could not allocate a workspace-changes temporary directory".to_string(),
        ))
    }

    async fn locate(&mut self, cwd: &str) -> Result<Option<Repository>, RecorderError> {
        if let Some(located) = self.repositories.get(cwd) {
            return Ok(Some(located.clone()));
        }
        let Some(git) = self.env.git.resolve().await else {
            return Ok(None);
        };
        let temp = self.scratch_dir().await?;
        let scratch = {
            let temp = temp.clone();
            move || {
                let temp = temp.clone();
                async move { Ok::<String, GitError>(temp) }
            }
        };
        let Some(workspace) = locate_git_workspace(&git, cwd, scratch, &self.lifetime).await?
        else {
            return Ok(None);
        };
        let repository = Repository { git, workspace };
        self.repositories
            .insert(cwd.to_string(), repository.clone());
        Ok(Some(repository))
    }

    async fn start(&mut self, turn: u64, cwd: String) -> Result<(), RecorderError> {
        self.state = fresh_state(turn, cwd.clone());
        let result = async {
            if self.host.is_none() {
                let home = std::env::var_os("HOME")
                    .map(|home| home.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let home = canonical_path(&home).await;
                let temporary = temporary_roots_default().await;
                self.host = Some((home, temporary));
            }
            let (home, temporary_roots) = self.host.clone().unwrap_or_default();
            let canonical_cwd = tokio::fs::canonicalize(&cwd)
                .await?
                .to_string_lossy()
                .into_owned();
            self.state.paths = Some(Paths {
                cwd: canonical_cwd.clone(),
                home,
                temporary_roots,
            });
            let Some(repository) = self.locate(&canonical_cwd).await? else {
                return Ok(());
            };
            let tree =
                snapshot_tree(&repository.git, &repository.workspace, &self.lifetime).await?;
            self.state.baseline = BaselineState::Snapshot(Baseline { repository, tree });
            Ok::<(), RecorderError>(())
        }
        .await;
        if result.is_err() {
            // A repository whose snapshot failed must not be summarized as if it had none.
            self.state.baseline = BaselineState::Failed;
        }
        result
    }

    async fn capture(&mut self, path: &str) -> Result<(), RecorderError> {
        if self.state.paths.is_none() {
            return Ok(());
        }
        let absolute = canonical_path(path).await;
        if self.state.captures.contains_key(&absolute) {
            return Ok(());
        }
        let store = Path::new(&self.scratch_dir().await?)
            .join("captures")
            .to_string_lossy()
            .into_owned();
        if let Some(capture) = capture_file(&absolute, &store, self.env.max_file_bytes).await? {
            self.state.captures.insert(absolute, capture);
        }
        Ok(())
    }

    async fn compared(
        &self,
        paths: &Paths,
        root: &str,
        absolute: &str,
        before: &Capture,
        after: &Capture,
    ) -> Result<Listed, RecorderError> {
        if matches!(before, Capture::Oversized) || matches!(after, Capture::Oversized) {
            return Ok(Listed {
                file: changed_file(
                    paths,
                    root,
                    absolute,
                    Counts {
                        added: 0,
                        deleted: 0,
                        binary: false,
                        oversized: Some(true),
                    },
                ),
                sources: FileSources::RefusalOversized,
            });
        }
        if is_binary(before) || is_binary(after) {
            return Ok(Listed {
                file: changed_file(
                    paths,
                    root,
                    absolute,
                    Counts {
                        added: 0,
                        deleted: 0,
                        binary: true,
                        oversized: None,
                    },
                ),
                sources: FileSources::RefusalBinary,
            });
        }
        let text = async |side: &Capture| -> Result<Option<String>, RecorderError> {
            match side {
                Capture::File { file, .. } => {
                    let bytes = tokio::fs::read(file).await?;
                    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
                }
                Capture::Absent => Ok(None),
                Capture::Oversized => unreachable!(),
            }
        };
        let before_text = text(before).await?;
        let after_text = text(after).await?;
        let comparison = compare_text(
            before_text.as_deref(),
            after_text.as_deref(),
            self.env.diff_timeout_ms,
        );
        let before_source = ContentSource::from_capture(before)
            .ok_or_else(|| RecorderError::Worker("oversized capture escaped comparison".into()))?;
        let after_source = ContentSource::from_capture(after)
            .ok_or_else(|| RecorderError::Worker("oversized capture escaped comparison".into()))?;
        Ok(Listed {
            file: changed_file(
                paths,
                root,
                absolute,
                Counts {
                    added: comparison.added,
                    deleted: comparison.deleted,
                    binary: false,
                    oversized: None,
                },
            ),
            sources: FileSources::Sources {
                before: before_source,
                after: after_source,
            },
        })
    }

    async fn record(&mut self) -> Result<(), RecorderError> {
        let Some(paths) = self.state.paths.clone() else {
            return Ok(());
        };
        if matches!(self.state.baseline, BaselineState::Failed)
            || self.state.last_tool_result_seq < 0
        {
            return Ok(());
        }
        self.state.attempted_after_seq = self.state.last_tool_result_seq;
        let baseline = match &self.state.baseline {
            BaselineState::Snapshot(baseline) => Some(baseline.clone()),
            _ => None,
        };
        // Without a snapshot the working directory itself bounds the workspace.
        let root = baseline
            .as_ref()
            .map(|baseline| baseline.repository.workspace.root.clone())
            .unwrap_or_else(|| paths.cwd.clone());
        let mut listed: HashMap<String, Listed> = HashMap::new();
        let mut snapshot = None;
        if let Some(baseline) = &baseline {
            let after = snapshot_tree(
                &baseline.repository.git,
                &baseline.repository.workspace,
                &self.lifetime,
            )
            .await?;
            snapshot = Some(WorkspaceSnapshot {
                before: baseline.tree.clone(),
                after: after.clone(),
            });
            let repository = baseline.repository.clone();
            for entry in diff_trees(
                &repository.git,
                &repository.workspace,
                &baseline.tree,
                &after,
                &self.lifetime,
            )
            .await?
            {
                let absolute = resolve_under(&root, &entry.path);
                let sources = if entry.binary {
                    FileSources::RefusalBinary
                } else {
                    FileSources::Sources {
                        before: ContentSource::Snapshot {
                            repository: repository.clone(),
                            tree: baseline.tree.clone(),
                            path: entry.old_path.clone().unwrap_or_else(|| entry.path.clone()),
                        },
                        after: ContentSource::Snapshot {
                            repository: repository.clone(),
                            tree: after.clone(),
                            path: entry.path.clone(),
                        },
                    }
                };
                listed.insert(
                    absolute.clone(),
                    Listed {
                        file: changed_file(&paths, &root, &absolute, Counts::from(&entry)),
                        sources,
                    },
                );
            }
        }

        // Captured paths the snapshots do not cover are compared from their copies.
        let captured: Vec<String> = self
            .state
            .captures
            .keys()
            .filter(|absolute| !listed.contains_key(*absolute))
            .cloned()
            .collect();
        let work_tree_path = |absolute: &str| to_posix(&relative_path(&root, absolute));
        let mut in_workspace: Vec<String> = captured
            .iter()
            .filter(|absolute| is_inside(&root, absolute))
            .cloned()
            .collect();
        if baseline.is_some() && !in_workspace.is_empty() {
            let baseline = baseline.as_ref().expect("checked above");
            // Nested repositories and submodules are gitlinks: their contents never enter the summary.
            let gitlinks = gitlink_paths(
                &baseline.repository.git,
                &baseline.repository.workspace,
                &self.lifetime,
            )
            .await?;
            in_workspace.retain(|absolute| {
                !gitlinks
                    .iter()
                    .any(|link| is_inside(&resolve_under(&root, link), absolute))
            });
        }
        let uncovered_in_workspace: HashSet<String> = if let Some(baseline) = &baseline {
            ignored_paths(
                &baseline.repository.git,
                &baseline.repository.workspace,
                &in_workspace
                    .iter()
                    .map(|absolute| work_tree_path(absolute))
                    .collect::<Vec<_>>(),
                &self.lifetime,
            )
            .await?
        } else {
            in_workspace
                .iter()
                .map(|absolute| work_tree_path(absolute))
                .collect()
        };

        for absolute in captured {
            // Outside the workspace, scratch files under a temporary root stay out.
            let uncovered = if is_inside(&root, &absolute) {
                uncovered_in_workspace.contains(&work_tree_path(&absolute))
            } else {
                !is_temporary_path(&absolute, &paths.temporary_roots)
            };
            if !uncovered {
                continue;
            }
            let Some(before) = self.state.captures.get(&absolute).cloned() else {
                continue;
            };
            let store = Path::new(&self.scratch_dir().await?)
                .join("captures")
                .to_string_lossy()
                .into_owned();
            let Some(after) = capture_file(&absolute, &store, self.env.max_file_bytes).await?
            else {
                continue;
            };
            if same_capture(&before, &after) {
                continue;
            }
            let entry = self
                .compared(&paths, &root, &absolute, &before, &after)
                .await?;
            listed.insert(absolute, entry);
        }

        let mut sorted: Vec<Listed> = listed.into_values().collect();
        sorted.sort_by(|a, b| compare_display(&a.file.display, &b.file.display));
        // An empty list after an earlier in-turn record supersedes that record.
        if sorted.is_empty() && self.state.recorded_after_seq < 0 {
            return Ok(());
        }
        let seq = self.emitter.append_workspace_changes(self.state.turn).await;
        let kept: Vec<Listed> = sorted
            .iter()
            .take(self.env.max_files)
            .map(|entry| Listed {
                file: entry.file.clone(),
                sources: entry.sources.clone(),
            })
            .collect();
        let total_added = sorted.iter().map(|entry| entry.file.added).sum();
        let total_deleted = sorted.iter().map(|entry| entry.file.deleted).sum();
        self.records
            .write()
            .expect("workspace records lock poisoned")
            .insert(
                seq,
                TurnRecord {
                    summary: WorkspaceChangesSummary {
                        turn: self.state.turn,
                        cwd: self.state.cwd.clone(),
                        files: kept.iter().map(|entry| entry.file.clone()).collect(),
                        total: sorted.len(),
                        added: total_added,
                        deleted: total_deleted,
                        snapshot,
                    },
                    sources: kept.into_iter().map(|entry| entry.sources).collect(),
                },
            );
        self.state.recorded_after_seq = seq as i64;
        Ok(())
    }
}

/// Serializes one session's recording work.
pub struct TurnRecorder {
    commands: mpsc::UnboundedSender<Command>,
    records: Arc<RwLock<HashMap<u64, TurnRecord>>>,
    lifetime: Cancellation,
    cwd: Arc<RwLock<String>>,
    scratch: Arc<RwLock<Option<String>>>,
    worker: dsh_prelude::tokio::sync::Mutex<Option<JoinHandle<()>>>,
    env: RecorderEnvironment,
}

impl TurnRecorder {
    /// Create a recorder and start its serialized worker.
    pub fn new(
        cwd: impl Into<String>,
        env: RecorderEnvironment,
        emitter: Arc<dyn WorkspaceChangeEmitter>,
    ) -> Self {
        let cwd = cwd.into();
        let (sender, mut receiver) = mpsc::unbounded_channel::<Command>();
        let records = Arc::new(RwLock::new(HashMap::new()));
        let lifetime = Cancellation::default();
        let cwd_shared = Arc::new(RwLock::new(cwd.clone()));
        let scratch_shared = Arc::new(RwLock::new(None::<String>));
        let mut worker = Worker {
            state: fresh_state(0, String::new()),
            host: None,
            repositories: HashMap::new(),
            scratch: None,
            records: records.clone(),
            emitter,
            env: env.clone(),
            lifetime: lifetime.clone(),
        };
        let worker_lifetime = lifetime.clone();
        let worker_scratch = scratch_shared.clone();
        let handle = dsh_prelude::tokio::spawn(async move {
            while let Some(command) = receiver.recv().await {
                if worker_lifetime.is_cancelled() && !matches!(command, Command::Dispose { .. }) {
                    continue;
                }
                match command {
                    Command::Start { turn, cwd } => {
                        if let Err(error) = worker.start(turn, cwd).await {
                            worker.warn_unless_disposed(error);
                        }
                    }
                    Command::Capture { path } => {
                        if let Err(error) = worker.capture(&path).await {
                            worker.warn_unless_disposed(error);
                        }
                    }
                    Command::Observe { turn, seq } => {
                        if worker.state.turn == turn {
                            worker.state.last_tool_result_seq = seq;
                        }
                    }
                    Command::End { turn } => {
                        if worker.state.turn == turn
                            && worker.state.attempted_after_seq < worker.state.last_tool_result_seq
                        {
                            if let Err(error) = worker.record().await {
                                worker.warn_unless_disposed(error);
                            }
                        }
                    }
                    Command::Stopping { turn, done } => {
                        if worker.state.turn == turn
                            && let Err(error) = worker.record().await
                        {
                            worker.warn_unless_disposed(error);
                        }
                        let _ = done.send(());
                    }
                    Command::Settled { done } => {
                        let _ = done.send(());
                    }
                    Command::Dispose { done } => {
                        worker
                            .records
                            .write()
                            .expect("workspace records lock poisoned")
                            .clear();
                        *worker_scratch
                            .write()
                            .expect("workspace scratch lock poisoned") = worker.scratch.clone();
                        let _ = done.send(());
                        break;
                    }
                }
            }
        });
        Self {
            commands: sender,
            records,
            lifetime,
            cwd: cwd_shared,
            scratch: scratch_shared,
            worker: dsh_prelude::tokio::sync::Mutex::new(Some(handle)),
            env,
        }
    }

    /// Record that the session works in another directory from now on.
    pub fn move_to(&self, cwd: impl Into<String>) {
        *self.cwd.write().expect("workspace cwd lock poisoned") = cwd.into();
    }

    /// Open a turn with fresh per-turn state and queue its baseline snapshot.
    pub fn start(&self, turn: u64) {
        let cwd = self
            .cwd
            .read()
            .expect("workspace cwd lock poisoned")
            .clone();
        let _ = self.commands.send(Command::Start { turn, cwd });
    }

    /// Queue capture of the path a file tool is about to mutate.
    pub fn capture(&self, path: impl Into<String>) {
        let _ = self.commands.send(Command::Capture { path: path.into() });
    }

    /// Remember a settled tool result.
    pub fn observe(&self, turn: u64, seq: i64) {
        let _ = self.commands.send(Command::Observe { turn, seq });
    }

    /// Record the turn's changes inside the turn, before `turn/end` commits.
    pub async fn stopping(&self, turn: u64) {
        let (sender, receiver) = oneshot::channel();
        if self
            .commands
            .send(Command::Stopping { turn, done: sender })
            .is_ok()
        {
            let _ = receiver.await;
        }
    }

    /// Record after `turn/end` unless already attempted after the last tool result.
    pub fn end(&self, turn: u64) {
        let _ = self.commands.send(Command::End { turn });
    }

    /// Resolves once every queued snapshot, capture, and record has settled.
    pub async fn settled(&self) {
        let (sender, receiver) = oneshot::channel();
        if self
            .commands
            .send(Command::Settled { done: sender })
            .is_ok()
        {
            let _ = receiver.await;
        }
    }

    /// The summary announced by one `workspace/changes` event of this session.
    pub fn summary(&self, seq: u64) -> Option<WorkspaceChangesSummary> {
        self.records
            .read()
            .expect("workspace records lock poisoned")
            .get(&seq)
            .map(|record| record.summary.clone())
    }

    /// Compare one listed file's contents at turn start and turn end.
    pub async fn diff(
        &self,
        seq: u64,
        index: usize,
        signal: &Cancellation,
    ) -> Result<Option<WorkspaceFileDiff>, RecorderError> {
        let (file, sources) = {
            let records = self
                .records
                .read()
                .expect("workspace records lock poisoned");
            let Some(record) = records.get(&seq) else {
                return Ok(None);
            };
            let Some(file) = record.summary.files.get(index).cloned() else {
                return Ok(None);
            };
            let Some(sources) = record.sources.get(index).cloned() else {
                return Ok(None);
            };
            (file, sources)
        };
        let (path, display) = (file.path, file.display);
        match sources {
            FileSources::RefusalBinary => {
                return Ok(Some(WorkspaceFileDiff::Binary { path, display }));
            }
            FileSources::RefusalOversized => {
                return Ok(Some(WorkspaceFileDiff::Oversized { path, display }));
            }
            FileSources::Sources { before, after } => {
                if self.lifetime.is_cancelled() {
                    return Ok(None);
                }
                let reader = DiffReader {
                    env: self.env.clone(),
                };
                if self.lifetime.is_cancelled() {
                    return Ok(None);
                }
                let (combined, done_combining) = Cancellation::combine(signal, &self.lifetime);
                let before_read = reader.read_side(&before, &combined);
                let after_read = reader.read_side(&after, &combined);
                let (before, after) =
                    dsh_prelude::futures::future::join(before_read, after_read).await;
                done_combining.cancel();
                let before = match before {
                    Ok(value) => value,
                    Err(error) => {
                        if self.lifetime.is_cancelled() {
                            return Ok(None);
                        }
                        return Err(error);
                    }
                };
                let after = match after {
                    Ok(value) => value,
                    Err(error) => {
                        if self.lifetime.is_cancelled() {
                            return Ok(None);
                        }
                        return Err(error);
                    }
                };
                if matches!(before, SideText::Oversized) || matches!(after, SideText::Oversized) {
                    return Ok(Some(WorkspaceFileDiff::Oversized { path, display }));
                }
                let before_text = match before {
                    SideText::Missing => None,
                    SideText::Text(text) => Some(text),
                    SideText::Oversized => unreachable!(),
                };
                let after_text = match after {
                    SideText::Missing => None,
                    SideText::Text(text) => Some(text),
                    SideText::Oversized => unreachable!(),
                };
                let comparison = compare_text(
                    before_text.as_deref(),
                    after_text.as_deref(),
                    self.env.diff_timeout_ms,
                );
                Ok(Some(WorkspaceFileDiff::Text {
                    path,
                    display,
                    before: before_text.is_some(),
                    after: after_text.is_some(),
                    hunks: comparison.hunks,
                    coarse: comparison.coarse,
                }))
            }
        }
    }

    /// Abort queued work, forget every record, and remove the temporary directory.
    pub async fn dispose(&self) {
        self.lifetime.cancel();
        self.records
            .write()
            .expect("workspace records lock poisoned")
            .clear();
        let (sender, receiver) = oneshot::channel();
        if self
            .commands
            .send(Command::Dispose { done: sender })
            .is_ok()
        {
            let _ = receiver.await;
        }
        if let Some(handle) = self.worker.lock().await.take() {
            let _ = handle.await;
        }
        let scratch = self
            .scratch
            .write()
            .expect("workspace scratch lock poisoned")
            .take();
        if let Some(scratch) = scratch {
            let _ = tokio::fs::remove_dir_all(scratch).await;
        }
    }
}

async fn read_file_cancellable(
    path: &str,
    signal: &Cancellation,
) -> Result<Vec<u8>, RecorderError> {
    if signal.is_cancelled() {
        return Err(RecorderError::Worker(
            "The operation was aborted".to_string(),
        ));
    }
    let read = tokio::fs::read(path);
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => Ok(result?),
        () = signal.cancelled() => Err(RecorderError::Worker("The operation was aborted".to_string())),
    }
}

/// Read-only diff helper used outside the serialized recorder queue.
struct DiffReader {
    env: RecorderEnvironment,
}

impl DiffReader {
    async fn read_side(
        &self,
        source: &ContentSource,
        signal: &Cancellation,
    ) -> Result<SideText, RecorderError> {
        match source {
            ContentSource::Absent => Ok(SideText::Missing),
            ContentSource::File { file } => {
                let bytes = read_file_cancellable(file, signal).await?;
                Ok(SideText::Text(String::from_utf8_lossy(&bytes).into_owned()))
            }
            ContentSource::Snapshot {
                repository,
                tree,
                path,
            } => {
                let Some(blob) =
                    tree_blob(&repository.git, &repository.workspace, tree, path, signal).await?
                else {
                    return Ok(SideText::Missing);
                };
                if blob.size > self.env.max_file_bytes {
                    return Ok(SideText::Oversized);
                }
                Ok(SideText::Text(
                    blob_text(
                        &repository.git,
                        &repository.workspace,
                        &blob.oid,
                        self.env.max_file_bytes,
                        signal,
                    )
                    .await?,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestEmitter {
        next: std::sync::atomic::AtomicU64,
    }

    #[async_trait]
    impl WorkspaceChangeEmitter for TestEmitter {
        async fn append_workspace_changes(&self, _turn: u64) -> u64 {
            self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[tokio::test]
    async fn outside_git_records_uncaptured_nontemporary_file_tool_edits() {
        let root = std::env::temp_dir().join(format!("dsh-recorder-test-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root).await.unwrap();
        let target = root.join("edited.txt");
        let warnings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let warnings_clone = warnings.clone();
        let env = RecorderEnvironment {
            git: GitSource::Ready(None),
            temp_root: root.join("tmp").to_string_lossy().into_owned(),
            max_files: 10,
            max_file_bytes: 1024,
            diff_timeout_ms: 100,
            warn: Arc::new(move |message| warnings_clone.lock().unwrap().push(message)),
        };
        let recorder = TurnRecorder::new(
            root.to_string_lossy().into_owned(),
            env,
            Arc::new(TestEmitter {
                next: std::sync::atomic::AtomicU64::new(1),
            }),
        );
        recorder.start(1);
        recorder.settled().await;
        recorder.capture(target.to_string_lossy().into_owned());
        recorder.settled().await;
        tokio::fs::write(&target, b"one\ntwo\n").await.unwrap();
        recorder.observe(1, 2);
        recorder.stopping(1).await;
        let summary = recorder.summary(1).expect("summary recorded");
        assert_eq!(summary.files.len(), 1);
        assert_eq!(summary.files[0].display, "edited.txt");
        assert_eq!((summary.added, summary.deleted), (2, 0));
        let diff = recorder
            .diff(1, 0, &Cancellation::default())
            .await
            .unwrap()
            .expect("diff");
        assert!(matches!(
            diff,
            WorkspaceFileDiff::Text {
                before: false,
                after: true,
                ..
            }
        ));
        assert!(warnings.lock().unwrap().is_empty());
        recorder.dispose().await;
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
    fn fixture_git(cwd: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-c")
            .arg("user.email=t@example.com")
            .arg("-c")
            .arg("user.name=t")
            .arg("-c")
            .arg("commit.gpgsign=false")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn recorder_env(
        root: &Path,
        git: Option<Arc<GitRunner>>,
        warnings: Arc<std::sync::Mutex<Vec<String>>>,
    ) -> RecorderEnvironment {
        RecorderEnvironment {
            git: GitSource::Ready(git),
            temp_root: root.join("tmp").to_string_lossy().into_owned(),
            max_files: 10,
            max_file_bytes: 1024,
            diff_timeout_ms: 100,
            warn: Arc::new(move |message| warnings.lock().unwrap().push(message)),
        }
    }

    #[tokio::test]
    async fn repository_snapshots_record_only_turn_changes_and_serve_diffs() {
        let base =
            std::env::temp_dir().join(format!("dsh-recorder-repo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let cwd = base.join("repo");
        std::fs::create_dir_all(&cwd).unwrap();
        fixture_git(&cwd, &["init", "-q", "-b", "main"]);
        std::fs::write(cwd.join("a.txt"), b"l1\nl2\nl3\n").unwrap();
        std::fs::write(cwd.join("b.txt"), b"x\n").unwrap();
        std::fs::write(cwd.join("same.txt"), b"same\n").unwrap();
        std::fs::write(cwd.join(".gitignore"), b".env*\n").unwrap();
        fixture_git(&cwd, &["add", "-A"]);
        fixture_git(&cwd, &["commit", "-q", "-m", "init"]);
        std::fs::write(cwd.join("b.txt"), b"x user\n").unwrap();
        std::fs::write(cwd.join("u.txt"), b"user untracked\n").unwrap();

        let warnings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = Arc::new(GitRunner::new(
            "git",
            super::super::git::GitLimits {
                timeout_ms: 30_000,
                output_max_bytes: 1024 * 1024,
            },
        ));
        let recorder = TurnRecorder::new(
            cwd.to_string_lossy().into_owned(),
            recorder_env(&base, Some(runner), warnings.clone()),
            Arc::new(TestEmitter {
                next: std::sync::atomic::AtomicU64::new(1),
            }),
        );
        recorder.start(1);
        recorder.settled().await;
        std::fs::write(cwd.join("a.txt"), b"l1\nl2 model\nl3\nl4\n").unwrap();
        std::fs::create_dir_all(cwd.join("sub/dir")).unwrap();
        std::fs::write(cwd.join("sub/dir/c.txt"), b"c\n").unwrap();
        std::fs::write(cwd.join("new.txt"), b"n1\nn2\n").unwrap();
        std::fs::write(cwd.join("bin.dat"), [0, 1, 2, 255]).unwrap();
        recorder.observe(1, 2);
        // Ignored files are not covered by snapshots and are included through captures.
        recorder.capture(cwd.join(".env").to_string_lossy().into_owned());
        recorder.settled().await;
        std::fs::write(cwd.join(".env"), b"A=1\nB=2\n").unwrap();
        recorder.observe(1, 3);
        recorder.stopping(1).await;

        let summary = recorder.summary(1).expect("summary recorded");
        assert_eq!(summary.total, 5);
        assert_eq!((summary.added, summary.deleted), (7, 1));
        assert_eq!(
            summary
                .files
                .iter()
                .map(|file| file.display.as_str())
                .collect::<Vec<_>>(),
            vec![".env", "a.txt", "bin.dat", "new.txt", "sub/dir/c.txt"]
        );
        assert_eq!(summary.files[1].added, 2);
        assert_eq!(summary.files[1].deleted, 1);
        assert_eq!(summary.files[2].binary, Some(true));
        assert!(summary.snapshot.is_some());
        let diff = recorder
            .diff(1, 1, &Cancellation::default())
            .await
            .unwrap()
            .unwrap();
        match diff {
            WorkspaceFileDiff::Text {
                before,
                after,
                hunks,
                coarse,
                ..
            } => {
                assert!(before && after && !coarse);
                assert_eq!(
                    hunks[0].lines,
                    vec![" l1", "-l2", "+l2 model", " l3", "+l4"]
                );
            }
            other => panic!("expected text diff, got {other:?}"),
        }
        assert!(
            warnings.lock().unwrap().is_empty(),
            "warnings: {:?}",
            warnings.lock().unwrap()
        );
        let aborted = Cancellation::default();
        aborted.cancel();
        assert!(
            recorder
                .diff(1, 0, &aborted)
                .await
                .unwrap_err()
                .to_string()
                .contains("aborted"),
            "an externally aborted live read must fail rather than disappear"
        );
        recorder.dispose().await;
        assert!(recorder.summary(1).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
    #[tokio::test]
    async fn captured_oversized_and_binary_files_are_listed_without_lines() {
        let base =
            std::env::temp_dir().join(format!("dsh-recorder-bounds-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cwd = base.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::write(cwd.join("grows.txt"), b"small\n").unwrap();
        std::fs::write(cwd.join("huge.txt"), b"aaaaaaaaaaaaaaaaaaaa").unwrap();
        std::fs::write(cwd.join("mixed.dat"), [65, 0, 66]).unwrap();
        let warnings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut env = recorder_env(&base, None, warnings.clone());
        env.max_file_bytes = 16;
        let recorder = TurnRecorder::new(
            cwd.to_string_lossy().into_owned(),
            env,
            Arc::new(TestEmitter {
                next: std::sync::atomic::AtomicU64::new(1),
            }),
        );
        recorder.start(1);
        recorder.settled().await;
        let mutate = async |name: &str, bytes: &[u8]| {
            recorder.capture(cwd.join(name).to_string_lossy().into_owned());
            recorder.settled().await;
            std::fs::write(cwd.join(name), bytes).unwrap();
            recorder.observe(1, 2);
        };
        mutate("grows.txt", &[b'x'; 17]).await;
        mutate("huge.txt", &[b'b'; 20]).await;
        mutate("mixed.dat", &[b'x'; 17]).await;
        mutate("shrinks.txt", b"x").await;
        mutate("bin.dat", &[65, 0, 66]).await;
        recorder.capture(cwd.join("dir").to_string_lossy().into_owned());
        recorder.settled().await;
        std::fs::create_dir(cwd.join("dir")).unwrap();
        recorder.observe(1, 3);
        recorder.stopping(1).await;

        let summary = recorder.summary(1).expect("summary recorded");
        assert_eq!(
            summary
                .files
                .iter()
                .map(|file| file.display.as_str())
                .collect::<Vec<_>>(),
            vec![
                "bin.dat",
                "grows.txt",
                "huge.txt",
                "mixed.dat",
                "shrinks.txt"
            ]
        );
        assert_eq!(summary.files[0].binary, Some(true));
        for index in 1..4 {
            assert_eq!(summary.files[index].oversized, Some(true));
            assert_eq!(
                (summary.files[index].added, summary.files[index].deleted),
                (0, 0)
            );
        }
        assert_eq!((summary.files[4].added, summary.files[4].deleted), (1, 0));
        assert!(matches!(
            recorder.diff(1, 0, &Cancellation::default()).await.unwrap(),
            Some(WorkspaceFileDiff::Binary { .. })
        ));
        for index in 1..4 {
            assert!(matches!(
                recorder
                    .diff(1, index, &Cancellation::default())
                    .await
                    .unwrap(),
                Some(WorkspaceFileDiff::Oversized { .. })
            ));
        }
        assert!(
            warnings.lock().unwrap().is_empty(),
            "warnings: {:?}",
            warnings.lock().unwrap()
        );
        recorder.dispose().await;
        let _ = std::fs::remove_dir_all(&base);
    }
    #[tokio::test]
    async fn nested_gitlinks_never_enter_the_summary() {
        let base =
            std::env::temp_dir().join(format!("dsh-recorder-gitlink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cwd = base.join("repo");
        std::fs::create_dir_all(&cwd).unwrap();
        fixture_git(&cwd, &["init", "-q", "-b", "main"]);
        std::fs::write(cwd.join("same.txt"), b"same\n").unwrap();
        fixture_git(&cwd, &["add", "-A"]);
        fixture_git(&cwd, &["commit", "-q", "-m", "init"]);
        let sub = cwd.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        fixture_git(&sub, &["init", "-q", "-b", "main"]);
        std::fs::write(sub.join("inner.txt"), b"inner\n").unwrap();
        fixture_git(&sub, &["add", "-A"]);
        fixture_git(&sub, &["commit", "-q", "-m", "inner"]);
        fixture_git(&cwd, &["add", "sub"]);
        fixture_git(&cwd, &["commit", "-q", "-m", "gitlink"]);

        let warnings = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = Arc::new(GitRunner::new(
            "git",
            super::super::git::GitLimits {
                timeout_ms: 30_000,
                output_max_bytes: 1024 * 1024,
            },
        ));
        let recorder = TurnRecorder::new(
            cwd.to_string_lossy().into_owned(),
            recorder_env(&base, Some(runner), warnings.clone()),
            Arc::new(TestEmitter {
                next: std::sync::atomic::AtomicU64::new(1),
            }),
        );
        recorder.start(1);
        recorder.settled().await;
        for (path, bytes) in [
            (sub.join("inner.txt"), &b"inner\nedited\n"[..]),
            (cwd.join("top.txt"), &b"top\n"[..]),
            (cwd.join("same.txt"), &b"same\n"[..]),
        ] {
            recorder.capture(path.to_string_lossy().into_owned());
            recorder.settled().await;
            std::fs::write(path, bytes).unwrap();
            recorder.observe(1, 2);
        }
        recorder.stopping(1).await;
        let summary = recorder.summary(1).expect("summary recorded");
        assert_eq!(
            summary
                .files
                .iter()
                .map(|file| file.display.as_str())
                .collect::<Vec<_>>(),
            vec!["top.txt"]
        );
        assert!(
            warnings.lock().unwrap().is_empty(),
            "warnings: {:?}",
            warnings.lock().unwrap()
        );
        recorder.dispose().await;
        let _ = std::fs::remove_dir_all(&base);
    }
}
