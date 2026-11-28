//! Plugin-facing configuration, service registry, and lifecycle orchestration.
//!
//! Ported from `packages/deliverables/workspace-changes/src/index.ts` as far as
//! the isolated crate boundary allows. The TypeScript plugin subscribes to
//! cordis/session/fs/tool events directly; this native implementation owns the
//! same recorder registry and state transitions behind explicit methods so the
//! host-event integration lane can wire those events without duplicating rules.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::tokio;
use dsh_prelude::tokio::process::Command;

use super::git::{Cancellation, GitLimits, GitRunner};
use super::recorder::{
    GitResolver, GitSource, RecorderEnvironment, RecorderError, TurnRecorder,
    WorkspaceChangeEmitter,
};
use super::types::{WorkspaceChangesSummary, WorkspaceFileDiff};

/// Stable Loader identity.
pub const PLUGIN_NAME: &str = "workspace-changes";

/// Services used by the TypeScript plugin to run git, resolve mutation targets, and observe turns.
pub const INJECT: [&str; 2] = ["subprocess", "fs"];

/// Plugin marketplace metadata copied from the package locale files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginLocaleMeta {
    pub title: &'static str,
    pub description: Option<&'static str>,
}

/// Exact locale metadata shipped with the TypeScript package.
pub fn locale_meta(locale: &str) -> Option<PluginLocaleMeta> {
    match locale {
        "de" => Some(PluginLocaleMeta {
            title: "Änderungsverlauf des Arbeitsbereichs",
            description: Some(
                "Zeichnen Sie Dateiänderungen in jeder Aufgabenrunde auf, um Datei für Datei zu vergleichen.",
            ),
        }),
        "en" => Some(PluginLocaleMeta {
            title: "workspace-changes",
            description: None,
        }),
        "es" => Some(PluginLocaleMeta {
            title: "Historial de cambios en el espacio de trabajo",
            description: Some(
                "Registre los cambios de archivos en cada ronda de tareas para comparar archivo por archivo.",
            ),
        }),
        "fr" => Some(PluginLocaleMeta {
            title: "Historique des modifications de l'espace de travail",
            description: Some(
                "Enregistrez les modifications apportées aux fichiers à chaque série de tâches pour une comparaison fichier par fichier.",
            ),
        }),
        "ja" => Some(PluginLocaleMeta {
            title: "ワークスペース変更記録",
            description: Some("ターンごとのファイル変更を記録し、ファイル単位で比較できます。"),
        }),
        "pt" => Some(PluginLocaleMeta {
            title: "Histórico de alterações do espaço de trabalho",
            description: Some(
                "Registre as alterações nos arquivos em cada rodada de tarefas para comparação arquivo por arquivo.",
            ),
        }),
        "ru" => Some(PluginLocaleMeta {
            title: "История изменений рабочей области",
            description: Some(
                "Записывайте изменения файлов в каждом раунде задач для сравнения файлов по файлам.",
            ),
        }),
        "zh" => Some(PluginLocaleMeta {
            title: "工作区变更记录",
            description: Some("记录每轮任务的文件变化，供逐文件比较。"),
        }),
        _ => None,
    }
}

/// Snapshot, capture, and comparison bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Milliseconds one git command may run before the turn's record is abandoned.
    pub timeout_ms: u64,
    /// Bytes of git output retained per command.
    pub output_max_bytes: usize,
    /// Maximum files carried by one summary; `total` still reports the complete count.
    pub max_files: usize,
    /// Inclusive byte cap for capture and comparison blob reads.
    pub max_file_bytes: usize,
    /// Milliseconds a line comparison may run before whole-file replacement.
    pub diff_timeout_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timeout_ms: 30_000,
            output_max_bytes: 8 * 1024 * 1024,
            max_files: 500,
            max_file_bytes: 2 * 1024 * 1024,
            diff_timeout_ms: 100,
        }
    }
}

/// Validate with the same fail-loud rule and message shape as plugin load.
pub fn validate_config(config: &Config) -> Result<(), String> {
    for (field, value) in [
        ("timeoutMs", config.timeout_ms as usize),
        ("outputMaxBytes", config.output_max_bytes),
        ("maxFiles", config.max_files),
        ("maxFileBytes", config.max_file_bytes),
        ("diffTimeoutMs", config.diff_timeout_ms as usize),
    ] {
        if value < 1 {
            return Err(format!(
                "workspace-changes requires a positive integer {field}"
            ));
        }
    }
    Ok(())
}

/// Session-header facts used by top-level-turn eligibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHeaderFacts {
    pub cwd: Option<String>,
    pub origin: Option<String>,
    pub delegation_depth: Option<u64>,
}

/// The original directory of a summarized session: a top-level session with a recorded directory.
pub fn eligible(session: &SessionHeaderFacts) -> Option<String> {
    if session.origin.as_deref() == Some("subagent") || session.delegation_depth.unwrap_or(0) > 0 {
        return None;
    }
    session.cwd.clone()
}

fn executable_candidate(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Resolve an executable on `PATH` without shell interpretation.
pub fn resolve_executable(name: &str) -> Option<String> {
    if name.contains(std::path::MAIN_SEPARATOR) && executable_candidate(Path::new(name)) {
        return Some(name.to_string());
    }
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        if executable_candidate(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
        #[cfg(windows)]
        for extension in ["exe", "cmd", "bat"] {
            let candidate = directory.join(format!("{name}.{extension}"));
            if executable_candidate(&candidate) {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Resolve the git executable once, applying the macOS Xcode-stub probe.
pub async fn resolve_git(signal: &Cancellation) -> Option<String> {
    let executable = resolve_executable("git")?;
    if !cfg!(target_os = "macos") || executable != "/usr/bin/git" {
        return Some(executable);
    }
    let home = std::env::var_os("HOME")
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());
    let mut child = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .current_dir(home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut wait = Box::pin(child.wait());
    let exited = tokio::select! {
        result = &mut wait => result.ok(),
        () = signal.cancelled() => {
            drop(wait);
            let _ = child.start_kill();
            let _ = child.wait().await;
            None
        }
    }?;
    (exited.code() == Some(0)).then_some(executable)
}

/// Construct the native runner with plugin-configured bounds.
pub fn git_runner(executable: impl Into<String>, config: &Config) -> GitRunner {
    GitRunner::new(
        executable,
        GitLimits {
            timeout_ms: config.timeout_ms,
            output_max_bytes: config.output_max_bytes,
        },
    )
}

/// Native dependencies needed to construct the plugin recorder environment.
pub struct ApplyDependencies {
    /// Directory that receives each session's temporary directory.
    pub temp_root: String,
    /// Failure reporter corresponding to the host logger warning sink.
    pub warn: Arc<dyn Fn(String) + Send + Sync>,
    /// Informational reporter used once when git is unavailable.
    pub info: Arc<dyn Fn(String) + Send + Sync>,
}

/// Lazily resolves and caches the plugin's git runner on first repository use.
struct NativeGitResolver {
    config: Config,
    signal: Cancellation,
    info: Arc<dyn Fn(String) + Send + Sync>,
    cell: tokio::sync::OnceCell<Option<Arc<GitRunner>>>,
}

#[async_trait]
impl GitResolver for NativeGitResolver {
    async fn resolve(&self) -> Option<Arc<GitRunner>> {
        self.cell
            .get_or_init(|| async {
                let Some(executable) = resolve_git(&self.signal).await else {
                    (self.info)("workspace-changes: git is unavailable; only file-tool edits are summarized".to_string());
                    return None;
                };
                Some(Arc::new(git_runner(executable, &self.config)))
            })
            .await
            .clone()
    }
}

/// Construct the plugin service registry after validating configuration.
///
/// Git resolution is lazy and cached exactly like the TypeScript plugin's shared
/// promise. The returned registry is the service object plus the event-wiring
/// surface: host integration calls its turn/session/fs methods at the same
/// commit points as the TypeScript cordis listeners documented on each method.
pub async fn apply(
    config: &Config,
    dependencies: ApplyDependencies,
    signal: &Cancellation,
) -> Result<WorkspaceChangesRegistry, String> {
    validate_config(config)?;
    let resolver = NativeGitResolver {
        config: *config,
        signal: signal.clone(),
        info: dependencies.info,
        cell: tokio::sync::OnceCell::new(),
    };
    Ok(WorkspaceChangesRegistry::new(RecorderEnvironment {
        git: GitSource::Lazy(Arc::new(resolver)),
        temp_root: dependencies.temp_root,
        max_files: config.max_files,
        max_file_bytes: config.max_file_bytes,
        diff_timeout_ms: config.diff_timeout_ms,
        warn: dependencies.warn,
    }))
}

/// Construct the registry around an already resolved runner, useful for tests
/// and for an integration that owns executable resolution itself.
pub fn apply_with_git(
    config: &Config,
    git: Option<Arc<GitRunner>>,
    temp_root: String,
    warn: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<WorkspaceChangesRegistry, String> {
    validate_config(config)?;
    Ok(WorkspaceChangesRegistry::new(RecorderEnvironment {
        git: GitSource::Ready(git),
        temp_root,
        max_files: config.max_files,
        max_file_bytes: config.max_file_bytes,
        diff_timeout_ms: config.diff_timeout_ms,
        warn,
    }))
}

/// Service contract serving summaries and file comparisons for live sessions.
#[async_trait]
pub trait WorkspaceChanges: Send + Sync {
    /// The summary announced by one `workspace/changes` event.
    fn summary(&self, session_id: &str, seq: u64) -> Option<WorkspaceChangesSummary>;

    /// Compare one listed file's contents at turn start and turn end.
    async fn diff(
        &self,
        session_id: &str,
        seq: u64,
        index: usize,
        signal: &Cancellation,
    ) -> Result<Option<WorkspaceFileDiff>, RecorderError>;
}

/// Native registry backing the `workspaceChanges` service.
///
/// Session ids are opaque strings at this boundary; the integration layer maps
/// the branded session id without changing lookup behavior. Execution ids are
/// likewise opaque host-owned handles corresponding to the TypeScript
/// `WeakMap<object, TurnRecorder>` key.
pub struct WorkspaceChangesRegistry {
    env: RecorderEnvironment,
    recorders: RwLock<HashMap<String, Arc<TurnRecorder>>>,
    mutations: RwLock<HashMap<u64, String>>,
}

impl WorkspaceChangesRegistry {
    pub fn new(env: RecorderEnvironment) -> Self {
        Self {
            env,
            recorders: RwLock::new(HashMap::new()),
            mutations: RwLock::new(HashMap::new()),
        }
    }

    /// The recorder for one session, creating it when absent.
    pub fn recorder_for(
        &self,
        session_id: impl Into<String>,
        original_cwd: impl Into<String>,
        current_cwd: Option<String>,
        emitter: Arc<dyn WorkspaceChangeEmitter>,
    ) -> Arc<TurnRecorder> {
        let session_id = session_id.into();
        if let Some(recorder) = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(&session_id)
        {
            return recorder.clone();
        }
        let mut recorders = self
            .recorders
            .write()
            .expect("workspace registry lock poisoned");
        if let Some(recorder) = recorders.get(&session_id) {
            return recorder.clone();
        }
        // The session's directory now; workspace-root/change events report later moves.
        let cwd = current_cwd.unwrap_or_else(|| original_cwd.into());
        let recorder = Arc::new(TurnRecorder::new(cwd, self.env.clone(), emitter));
        recorders.insert(session_id, recorder.clone());
        recorder
    }

    /// Handle `turn/start` with the same top-level-session eligibility rule.
    pub fn turn_start(
        &self,
        session_id: impl Into<String>,
        header: &SessionHeaderFacts,
        current_cwd: Option<String>,
        turn: u64,
        emitter: Arc<dyn WorkspaceChangeEmitter>,
    ) {
        let Some(original) = eligible(header) else {
            return;
        };
        self.recorder_for(session_id, original, current_cwd, emitter)
            .start(turn);
    }

    /// Handle `workspace-root/change`.
    pub fn workspace_root_changed(&self, session_id: &str, cwd: impl Into<String>) {
        if let Some(recorder) = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)
        {
            recorder.move_to(cwd);
        }
    }

    /// Handle `tool/result`.
    pub fn observe_tool_result(&self, session_id: &str, turn: u64, seq: i64) {
        if let Some(recorder) = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)
        {
            recorder.observe(turn, seq);
        }
    }

    /// Handle `turn/end`.
    pub fn turn_end(&self, session_id: &str, turn: u64) {
        if let Some(recorder) = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)
        {
            recorder.end(turn);
        }
    }

    /// Handle `agent/turn-stopping`.
    pub async fn turn_stopping(&self, session_id: &str, turn: u64) {
        let recorder = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)
            .cloned();
        if let Some(recorder) = recorder {
            recorder.stopping(turn).await;
        }
    }

    /// Handle `tools/pre-execute`: associate the opaque execution handle and wait for pending recorder work.
    pub async fn pre_execute(&self, session_id: &str, execution_id: u64) {
        let exists = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .contains_key(session_id);
        if exists {
            self.mutations
                .write()
                .expect("workspace mutations lock poisoned")
                .insert(execution_id, session_id.to_string());
            let recorder = self
                .recorders
                .read()
                .expect("workspace registry lock poisoned")
                .get(session_id)
                .cloned();
            if let Some(recorder) = recorder {
                recorder.settled().await;
            }
        }
    }

    /// Handle a filesystem write/edit/delete intent after the next listener resolves.
    pub async fn capture_intent(&self, execution_id: u64, process_path: String) {
        let session_id = self
            .mutations
            .read()
            .expect("workspace mutations lock poisoned")
            .get(&execution_id)
            .cloned();
        let Some(session_id) = session_id else { return };
        let recorder = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(&session_id)
            .cloned();
        if let Some(recorder) = recorder {
            recorder.capture(process_path);
            recorder.settled().await;
        }
    }

    /// The summary announced by one `workspace/changes` event.
    pub fn summary(&self, session_id: &str, seq: u64) -> Option<WorkspaceChangesSummary> {
        self.recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)?
            .summary(seq)
    }

    /// Compare one listed file's contents at turn start and turn end.
    pub async fn diff(
        &self,
        session_id: &str,
        seq: u64,
        index: usize,
        signal: &Cancellation,
    ) -> Result<Option<WorkspaceFileDiff>, RecorderError> {
        let recorder = self
            .recorders
            .read()
            .expect("workspace registry lock poisoned")
            .get(session_id)
            .cloned();
        let Some(recorder) = recorder else {
            return Ok(None);
        };
        recorder.diff(seq, index, signal).await
    }

    /// Dispose one session's recorder and forget its records.
    pub async fn dispose_session(&self, session_id: &str) {
        let recorder = self
            .recorders
            .write()
            .expect("workspace registry lock poisoned")
            .remove(session_id);
        if let Some(recorder) = recorder {
            recorder.dispose().await;
        }
    }

    /// Dispose every recorder during plugin teardown.
    pub async fn dispose_all(&self) {
        let recorders: Vec<Arc<TurnRecorder>> = self
            .recorders
            .write()
            .expect("workspace registry lock poisoned")
            .drain()
            .map(|(_, recorder)| recorder)
            .collect();
        dsh_prelude::futures::future::join_all(recorders.iter().map(|recorder| recorder.dispose()))
            .await;
        self.mutations
            .write()
            .expect("workspace mutations lock poisoned")
            .clear();
    }
}

#[async_trait]
impl WorkspaceChanges for WorkspaceChangesRegistry {
    fn summary(&self, session_id: &str, seq: u64) -> Option<WorkspaceChangesSummary> {
        WorkspaceChangesRegistry::summary(self, session_id, seq)
    }

    async fn diff(
        &self,
        session_id: &str,
        seq: u64,
        index: usize,
        signal: &Cancellation,
    ) -> Result<Option<WorkspaceFileDiff>, RecorderError> {
        WorkspaceChangesRegistry::diff(self, session_id, seq, index, signal).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_validation_match_the_source() {
        let config = Config::default();
        assert_eq!(config.timeout_ms, 30_000);
        assert_eq!(config.output_max_bytes, 8 * 1024 * 1024);
        assert_eq!(config.max_files, 500);
        assert_eq!(config.max_file_bytes, 2 * 1024 * 1024);
        assert_eq!(config.diff_timeout_ms, 100);
        validate_config(&config).unwrap();
        let invalid = Config {
            max_files: 0,
            ..config
        };
        assert_eq!(
            validate_config(&invalid).unwrap_err(),
            "workspace-changes requires a positive integer maxFiles"
        );
    }

    #[test]
    fn eligibility_excludes_subagents_and_delegated_sessions() {
        let top = SessionHeaderFacts {
            cwd: Some("/repo".into()),
            origin: None,
            delegation_depth: None,
        };
        assert_eq!(eligible(&top), Some("/repo".into()));
        let subagent = SessionHeaderFacts {
            origin: Some("subagent".into()),
            ..top.clone()
        };
        assert_eq!(eligible(&subagent), None);
        let delegated = SessionHeaderFacts {
            delegation_depth: Some(1),
            ..top
        };
        assert_eq!(eligible(&delegated), None);
    }
    #[test]
    fn locale_metadata_is_exact() {
        assert_eq!(locale_meta("en").unwrap().title, "workspace-changes");
        assert_eq!(locale_meta("zh").unwrap().title, "工作区变更记录");
        assert!(
            locale_meta("de")
                .unwrap()
                .description
                .unwrap()
                .contains("Dateiänderungen")
        );
        assert!(locale_meta("missing").is_none());
    }
}
