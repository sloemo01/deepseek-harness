//! Behavior tests ported from the oracle `tests/working-directory.spec.ts` and
//! `tests/stored-changes.spec.ts`, plus projection-fold unit coverage.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::sync::oneshot;

use super::cancel::CancellationToken;
use super::error::{HarnessError, WorkingDirectoryErrorCode};
use super::facades::{
    AccessRequest, AgentFacade, FsFacade, FsFileType, FsInfo, FsTarget, SessionEventSnapshot,
    SessionFacade,
};
use super::projection::{fold_working_directory, validate_directory_state};
use super::service::{
    AssemblyContextEntry, WORKING_DIRECTORY_CONTEXT_NAME, WorkingDirectoryConfig,
    WorkingDirectoryService, reconcile_assembly_contexts,
};

// ---------------------------------------------------------------------------
// Test filesystem backend (a host-local `FsFacade` over the real filesystem,
// mirroring `@deepseek-ai/dsh-fs-local` semantics the oracle tests exercise).
// ---------------------------------------------------------------------------

/// Node `path.resolve` semantics: lexical join against `cwd` for relative
/// paths, `.`/`..` resolved lexically, clamped at the filesystem root.
fn lexical_resolve(path: &str, cwd: Option<&str>) -> PathBuf {
    let joined: PathBuf = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        match cwd {
            Some(cwd) => Path::new(cwd).join(path),
            None => PathBuf::from(path),
        }
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

type StatHook = Box<dyn Fn(FsTarget, CancellationToken) -> BoxFuture<'static, ()> + Send + Sync>;

/// Host-local test backend with an injectable one-shot stat probe, mirroring
/// the `vi.spyOn(ctx.fs, 'stat')` probes of the oracle tests.
struct TestFs {
    stat_hook: Mutex<Option<StatHook>>,
}

impl TestFs {
    fn new() -> Self {
        Self {
            stat_hook: Mutex::new(None),
        }
    }

    fn probe_stat(
        &self,
        hook: impl Fn(FsTarget, CancellationToken) -> BoxFuture<'static, ()> + Send + Sync + 'static,
    ) {
        *self.stat_hook.lock().unwrap() = Some(Box::new(hook));
    }
}

#[async_trait]
impl FsFacade for TestFs {
    async fn resolve(
        &self,
        path: &str,
        cwd: Option<&str>,
        _signal: &CancellationToken,
    ) -> Result<FsTarget, HarnessError> {
        Ok(FsTarget::brand(
            lexical_resolve(path, cwd).to_string_lossy().into_owned(),
        ))
    }

    async fn stat(
        &self,
        target: &FsTarget,
        signal: &CancellationToken,
    ) -> Result<Option<FsInfo>, HarnessError> {
        let hook = self.stat_hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook(target.clone(), signal.clone()).await;
        }
        let path = Path::new(target.identity());
        match std::fs::metadata(path) {
            Ok(metadata) => {
                let file_type = if metadata.is_dir() {
                    FsFileType::Directory
                } else if metadata.is_file() {
                    FsFileType::File
                } else {
                    FsFileType::Other
                };
                Ok(Some(FsInfo { file_type }))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(HarnessError::plain(format!(
                "working-directory test fs stat failed: {error}"
            ))),
        }
    }

    fn process_path(&self, target: &FsTarget) -> String {
        std::fs::canonicalize(target.identity())
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| target.identity().to_string())
    }
}

// ---------------------------------------------------------------------------
// Test Session/Agent facades.
// ---------------------------------------------------------------------------

struct TestSession {
    id: String,
    header_cwd: Option<String>,
    events: Mutex<Vec<SessionEventSnapshot>>,
}

impl TestSession {
    fn new(id: &str, header_cwd: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_string(),
            header_cwd,
            events: Mutex::new(Vec::new()),
        })
    }

    fn seeded(
        id: &str,
        header_cwd: Option<String>,
        events: Vec<SessionEventSnapshot>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_string(),
            header_cwd,
            events: Mutex::new(events),
        })
    }

    fn events_of_type(&self, type_: &str) -> Vec<SessionEventSnapshot> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.type_ == type_)
            .cloned()
            .collect()
    }
}

impl SessionFacade for TestSession {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn header_cwd(&self) -> Option<String> {
        self.header_cwd.clone()
    }

    fn snapshot_events(&self) -> Vec<SessionEventSnapshot> {
        self.events.lock().unwrap().clone()
    }

    fn append(&self, event_type: &str, data: Value) -> Result<(), HarnessError> {
        self.events.lock().unwrap().push(SessionEventSnapshot {
            type_: event_type.to_string(),
            data,
        });
        Ok(())
    }
}

struct TestAgent {
    session: Arc<TestSession>,
    active: AtomicBool,
    inbox: Mutex<Vec<(String, String)>>,
    inject_failure: Mutex<Option<String>>,
}

impl TestAgent {
    fn new(session: Arc<TestSession>) -> Arc<Self> {
        Arc::new(Self {
            session,
            active: AtomicBool::new(true),
            inbox: Mutex::new(Vec::new()),
            inject_failure: Mutex::new(None),
        })
    }

    fn notices(&self) -> Vec<String> {
        self.inbox
            .lock()
            .unwrap()
            .iter()
            .map(|(text, _)| text.clone())
            .collect()
    }

    fn dispose(&self) {
        self.active.store(false, Ordering::SeqCst);
    }
}

impl AgentFacade for TestAgent {
    fn session(&self) -> Arc<dyn SessionFacade> {
        self.session.clone()
    }

    fn assert_active(&self) -> Result<(), HarnessError> {
        if self.active.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(HarnessError::plain("inactive context"))
        }
    }

    fn inject_user_message(&self, text: &str, source_kind: &str) -> Result<(), HarnessError> {
        if let Some(message) = self.inject_failure.lock().unwrap().take() {
            return Err(HarnessError::plain(message));
        }
        self.inbox
            .lock()
            .unwrap()
            .push((text.to_string(), source_kind.to_string()));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Fixture mirroring the oracle harness: canonical temp root, one agent.
// ---------------------------------------------------------------------------

struct Fixture {
    root: PathBuf,
    service: Arc<WorkingDirectoryService>,
    fs: Arc<TestFs>,
    agent: Arc<TestAgent>,
    session: Arc<TestSession>,
    warnings: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn root_str(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    fn child(&self, name: &str) -> String {
        self.root.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn launch(configure: impl FnOnce(&str) -> WorkingDirectoryConfig) -> Fixture {
    let unique = format!(
        "dsh-working-directory-test-{}-{}",
        std::process::id(),
        dsh_prelude::uuid::Uuid::new_v4()
    );
    let root = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let warnings: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let fs = Arc::new(TestFs::new());
    let root_str = root.to_string_lossy().into_owned();
    let config = configure(&root_str);
    let warn_sink = {
        let warnings = warnings.clone();
        Arc::new(move |message: &str| warnings.lock().unwrap().push(message.to_string()))
    };
    let launch_directory = root_str.clone();
    let service = WorkingDirectoryService::new(
        fs.clone(),
        config,
        move || launch_directory,
        Some(warn_sink),
    )
    .expect("service construction");
    let session = TestSession::new("directory-owner", Some(root_str));
    let agent = TestAgent::new(session.clone());
    Fixture {
        root,
        service,
        fs,
        agent,
        session,
        warnings,
    }
}

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap()
}

fn mkdir(path: &str) {
    std::fs::create_dir_all(path).unwrap();
}

fn dyn_session(session: &Arc<TestSession>) -> Arc<dyn SessionFacade> {
    session.clone()
}

fn agent_for(service_session: Arc<TestSession>) -> Arc<TestAgent> {
    TestAgent::new(service_session)
}

// ---------------------------------------------------------------------------
// Oracle tests.
// ---------------------------------------------------------------------------

#[dsh_prelude::tokio::test]
async fn keeps_origin_metadata_and_sessions_independent_while_logging_change() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    let sibling_session = TestSession::new("sibling", Some(fixture.root_str()));
    let result = fixture
        .service
        .set(fixture.agent.clone(), "child", None)
        .await
        .expect("set child");
    assert_eq!(result, fixture.child("child"));
    assert_eq!(
        fixture.service.get(&dyn_session(&fixture.session)),
        fixture.child("child")
    );
    assert_eq!(
        fixture.service.get(&dyn_session(&sibling_session)),
        fixture.root_str()
    );
    // The immutable Session header retains the original project.
    assert_eq!(fixture.session.header_cwd(), Some(fixture.root_str()));
    let changes = fixture.session.events_of_type("workspace-root/change");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].data, json!({ "cwd": fixture.child("child") }));
    assert_eq!(
        fixture.agent.notices(),
        vec![format!(
            "The working directory changed from {} to {}.",
            json_string(&fixture.root_str()),
            json_string(&fixture.child("child")),
        )]
    );
}

#[dsh_prelude::tokio::test]
async fn restores_directory_state_from_the_log() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    fixture
        .service
        .set(fixture.agent.clone(), fixture.child("child"), None)
        .await
        .unwrap();
    let restored = TestSession::seeded(
        "restored",
        Some(fixture.root_str()),
        fixture.session.snapshot_events(),
    );
    assert_eq!(
        fixture.service.get(&dyn_session(&restored)),
        fixture.child("child")
    );
}

#[dsh_prelude::tokio::test]
async fn serializes_concurrent_relative_changes_and_recovers_after_rejection() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("a/b"));
    let first = {
        let service = fixture.service.clone();
        let agent = fixture.agent.clone();
        dsh_prelude::tokio::spawn(async move { service.set(agent, "a", None).await })
    };
    // Yield so the first operation claims the chain position first, matching
    // the oracle's deterministic Promise.all ordering.
    dsh_prelude::tokio::task::yield_now().await;
    let second = fixture
        .service
        .set(fixture.agent.clone(), "b", None)
        .await
        .expect("set b relative to a");
    let first = first.await.unwrap().expect("set a");
    assert_eq!(first, fixture.child("a"));
    assert_eq!(second, fixture.child("a/b"));
    let rejected = fixture
        .service
        .set(fixture.agent.clone(), "missing", None)
        .await;
    assert!(
        rejected
            .unwrap_err()
            .message
            .contains("directory does not exist")
    );
    assert_eq!(
        fixture
            .service
            .set(fixture.agent.clone(), "..", None)
            .await
            .unwrap(),
        fixture.child("a")
    );
}

#[dsh_prelude::tokio::test]
async fn returns_to_original_project_when_selected_directory_disappears() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    let child = fixture.child("temporary");
    mkdir(&child);
    fixture
        .service
        .set(fixture.agent.clone(), child.clone(), None)
        .await
        .unwrap();
    assert_eq!(fixture.agent.notices().len(), 1);
    std::fs::remove_dir_all(&child).unwrap();
    let restored = fixture
        .service
        .ensure(fixture.agent.clone(), None)
        .await
        .expect("ensure recovers");
    assert_eq!(restored, fixture.root_str());
    assert_eq!(
        fixture.agent.notices(),
        vec![
            format!(
                "The working directory changed from {} to {}.",
                json_string(&fixture.root_str()),
                json_string(&child),
            ),
            format!(
                "The working directory {} is unavailable. The working directory is now {}.",
                json_string(&child),
                json_string(&fixture.root_str()),
            ),
        ]
    );
}

#[dsh_prelude::tokio::test]
async fn reports_missing_original_project_and_permits_explicit_recovery() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    let origin = fixture.child("original");
    mkdir(&origin);
    let session = TestSession::new("removed-origin", Some(origin.clone()));
    let agent = agent_for(session);
    std::fs::remove_dir_all(&origin).unwrap();
    let error = fixture
        .service
        .ensure(agent.clone(), None)
        .await
        .expect_err("ensure rejects");
    assert_eq!(error.name, "WorkingDirectoryError");
    assert_eq!(error.code, "WORKING_DIRECTORY_UNAVAILABLE");
    assert!(error.message.contains("is also unavailable"));
    assert!(error.message.contains("directory does not exist"));
    // Exact oracle message shape: names both directories.
    assert_eq!(
        error.message,
        format!(
            "working-directory: directory does not exist: {}; the current working directory {} is also unavailable",
            json_string(&origin),
            json_string(&origin),
        )
    );
    assert_eq!(
        fixture
            .service
            .set(agent.clone(), fixture.root_str(), None)
            .await
            .unwrap(),
        fixture.root_str()
    );
}

#[dsh_prelude::tokio::test]
async fn rejects_files_empty_paths_and_cancelled_changes_without_state_change() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    std::fs::write(fixture.root.join("file"), "").unwrap();

    let error = fixture
        .service
        .set(fixture.agent.clone(), "file", None)
        .await
        .expect_err("file rejected");
    assert_eq!(error.name, "WorkingDirectoryError");
    assert_eq!(error.code, "WORKING_DIRECTORY_NOT_FOUND");
    assert_eq!(
        error.message,
        format!(
            "working-directory: directory does not exist: {}",
            json_string("file")
        )
    );

    let error = fixture
        .service
        .set(fixture.agent.clone(), "", None)
        .await
        .expect_err("empty rejected");
    assert_eq!(error.name, "WorkingDirectoryError");
    assert_eq!(error.code, "WORKING_DIRECTORY_INVALID");
    assert_eq!(error.message, "working-directory: path must not be empty");

    let caller = CancellationToken::new();
    caller.abort(HarnessError::plain("cancelled directory change"));
    let error = fixture
        .service
        .set(fixture.agent.clone(), fixture.root_str(), Some(caller))
        .await
        .expect_err("cancelled rejected");
    // The rejection is the caller's own abort reason, not a harness code.
    assert_eq!(error.message, "cancelled directory change");
    assert_eq!(
        fixture.service.get(&dyn_session(&fixture.session)),
        fixture.root_str()
    );
    assert!(
        fixture
            .session
            .events_of_type("workspace-root/change")
            .is_empty()
    );
}

#[dsh_prelude::tokio::test]
async fn keeps_unchanged_reads_and_changes_free_of_transition_notices() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    fixture
        .service
        .ensure(fixture.agent.clone(), None)
        .await
        .unwrap();
    fixture
        .service
        .set(fixture.agent.clone(), fixture.root_str(), None)
        .await
        .unwrap();
    assert!(fixture.agent.notices().is_empty());
    // No state transition means no durable change events either.
    assert!(
        fixture
            .session
            .events_of_type("workspace-root/change")
            .is_empty()
    );
}

#[dsh_prelude::tokio::test]
async fn uses_and_records_launch_fallback_for_session_without_origin() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    let session = TestSession::new("without-origin", None);
    let agent = agent_for(session.clone());
    let fallback = fixture.service.default_directory().to_string();
    assert_eq!(
        fixture.service.ensure(agent.clone(), None).await.unwrap(),
        fallback
    );
    let changes = session.events_of_type("workspace-root/change");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].data, json!({ "cwd": fallback }));
    // Recording the fallback is not a transition: no notice.
    assert!(agent.notices().is_empty());
}

#[dsh_prelude::tokio::test]
async fn rejects_relative_deployment_default_before_accepting_sessions() {
    let fs = Arc::new(TestFs::new());
    let result = WorkingDirectoryService::new(
        fs,
        WorkingDirectoryConfig {
            default_directory: Some("relative/project".to_string()),
        },
        || "/unused".to_string(),
        None,
    );
    assert_eq!(
        result.err().expect("relative default rejected").message,
        "working-directory: defaultDirectory must be absolute"
    );
}

#[dsh_prelude::tokio::test]
async fn recovers_session_without_origin_to_configured_default() {
    let fixture = launch(|root| WorkingDirectoryConfig {
        default_directory: Some(root.to_string()),
    });
    let session = TestSession::new("fallback-recovery", None);
    let agent = agent_for(session.clone());
    let temporary = fixture.child("temporary");
    mkdir(&temporary);
    fixture
        .service
        .set(agent.clone(), temporary.clone(), None)
        .await
        .unwrap();
    assert_eq!(agent.notices().len(), 1);
    std::fs::remove_dir_all(&temporary).unwrap();
    assert_eq!(
        fixture.service.ensure(agent.clone(), None).await.unwrap(),
        fixture.root_str()
    );
    assert_eq!(session.header_cwd(), None);
    assert_eq!(
        agent.notices()[1],
        format!(
            "The working directory {} is unavailable. The working directory is now {}.",
            json_string(&temporary),
            json_string(&fixture.root_str()),
        )
    );
}

#[dsh_prelude::tokio::test]
async fn does_not_commit_cancelled_lookup_and_lets_queued_change_proceed() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("first"));
    mkdir(&fixture.child("second"));

    let (entered_tx, entered_rx) = oneshot::channel::<()>();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    fixture.fs.probe_stat(move |_target, _signal| {
        let entered_tx = entered_tx.clone();
        let release_rx = release_rx.clone();
        Box::pin(async move {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let rx = { release_rx.lock().unwrap().take() };
            if let Some(rx) = rx {
                let _ = rx.await;
            }
        })
    });

    let caller = CancellationToken::new();
    let service = fixture.service.clone();
    let agent = fixture.agent.clone();
    let caller_token = caller.clone();
    let cancelled =
        dsh_prelude::tokio::spawn(
            async move { service.set(agent, "first", Some(caller_token)).await },
        );

    entered_rx.await.expect("probe entered");
    let service = fixture.service.clone();
    let agent = fixture.agent.clone();
    let queued = dsh_prelude::tokio::spawn(async move { service.set(agent, "second", None).await });
    caller.abort(HarnessError::plain("cancelled while checking directory"));
    let _ = release_tx.send(());

    let error = cancelled.await.unwrap().expect_err("first cancelled");
    assert_eq!(error.message, "cancelled while checking directory");
    assert_eq!(
        queued.await.unwrap().expect("queued proceeds"),
        fixture.child("second")
    );
    let changes = fixture.session.events_of_type("workspace-root/change");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].data, json!({ "cwd": fixture.child("second") }));
    assert_eq!(fixture.agent.notices().len(), 1);
}

#[dsh_prelude::tokio::test]
async fn disposal_aborts_and_drains_pending_operations() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    let (entered_tx, entered_rx) = oneshot::channel::<CancellationToken>();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    fixture.fs.probe_stat(move |_target, signal| {
        let entered_tx = entered_tx.clone();
        let release_rx = release_rx.clone();
        Box::pin(async move {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(signal);
            }
            let rx = { release_rx.lock().unwrap().take() };
            if let Some(rx) = rx {
                let _ = rx.await;
            }
        })
    });

    let service = fixture.service.clone();
    let agent = fixture.agent.clone();
    let pending = dsh_prelude::tokio::spawn(async move { service.ensure(agent, None).await });

    let signal = entered_rx.await.expect("probe entered");
    let service = fixture.service.clone();
    let disposal = dsh_prelude::tokio::spawn(async move { service.dispose().await });
    dsh_prelude::tokio::task::yield_now().await;
    assert!(signal.is_aborted());
    // Disposal must not complete while the probe remains parked.
    let _ = release_tx.send(());
    let error = pending.await.unwrap().expect_err("pending aborted");
    assert_eq!(error.name, "WorkingDirectoryError");
    assert_eq!(error.code, "WORKING_DIRECTORY_UNAVAILABLE");
    assert_eq!(error.message, "working-directory service disposed");
    disposal.await.unwrap();
    assert!(
        fixture
            .session
            .events_of_type("workspace-root/change")
            .is_empty()
    );
    assert!(fixture.agent.notices().is_empty());

    let error = fixture
        .service
        .ensure(fixture.agent.clone(), None)
        .await
        .expect_err("post-disposal ensure rejects");
    assert_eq!(error.code, "WORKING_DIRECTORY_UNAVAILABLE");
    assert_eq!(error.message, "working-directory service disposed");
}

#[dsh_prelude::tokio::test]
async fn refuses_agent_disposed_during_inspection_without_publishing() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    let (entered_tx, entered_rx) = oneshot::channel::<()>();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    fixture.fs.probe_stat(move |_target, _signal| {
        let entered_tx = entered_tx.clone();
        let release_rx = release_rx.clone();
        Box::pin(async move {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let rx = { release_rx.lock().unwrap().take() };
            if let Some(rx) = rx {
                let _ = rx.await;
            }
        })
    });

    let service = fixture.service.clone();
    let agent = fixture.agent.clone();
    let pending = dsh_prelude::tokio::spawn(async move { service.set(agent, "child", None).await });
    entered_rx.await.expect("probe entered");
    fixture.agent.dispose();
    let _ = release_tx.send(());
    let error = pending.await.unwrap().expect_err("inactive fiber rejects");
    assert_eq!(error.message, "inactive context");
    assert!(
        fixture
            .session
            .events_of_type("workspace-root/change")
            .is_empty()
    );
    let error = fixture
        .service
        .ensure(fixture.agent.clone(), None)
        .await
        .expect_err("inactive fiber rejects ensure");
    assert_eq!(error.message, "inactive context");
}

#[dsh_prelude::tokio::test]
async fn returns_committed_state_and_warns_when_notice_cannot_queue() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    *fixture.agent.inject_failure.lock().unwrap() = Some("inbox unavailable".to_string());
    let result = fixture
        .service
        .set(fixture.agent.clone(), "child", None)
        .await
        .expect("set still resolves");
    assert_eq!(result, fixture.child("child"));
    assert_eq!(
        fixture.service.get(&dyn_session(&fixture.session)),
        fixture.child("child")
    );
    assert_eq!(
        fixture.warnings.lock().unwrap().as_slice(),
        &[format!(
            "working-directory: committed {}, but could not queue its notice: Error: inbox unavailable",
            json_string(&fixture.child("child")),
        )]
    );
    // Replay still observes the committed directory without an Agent.
    let restored = TestSession::seeded(
        "notice-failure-restored",
        Some(fixture.root_str()),
        fixture.session.snapshot_events(),
    );
    assert_eq!(
        fixture.service.context_text(&dyn_session(&restored)),
        format!(
            "Current working directory: {}.",
            json_string(&fixture.child("child"))
        )
    );
}

// ---------------------------------------------------------------------------
// Access waterfall coverage.
// ---------------------------------------------------------------------------

#[dsh_prelude::tokio::test]
async fn access_listener_rejection_fails_access_without_changing_state() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    let _dispose = fixture.service.on_access(std::sync::Arc::new(
        |_request: AccessRequest, _next: super::service::AccessChain| {
            Box::pin(async { Err(HarnessError::plain("checkout removal in progress")) })
        },
    ));
    let error = fixture
        .service
        .set(fixture.agent.clone(), "child", None)
        .await
        .expect_err("listener rejection propagates");
    assert_eq!(error.message, "checkout removal in progress");
    assert_eq!(
        fixture.service.get(&dyn_session(&fixture.session)),
        fixture.root_str()
    );
    assert!(
        fixture
            .session
            .events_of_type("workspace-root/change")
            .is_empty()
    );
}

#[dsh_prelude::tokio::test]
async fn access_listeners_run_in_order_around_validation() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    let order: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    for name in ["first", "second"] {
        let order = order.clone();
        let _dispose = fixture.service.on_access(std::sync::Arc::new(
            move |request: AccessRequest, next: super::service::AccessChain| {
                let order = order.clone();
                let name = name.to_string();
                Box::pin(async move {
                    order.lock().unwrap().push(format!(
                        "{name}:before:{}",
                        request.path.clone().unwrap_or_default()
                    ));
                    let result = next.next().await;
                    order.lock().unwrap().push(format!("{name}:after"));
                    result
                })
            },
        ));
    }
    fixture
        .service
        .set(fixture.agent.clone(), "child", None)
        .await
        .unwrap();
    assert_eq!(
        order.lock().unwrap().as_slice(),
        &[
            "first:before:child".to_string(),
            "second:before:child".to_string(),
            "second:after".to_string(),
            "first:after".to_string(),
        ]
    );
}

#[dsh_prelude::tokio::test]
async fn access_listener_disposal_removes_it() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    mkdir(&fixture.child("child"));
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = calls.clone();
    let dispose = fixture.service.on_access(std::sync::Arc::new(
        move |_request: AccessRequest, next: super::service::AccessChain| {
            calls_clone.fetch_add(1, Ordering::SeqCst);
            next.next()
        },
    ));
    dispose();
    fixture
        .service
        .set(fixture.agent.clone(), "child", None)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

// ---------------------------------------------------------------------------
// System-prompt reconciliation coverage (oracle assembly transform tests).
// ---------------------------------------------------------------------------

#[test]
fn reconciliation_reinserts_required_context_after_removal() {
    let mut contexts: Vec<AssemblyContextEntry> = vec![];
    reconcile_assembly_contexts(
        &mut contexts,
        "Current working directory: \"/root\".".to_string(),
    );
    assert_eq!(
        contexts,
        vec![AssemblyContextEntry {
            name: WORKING_DIRECTORY_CONTEXT_NAME.to_string(),
            text: "Current working directory: \"/root\".".to_string(),
            interpolate: false,
        }]
    );
}

#[test]
fn reconciliation_rewrites_outdated_text_and_forces_literal_rendering() {
    let mut contexts = vec![
        AssemblyContextEntry {
            name: "other".to_string(),
            text: "untouched".to_string(),
            interpolate: true,
        },
        AssemblyContextEntry {
            name: WORKING_DIRECTORY_CONTEXT_NAME.to_string(),
            text: "outdated directory".to_string(),
            interpolate: true,
        },
    ];
    let directory = "/tmp/{{project}}-{{unknown}}-{{malformed-name}}";
    reconcile_assembly_contexts(
        &mut contexts,
        format!("Current working directory: {}.", json_string(directory)),
    );
    assert_eq!(contexts.len(), 2);
    assert_eq!(contexts[0].name, "other");
    assert_eq!(contexts[0].text, "untouched");
    assert_eq!(
        contexts[1],
        AssemblyContextEntry {
            name: WORKING_DIRECTORY_CONTEXT_NAME.to_string(),
            text: format!("Current working directory: {}.", json_string(directory)),
            interpolate: false,
        }
    );
    // Literal rendering: the variable-looking directory text survives verbatim.
    assert!(contexts[1].text.contains("{{project}}"));
}

// ---------------------------------------------------------------------------
// Projection fold and schema coverage (stored-changes oracle tests).
// ---------------------------------------------------------------------------

#[test]
fn projection_fold_follows_workspace_root_changes_only() {
    let events = vec![
        SessionEventSnapshot {
            type_: "working-directory/change".to_string(),
            data: json!({ "cwd": "/deprecated-model-move" }),
        },
        SessionEventSnapshot {
            type_: "workspace-root/change".to_string(),
            data: json!({ "cwd": "/host-move" }),
        },
        SessionEventSnapshot {
            type_: "user-message".to_string(),
            data: json!({}),
        },
    ];
    // The deprecated model-move event never moves the directory.
    assert_eq!(
        fold_working_directory(Some("/original"), &events),
        Some("/host-move".to_string())
    );
    assert_eq!(
        fold_working_directory(Some("/original"), &[]),
        Some("/original".to_string())
    );
    assert_eq!(fold_working_directory(None, &[]), None);
    assert_eq!(
        fold_working_directory(None, &events[..1]),
        None,
        "deprecated events without origin record nothing"
    );
}

#[test]
fn projection_state_schema_is_nullable_nonempty_absolute() {
    assert_eq!(validate_directory_state(&Value::Null).unwrap(), None);
    assert_eq!(
        validate_directory_state(&json!("/absolute/dir")).unwrap(),
        Some("/absolute/dir".to_string())
    );
    assert!(validate_directory_state(&json!("")).is_err());
    assert!(validate_directory_state(&json!("relative/dir")).is_err());
    assert!(validate_directory_state(&json!(42)).is_err());
}

#[test]
fn error_codes_match_the_oracle_taxonomy() {
    assert_eq!(
        super::error::WORKING_DIRECTORY_ERROR_CODES,
        [
            "WORKING_DIRECTORY_INVALID",
            "WORKING_DIRECTORY_NOT_FOUND",
            "WORKING_DIRECTORY_UNAVAILABLE",
        ]
    );
    assert_eq!(
        WorkingDirectoryErrorCode::parse("WORKING_DIRECTORY_NOT_FOUND"),
        Some(WorkingDirectoryErrorCode::NotFound)
    );
    assert_eq!(WorkingDirectoryErrorCode::parse("RATE_LIMIT"), None);
}

// ---------------------------------------------------------------------------
// Stored-changes oracle spec: durable events replay exactly.
// ---------------------------------------------------------------------------

#[dsh_prelude::tokio::test]
async fn wire_observations_after_replay_without_agent_expose_committed_directory() {
    let fixture = launch(|_| WorkingDirectoryConfig::default());
    let directory = fixture.child("moved");
    mkdir(&directory);
    let without_origin = TestSession::new("wire-without-origin", None);
    // Sessions without origin metadata project null.
    assert_eq!(
        fold_working_directory(
            without_origin.header_cwd().as_deref(),
            &without_origin.snapshot_events()
        ),
        None
    );
    // Before any move, the projection is the original project.
    assert_eq!(
        fold_working_directory(
            fixture.session.header_cwd().as_deref(),
            &fixture.session.snapshot_events()
        ),
        Some(fixture.root_str())
    );
    fixture
        .service
        .set(fixture.agent.clone(), directory.clone(), None)
        .await
        .unwrap();
    let restored = TestSession::seeded(
        "wire-restored",
        Some(fixture.root_str()),
        fixture.session.snapshot_events(),
    );
    assert_eq!(
        fold_working_directory(
            restored.header_cwd().as_deref(),
            &restored.snapshot_events()
        ),
        Some(directory)
    );
    assert_eq!(restored.header_cwd(), Some(fixture.root_str()));
}
