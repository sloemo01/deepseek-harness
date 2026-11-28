//! Behavior tests for the present tool, mirroring the TypeScript oracle's
//! observable semantics: exact error names/codes/messages, validation order,
//! delivery capture, and the durable event commit rules.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_core::ids::ToolCallId;
use dsh_core_agent::{CancelCause, CancelSource, Cancellation};
use dsh_prelude::async_trait;
use serde_json::{Value, json};

use super::errors::{HarnessError, PresentFailure};
use super::facades::{PresentExecution, PresentFs, PresentSession};
use super::schema::render_output;
use super::tool::{Config, PresentTool};
use super::types::{
    FsEntryType, FsInfo, FsPathInfo, FsTarget, PresentArgs, PresentOutput, PresentedFile,
    TurnBoundary,
};

struct MockFs {
    /// Resolved-target types keyed by process path; absent means missing.
    entries: HashMap<String, FsEntryType>,
    /// Path-entry types reported by `lstat` before resolution. Falls back to
    /// `entries` so plain fixtures need only one map.
    lstat_overrides: HashMap<String, FsEntryType>,
}

impl MockFs {
    fn resolve_key(path: &str, cwd: &str) -> String {
        if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("{cwd}/{path}")
        }
    }
}

#[async_trait]
impl PresentFs for MockFs {
    async fn lstat(
        &self,
        path: &str,
        cwd: &str,
        _signal: &Cancellation,
    ) -> Result<Option<FsPathInfo>, HarnessError> {
        let key = Self::resolve_key(path, cwd);
        let entry_type = self
            .lstat_overrides
            .get(&key)
            .or_else(|| self.entries.get(&key))
            .copied();
        Ok(entry_type.map(|entry_type| FsPathInfo { entry_type }))
    }

    async fn resolve(
        &self,
        path: &str,
        cwd: &str,
        _signal: &Cancellation,
    ) -> Result<FsTarget, HarnessError> {
        let key = Self::resolve_key(path, cwd);
        Ok(FsTarget {
            target_key: key.clone(),
            display_path: key,
        })
    }

    async fn stat(
        &self,
        target: &FsTarget,
        _signal: &Cancellation,
    ) -> Result<Option<FsInfo>, HarnessError> {
        Ok(self
            .entries
            .get(&target.target_key)
            .copied()
            .map(|entry_type| FsInfo { entry_type }))
    }

    fn process_path(&self, target: &FsTarget) -> String {
        target.target_key.clone()
    }
}

struct MockSession {
    boundary: TurnBoundary,
    appended: Mutex<Vec<(String, Value)>>,
}

impl PresentSession for MockSession {
    fn turn_boundary(&self) -> TurnBoundary {
        self.boundary
    }

    fn append(&self, event: &str, data: Value) {
        self.appended
            .lock()
            .expect("appended poisoned")
            .push((event.to_owned(), data));
    }
}

struct MockExec {
    session: Option<Arc<MockSession>>,
    call_id: ToolCallId,
    signal: Cancellation,
    cwd: String,
}

#[async_trait]
impl PresentExecution for MockExec {
    fn session(&self) -> Option<Arc<dyn PresentSession>> {
        self.session
            .as_ref()
            .map(|session| session.clone() as Arc<dyn PresentSession>)
    }

    fn call_id(&self) -> &ToolCallId {
        &self.call_id
    }

    fn signal(&self) -> &Cancellation {
        &self.signal
    }

    async fn ensure_working_directory(&self) -> Result<String, HarnessError> {
        Ok(self.cwd.clone())
    }
}

fn fixture(
    files: Vec<PresentedFile>,
) -> (
    PresentTool,
    MockFs,
    MockExec,
    Arc<MockSession>,
    CancelSource,
) {
    let tool = PresentTool::new(Config::default()).expect("default config is valid");
    let entries = files
        .iter()
        .map(|file| (file.path.clone(), FsEntryType::File))
        .collect();
    let fs = MockFs {
        entries,
        lstat_overrides: HashMap::new(),
    };
    let session = Arc::new(MockSession {
        boundary: TurnBoundary {
            open_turn_start_seq: Some(7),
            last_turn: 3,
        },
        appended: Mutex::new(Vec::new()),
    });
    let (source, signal) = CancelSource::new();
    let exec = MockExec {
        session: Some(session.clone()),
        call_id: ToolCallId::from("call-1"),
        signal,
        cwd: "/work".to_owned(),
    };
    (tool, fs, exec, session, source)
}

fn args(paths: &[&str]) -> PresentArgs {
    PresentArgs {
        files: paths
            .iter()
            .map(|path| PresentedFile {
                path: (*path).to_owned(),
                description: None,
            })
            .collect(),
    }
}

#[test]
fn config_validation_rejects_zero_and_preserves_message() {
    assert_eq!(
        PresentTool::new(Config { max_files: 0 }).err(),
        Some("present requires a positive integer maxFiles".to_owned())
    );
    assert!(PresentTool::new(Config { max_files: 1 }).is_ok());
    assert_eq!(Config::default().max_files, 8);
}

#[test]
fn config_deserializes_camel_case_and_defaults() {
    let config: Config = serde_json::from_value(json!({})).expect("defaults apply");
    assert_eq!(config.max_files, 8);
    let config: Config = serde_json::from_value(json!({ "maxFiles": 3 })).expect("camelCase key");
    assert_eq!(config.max_files, 3);
}

#[tokio::test]
async fn execute_requires_agent_session() {
    let (tool, fs, mut exec, _session, _source) = fixture(vec![]);
    exec.session = None;
    let failure = tool
        .execute(args(&["/work/a.txt"]), &exec, &fs)
        .await
        .expect_err("no agent");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.name.as_deref(), Some("ToolContextUnavailableError"));
    assert_eq!(error.code.as_deref(), Some("TOOL_CONTEXT_UNAVAILABLE"));
    assert_eq!(error.message, "present requires an agent Session");
}

#[tokio::test]
async fn execute_requires_open_turn() {
    let (tool, fs, exec, session, _source) = fixture(vec![]);
    session.appended.lock().expect("appended poisoned").clear();
    // No open turn: mutate through interior state by rebuilding the session.
    let closed = Arc::new(MockSession {
        boundary: TurnBoundary {
            open_turn_start_seq: None,
            last_turn: 3,
        },
        appended: Mutex::new(Vec::new()),
    });
    let exec = MockExec {
        session: Some(closed),
        ..exec
    };
    let failure = tool
        .execute(args(&["/work/a.txt"]), &exec, &fs)
        .await
        .expect_err("no open turn");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.message, "present requires an open turn");
}

#[tokio::test]
async fn execute_enforces_file_count() {
    let (tool, fs, exec, _session, _source) = fixture(vec![]);
    let failure = tool
        .execute(args(&[]), &exec, &fs)
        .await
        .expect_err("empty files");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.name.as_deref(), Some("ToolArgsError"));
    assert_eq!(error.code.as_deref(), Some("INVALID_ARGS"));
    assert_eq!(
        error.message,
        "invalid arguments: present accepts 1 to 8 files"
    );

    let many: Vec<&str> = (0..9).map(|_| "/work/a.txt").collect();
    let failure = tool
        .execute(args(&many), &exec, &fs)
        .await
        .expect_err("too many files");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(
        error.message,
        "invalid arguments: present accepts 1 to 8 files"
    );
}

#[tokio::test]
async fn execute_rejects_blank_paths() {
    let (tool, fs, exec, _session, _source) = fixture(vec![]);
    for blank in ["", "   ", "\t\n"] {
        let failure = tool
            .execute(args(&[blank]), &exec, &fs)
            .await
            .expect_err("blank path");
        let PresentFailure::Harness(error) = failure else {
            panic!("expected harness error");
        };
        assert_eq!(
            error.message,
            "invalid arguments: present requires a non-empty file path"
        );
    }
}

#[tokio::test]
async fn lstat_non_file_rejects_before_resolution() {
    let (tool, mut fs, exec, _session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/dir".to_owned(), FsEntryType::Directory);
    let failure = tool
        .execute(args(&["dir"]), &exec, &fs)
        .await
        .expect_err("directory");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.name.as_deref(), Some("FsError"));
    assert_eq!(error.code.as_deref(), Some("FS_NOT_REGULAR_FILE"));
    assert_eq!(error.message, "Cannot present dir: not a regular file");
}

#[tokio::test]
async fn lstat_symlink_rejects_even_when_target_is_file() {
    let (tool, mut fs, exec, _session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/link".to_owned(), FsEntryType::File);
    fs.lstat_overrides
        .insert("/work/link".to_owned(), FsEntryType::Symlink);
    let failure = tool
        .execute(args(&["link"]), &exec, &fs)
        .await
        .expect_err("symlink");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.code.as_deref(), Some("FS_NOT_REGULAR_FILE"));
}

#[tokio::test]
async fn stat_missing_reports_not_found_with_exact_message() {
    let (tool, fs, exec, _session, _source) = fixture(vec![]);
    let failure = tool
        .execute(args(&["missing.txt"]), &exec, &fs)
        .await
        .expect_err("missing");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.code.as_deref(), Some("FS_NOT_FOUND"));
    assert_eq!(
        error.message,
        "Cannot present missing.txt: file not found. Check the path, create the file if needed, and retry."
    );
}

#[tokio::test]
async fn stat_non_file_rejects_after_resolution() {
    // lstat reports nothing (absent path entry), but the resolved target is a
    // directory: the second check is what rejects.
    let (tool, mut fs, exec, _session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/other".to_owned(), FsEntryType::Other);
    fs.lstat_overrides
        .insert("/work/other".to_owned(), FsEntryType::File);
    let failure = tool
        .execute(args(&["other"]), &exec, &fs)
        .await
        .expect_err("not regular");
    let PresentFailure::Harness(error) = failure else {
        panic!("expected harness error");
    };
    assert_eq!(error.code.as_deref(), Some("FS_NOT_REGULAR_FILE"));
}

#[tokio::test]
async fn success_processes_paths_preserves_order_and_description() {
    let (tool, mut fs, exec, _session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/a.txt".to_owned(), FsEntryType::File);
    fs.entries
        .insert("/work/b.txt".to_owned(), FsEntryType::File);
    let mut input = args(&["a.txt", "b.txt"]);
    input.files[1].description = Some("the deck".to_owned());
    let output = tool.execute(input, &exec, &fs).await.expect("success");
    assert_eq!(
        output,
        PresentOutput {
            turn: 3,
            files: vec![
                PresentedFile {
                    path: "/work/a.txt".to_owned(),
                    description: None,
                },
                PresentedFile {
                    path: "/work/b.txt".to_owned(),
                    description: Some("the deck".to_owned()),
                },
            ],
        }
    );
    // Output JSON shape: `turn` then `files`; `description` absent when unset.
    let value = serde_json::to_value(&output).expect("serialize");
    assert_eq!(
        value,
        json!({
            "turn": 3,
            "files": [
                { "path": "/work/a.txt" },
                { "path": "/work/b.txt", "description": "the deck" },
            ],
        })
    );
}

#[tokio::test]
async fn render_joins_presented_lines() {
    let (tool, mut fs, exec, _session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/a.txt".to_owned(), FsEntryType::File);
    fs.entries
        .insert("/work/b.txt".to_owned(), FsEntryType::File);
    let output = tool
        .execute(args(&["a.txt", "b.txt"]), &exec, &fs)
        .await
        .expect("success");
    let blocks = render_output(&output);
    assert_eq!(blocks.len(), 1);
    let super::schema::ContentBlock::Text { text } = &blocks[0];
    assert_eq!(text, "Presented /work/a.txt\nPresented /work/b.txt");
}

#[tokio::test]
async fn successful_result_commits_durable_event() {
    let (tool, mut fs, exec, session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/a.txt".to_owned(), FsEntryType::File);
    tool.execute(args(&["a.txt"]), &exec, &fs)
        .await
        .expect("success");
    assert!(
        session
            .appended
            .lock()
            .expect("appended poisoned")
            .is_empty()
    );
    tool.on_tool_result(exec.call_id(), false);
    let appended = session.appended.lock().expect("appended poisoned");
    assert_eq!(appended.len(), 1);
    assert_eq!(appended[0].0, "deliverables/presented");
    assert_eq!(
        appended[0].1,
        json!({
            "turn": 3,
            "callId": "call-1",
            "files": [{ "path": "/work/a.txt" }],
        })
    );
}

#[tokio::test]
async fn error_result_drops_delivery_without_event() {
    let (tool, mut fs, exec, session, _source) = fixture(vec![]);
    fs.entries
        .insert("/work/a.txt".to_owned(), FsEntryType::File);
    tool.execute(args(&["a.txt"]), &exec, &fs)
        .await
        .expect("success");
    tool.on_tool_result(exec.call_id(), true);
    assert!(
        session
            .appended
            .lock()
            .expect("appended poisoned")
            .is_empty()
    );
    // The pending entry is consumed either way: a later success is a no-op.
    tool.on_tool_result(exec.call_id(), false);
    assert!(
        session
            .appended
            .lock()
            .expect("appended poisoned")
            .is_empty()
    );
}

#[tokio::test]
async fn unknown_result_is_a_noop() {
    let (tool, _fs, _exec, _session, _source) = fixture(vec![]);
    tool.on_tool_result(&ToolCallId::from("never-executed"), false);
}

#[tokio::test]
async fn abort_after_validation_fails_without_delivery() {
    let (tool, mut fs, exec, _session, source) = fixture(vec![]);
    fs.entries
        .insert("/work/a.txt".to_owned(), FsEntryType::File);
    source.cancel(CancelCause::User);
    let failure = tool
        .execute(args(&["a.txt"]), &exec, &fs)
        .await
        .expect_err("aborted");
    assert_eq!(failure, PresentFailure::Aborted);
    // Nothing was captured, so even a success result stays silent.
    tool.on_tool_result(exec.call_id(), false);
}

#[tokio::test]
async fn validation_precedes_working_directory_resolution() {
    // Argument validation happens before `ensure` in the TypeScript body, so a
    // bad call fails even when the working directory cannot resolve.
    struct FailingExec {
        inner: MockExec,
    }

    #[async_trait]
    impl PresentExecution for FailingExec {
        fn session(&self) -> Option<Arc<dyn PresentSession>> {
            self.inner.session()
        }

        fn call_id(&self) -> &ToolCallId {
            self.inner.call_id()
        }

        fn signal(&self) -> &Cancellation {
            self.inner.signal()
        }

        async fn ensure_working_directory(&self) -> Result<String, HarnessError> {
            panic!("ensure must not run for invalid arguments")
        }
    }

    let (tool, fs, exec, _session, _source) = fixture(vec![]);
    let exec = FailingExec { inner: exec };
    let failure = tool
        .execute(args(&[]), &exec, &fs)
        .await
        .expect_err("empty files");
    assert!(matches!(failure, PresentFailure::Harness(_)));
}

#[tokio::test]
async fn canonical_registry_composes_real_agent_delivery_and_result_observer() {
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::Agent;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_core_tools::units::u022a::ToolRegistry;
    use dsh_core_tools::units::u022b::{ToolExecutionInput, ToolSignal};

    let session = LiveSession::new(
        SessionHeader::new(SessionId::from("s-present"), 1),
        Vec::new(),
    )
    .unwrap();
    let agent = Agent::compose(session, AgentOptions::default()).unwrap();
    agent
        .append_event("turn/start", json!({ "turn": 1 }))
        .unwrap();

    let mut entries = HashMap::new();
    entries.insert("/workspace/report.pdf".to_owned(), FsEntryType::File);
    let fs = Arc::new(MockFs {
        entries,
        lstat_overrides: HashMap::new(),
    });
    let ensure: Arc<super::facades::EnsureWorkingDirectoryFn> =
        Arc::new(|_agent, _signal| Box::pin(async move { Ok("/workspace".to_owned()) }));
    let registry = ToolRegistry::new();
    let (registration, _tool) =
        super::facades::apply(&registry, fs, ensure, Config::default()).unwrap();

    let mut input = ToolExecutionInput::root(
        "call-present",
        "present",
        json!({"files":[{"path":"report.pdf","description":"Report"}]}),
        ToolSignal::new(),
    );
    input.agent = Some(agent.clone());
    let result = registry.execute_input(input).await;
    assert!(!result.is_error, "{:?}", result.error);
    assert_eq!(result.value.as_ref().unwrap()["turn"], json!(1));
    assert_eq!(
        result.value.as_ref().unwrap()["files"][0]["path"],
        json!("/workspace/report.pdf")
    );
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        let events = agent.session().events();
        if events.iter().any(|event| {
            event.kind == "deliverables/presented" && event.data["callId"] == json!("call-present")
        }) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "events: {events:?}");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    drop(registration);
    assert!(registry.get("present", None).is_none());
}
