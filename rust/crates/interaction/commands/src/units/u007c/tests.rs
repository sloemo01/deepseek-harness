//! Behavior tests mirroring the TypeScript package's executor contract.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use super::*;

struct TestLog {
    runs: Mutex<Vec<CommandRunEvent>>,
    dones: Mutex<Vec<CommandDoneEvent>>,
    fail_appends: bool,
}

impl CommandSessionLog for TestLog {
    fn append_command_run(&self, event: CommandRunEvent) -> Result<(), CommandLogError> {
        if self.fail_appends {
            return Err(CommandLogError("append failed".to_owned()));
        }
        self.runs.lock().unwrap().push(event);
        Ok(())
    }

    fn append_command_done(&self, event: CommandDoneEvent) -> Result<(), CommandLogError> {
        if self.fail_appends {
            return Err(CommandLogError("append failed".to_owned()));
        }
        self.dones.lock().unwrap().push(event);
        Ok(())
    }
}

struct TestAgent {
    scope: ScopeKey,
    log: Arc<TestLog>,
}

impl CommandAgent for TestAgent {
    fn scope_key(&self) -> ScopeKey {
        self.scope.clone()
    }

    fn session_log(&self) -> Arc<dyn CommandSessionLog> {
        self.log.clone()
    }
}

fn agent(scope: &str) -> (Arc<TestAgent>, Arc<TestLog>) {
    let log = Arc::new(TestLog {
        runs: Mutex::new(Vec::new()),
        dones: Mutex::new(Vec::new()),
        fail_appends: false,
    });
    (
        Arc::new(TestAgent {
            scope: ScopeKey::new(scope),
            log: log.clone(),
        }),
        log,
    )
}

struct StaticHandler {
    result: CommandResult,
}

#[async_trait]
impl CommandHandler for StaticHandler {
    async fn invoke(
        &self,
        _invocation: CommandInvocation,
    ) -> Result<CommandResult, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.result.clone())
    }
}

struct FailingHandler;

#[async_trait]
impl CommandHandler for FailingHandler {
    async fn invoke(
        &self,
        _invocation: CommandInvocation,
    ) -> Result<CommandResult, Box<dyn std::error::Error + Send + Sync>> {
        Err("handler exploded".into())
    }
}

struct CaptureHandler {
    seen: Mutex<Option<(String, Vec<CommandAttachmentBlock>)>>,
}

#[async_trait]
impl CommandHandler for CaptureHandler {
    async fn invoke(
        &self,
        invocation: CommandInvocation,
    ) -> Result<CommandResult, Box<dyn std::error::Error + Send + Sync>> {
        *self.seen.lock().unwrap() = Some((invocation.raw_input, invocation.attachments));
        Ok(CommandResult::Success {
            text: None,
            source_event_seq: None,
        })
    }
}

fn definition(name: &str, handler: Arc<dyn CommandHandler>) -> CommandDefinition {
    CommandDefinition {
        definition_id: None,
        name: name.to_owned(),
        description: "test command".to_owned(),
        input: None,
        record_input: None,
        handler,
    }
}

fn never_signal() -> AbortSignal {
    AbortController::new().1
}

#[test]
fn parse_command_exact_semantics() {
    assert!(parse_command("hello").is_none());
    assert!(parse_command("/").is_none());
    assert!(parse_command("/1abc").is_none());
    assert!(parse_command("/Abc").is_none());
    let dashed = parse_command("/abc-def x").unwrap();
    assert_eq!(dashed.name, "abc-def");
    let parsed = parse_command("/goal some input").unwrap();
    assert_eq!(parsed.name, "goal");
    // Separator whitespace is preserved verbatim in the raw input.
    assert_eq!(parsed.raw_input, " some input");
    let bare = parse_command("/plan").unwrap();
    assert_eq!(bare.raw_input, "");
    // A longer valid name parses whole; a non-whitespace suffix invalidates the line.
    assert_eq!(parse_command("/planx").unwrap().name, "planx");
    assert!(parse_command("/plan!rest").is_none());
    // Tab, LF, CR and space all terminate the name.
    for separator in ["\t", "\n", "\r"] {
        let parsed = parse_command(&format!("/plan{separator}rest")).unwrap();
        assert_eq!(parsed.name, "plan");
        assert_eq!(parsed.raw_input, format!("{separator}rest"));
    }
}

#[test]
fn registration_validation() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Error { text: "x".into() },
    });
    let error = runtime
        .register(definition("Bad-Name", handler.clone()), None)
        .unwrap_err();
    assert!(error.0.contains("must match /^[a-z][a-z0-9_-]*$/u"));
    let mut empty_description = definition("valid", handler.clone());
    empty_description.description = "   ".into();
    let error = runtime.register(empty_description, None).unwrap_err();
    assert_eq!(error.0, "command \"valid\" description must not be empty");
    let mut empty_hint = definition("valid", handler.clone());
    empty_hint.input = Some(CommandInputDescriptor {
        hint: " ".into(),
        attachments: None,
    });
    let error = runtime.register(empty_hint, None).unwrap_err();
    assert_eq!(error.0, "command \"valid\" input hint must not be empty");
}

#[test]
fn duplicate_registration_messages() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Error { text: "x".into() },
    });
    let _keep = runtime
        .register(definition("dup", handler.clone()), None)
        .unwrap();
    let error = runtime
        .register(definition("dup", handler.clone()), None)
        .unwrap_err();
    assert_eq!(
        error.0,
        "command \"dup\" is already registered (for a per-agent variant, mount a command-injected plugin under that agent's `agent.ctx`)"
    );
    let scope = ScopeKey::new("agent-1");
    let _scoped = runtime
        .register(definition("dup", handler.clone()), Some(scope.clone()))
        .unwrap();
    let error = runtime
        .register(definition("dup", handler.clone()), Some(scope.clone()))
        .unwrap_err();
    assert_eq!(
        error.0,
        "command \"dup\" is already registered in this scope"
    );
}

#[test]
fn scoped_shadowing_and_list_ordering() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Error { text: "x".into() },
    });
    let _z = runtime
        .register(definition("zeta", handler.clone()), None)
        .unwrap();
    let _a = runtime
        .register(definition("alpha", handler.clone()), None)
        .unwrap();
    let scope = ScopeKey::new("agent-1");
    let mut shadow = definition("alpha", handler.clone());
    shadow.description = "scoped shadow".into();
    let _s = runtime.register(shadow, Some(scope.clone())).unwrap();

    let global_list = runtime.list(None);
    assert_eq!(
        global_list
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta"]
    );
    let scoped_list = runtime.list(Some(&scope));
    let alpha = scoped_list.iter().find(|d| d.name == "alpha").unwrap();
    assert_eq!(alpha.description, "scoped shadow");
    // Disposal restores the global definition in the scoped view.
    drop(_s);
    let restored = runtime.list(Some(&scope));
    let alpha = restored.iter().find(|d| d.name == "alpha").unwrap();
    assert_eq!(alpha.description, "test command");
}

#[test]
fn disposal_notifies_and_unregisters() {
    let runtime = Arc::new(CommandRuntime::new());
    let count = Arc::new(AtomicU64::new(0));
    let count_clone = count.clone();
    let _listener = runtime.on_change(Arc::new(move || {
        count_clone.fetch_add(1, Ordering::Relaxed);
    }));
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Error { text: "x".into() },
    });
    let registration = runtime.register(definition("temp", handler), None).unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert!(runtime.find(None, "temp").is_some());
    drop(registration);
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert!(runtime.find(None, "temp").is_none());
}

#[tokio::test]
async fn execute_unknown_syntax_and_names_log_nothing() {
    let runtime = Arc::new(CommandRuntime::new());
    let (agent, log) = agent("a");
    let signal = never_signal();
    assert!(
        runtime
            .execute(agent.clone(), "not a command", &[], &signal)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        runtime
            .execute(agent.clone(), "/missing", &[], &signal)
            .await
            .unwrap()
            .is_none()
    );
    assert!(log.runs.lock().unwrap().is_empty());
    assert!(log.dones.lock().unwrap().is_empty());
}

#[tokio::test]
async fn execute_success_lifecycle() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: Some("done!".into()),
            source_event_seq: Some(7),
        },
    });
    let _registration = runtime.register(definition("goal", handler), None).unwrap();
    let (agent, log) = agent("a");
    let signal = never_signal();
    let execution = runtime
        .execute(agent, "/goal  some input", &[], &signal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        execution.result,
        CommandResult::Success {
            text: Some("done!".into()),
            source_event_seq: Some(7),
        }
    );
    assert!(execution.command_id.as_str().starts_with("cmd-"));
    let runs = log.runs.lock().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].name, "goal");
    assert_eq!(runs[0].args.as_deref(), Some("  some input"));
    assert_eq!(runs[0].command_id, execution.command_id);
    drop(runs);
    let dones = log.dones.lock().unwrap();
    assert_eq!(dones.len(), 1);
    assert_eq!(dones[0].kind, CommandDoneKind::Success);
    assert_eq!(dones[0].text.as_deref(), Some("done!"));
    assert_eq!(dones[0].source_event_seq, Some(7));
    assert_eq!(dones[0].command_id, execution.command_id);
}

#[tokio::test]
async fn execute_record_input_false_omits_args() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let mut def = definition("quiet", handler);
    def.record_input = Some(false);
    let _registration = runtime.register(def, None).unwrap();
    let (agent, log) = agent("a");
    let signal = never_signal();
    runtime
        .execute(agent, "/quiet secret", &[], &signal)
        .await
        .unwrap();
    assert_eq!(log.runs.lock().unwrap()[0].args, None);
}

#[tokio::test]
async fn thrown_handler_settles_error_and_propagates() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(FailingHandler);
    let _registration = runtime.register(definition("boom", handler), None).unwrap();
    let (agent, log) = agent("a");
    let signal = never_signal();
    let error = runtime
        .execute(agent, "/boom", &[], &signal)
        .await
        .unwrap_err();
    assert_eq!(error.message, "handler exploded");
    let dones = log.dones.lock().unwrap();
    assert_eq!(dones.len(), 1);
    assert_eq!(dones[0].kind, CommandDoneKind::Error);
    assert_eq!(dones[0].text.as_deref(), Some("handler exploded"));
}

#[tokio::test]
async fn invalid_handler_result_settles_thrown() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Error { text: "   ".into() },
    });
    let _registration = runtime.register(definition("bad", handler), None).unwrap();
    let (agent, log) = agent("a");
    let signal = never_signal();
    let error = runtime
        .execute(agent, "/bad", &[], &signal)
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        "command \"bad\" error text must be a non-empty string"
    );
    assert_eq!(log.dones.lock().unwrap()[0].kind, CommandDoneKind::Error);
}

#[tokio::test]
async fn pre_aborted_signal_rejects_before_logging() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let _registration = runtime.register(definition("goal", handler), None).unwrap();
    let (agent, log) = agent("a");
    let (controller, signal) = AbortController::new();
    controller.abort(Some("user cancelled".into()));
    let error = runtime
        .execute(agent, "/goal", &[], &signal)
        .await
        .unwrap_err();
    assert_eq!(error.message, "user cancelled");
    assert!(error.is_abort());
    assert!(log.runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn attachments_rejected_when_not_declared() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let _registration = runtime.register(definition("goal", handler), None).unwrap();
    let (agent, log) = agent("a");
    let signal = never_signal();
    let attachments = [CommandSubmitAttachment::File {
        receipt_id: "r1".into(),
    }];
    let execution = runtime
        .execute(agent, "/goal", &attachments, &signal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        execution.result,
        CommandResult::Error {
            text: "/goal does not accept attachments".into()
        }
    );
    assert_eq!(log.dones.lock().unwrap()[0].kind, CommandDoneKind::Error);
}

#[tokio::test]
async fn attachments_rejected_without_store() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let mut def = definition("goal", handler);
    def.input = Some(CommandInputDescriptor {
        hint: "input".into(),
        attachments: Some(true),
    });
    let _registration = runtime.register(def, None).unwrap();
    let (agent, _) = agent("a");
    let signal = never_signal();
    let attachments = [CommandSubmitAttachment::File {
        receipt_id: "r1".into(),
    }];
    let execution = runtime
        .execute(agent, "/goal", &attachments, &signal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        execution.result,
        CommandResult::Error {
            text: "/goal: attachments are unavailable because no attachment store is composed"
                .into()
        }
    );
}

struct NoopStore;

#[async_trait]
impl CommandAttachmentStore for NoopStore {
    async fn save_images(
        &self,
        inputs: Vec<SaveImageAttachment>,
    ) -> Result<Vec<ImageAttachmentRef>, AttachmentError> {
        Ok(inputs
            .into_iter()
            .map(|input| ImageAttachmentRef {
                attachment_id: "img-1".into(),
                media_type: input.media_type,
                bytes: input.data.len() as u64,
                width: 1,
                height: 1,
                name: input.name,
                original_dimensions: None,
            })
            .collect())
    }
}

#[tokio::test]
async fn admitted_attachments_reach_handler_in_order() {
    let runtime = Arc::new(CommandRuntime::new());
    runtime.set_attachment_store(Some(Arc::new(NoopStore)));
    let capture = Arc::new(CaptureHandler {
        seen: Mutex::new(None),
    });
    let mut def = definition("goal", capture.clone());
    def.input = Some(CommandInputDescriptor {
        hint: "input".into(),
        attachments: Some(true),
    });
    let _registration = runtime.register(def, None).unwrap();
    let file = FileAttachmentRef {
        attachment_id: "file-1".into(),
        name: "a.txt".into(),
        bytes: 3,
    };
    let file_clone = file.clone();
    let _resolver = runtime
        .register_file_receipt_resolver(Arc::new(move |_agent, receipt| {
            (receipt == "r1").then(|| file_clone.clone())
        }))
        .unwrap();
    let (agent, _) = agent("a");
    let signal = never_signal();
    // "aGk=" is canonical base64 for "hi".
    let attachments = [
        CommandSubmitAttachment::File {
            receipt_id: "r1".into(),
        },
        CommandSubmitAttachment::Image {
            media_type: ImageMediaType::Png,
            data: "aGk=".into(),
            name: None,
        },
    ];
    runtime
        .execute(agent, "/goal", &attachments, &signal)
        .await
        .unwrap();
    let seen = capture.seen.lock().unwrap().clone().unwrap();
    assert_eq!(seen.1.len(), 2);
    assert!(matches!(seen.1[0], CommandAttachmentBlock::File { .. }));
    assert!(matches!(seen.1[1], CommandAttachmentBlock::Image { .. }));
}

#[tokio::test]
async fn unknown_file_receipt_settles_coded_error() {
    let runtime = Arc::new(CommandRuntime::new());
    runtime.set_attachment_store(Some(Arc::new(NoopStore)));
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let mut def = definition("goal", handler);
    def.input = Some(CommandInputDescriptor {
        hint: "input".into(),
        attachments: Some(true),
    });
    let _registration = runtime.register(def, None).unwrap();
    let (agent, _) = agent("a");
    let signal = never_signal();
    let attachments = [CommandSubmitAttachment::File {
        receipt_id: "unknown".into(),
    }];
    let execution = runtime
        .execute(agent, "/goal", &attachments, &signal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        execution.result,
        CommandResult::Error {
            text: "File upload receipt is unknown for this session.".into()
        }
    );
}

#[tokio::test]
async fn non_canonical_base64_settles_coded_error() {
    let runtime = Arc::new(CommandRuntime::new());
    runtime.set_attachment_store(Some(Arc::new(NoopStore)));
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let mut def = definition("goal", handler);
    def.input = Some(CommandInputDescriptor {
        hint: "input".into(),
        attachments: Some(true),
    });
    let _registration = runtime.register(def, None).unwrap();
    let (agent, _) = agent("a");
    let signal = never_signal();
    let attachments = [CommandSubmitAttachment::Image {
        media_type: ImageMediaType::Png,
        data: "".into(),
        name: None,
    }];
    let execution = runtime
        .execute(agent, "/goal", &attachments, &signal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        execution.result,
        CommandResult::Error {
            text: "Image upload is not canonical base64.".into()
        }
    );
}

#[tokio::test]
async fn run_append_failure_is_loud() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let _registration = runtime.register(definition("goal", handler), None).unwrap();
    let (_agent, log) = agent("a");
    // Flip the log into failing mode through a replacement agent.
    let failing_log = Arc::new(TestLog {
        runs: Mutex::new(Vec::new()),
        dones: Mutex::new(Vec::new()),
        fail_appends: true,
    });
    let failing_agent: Arc<dyn CommandAgent> = Arc::new(TestAgent {
        scope: ScopeKey::new("a"),
        log: failing_log,
    });
    let _ = log;
    let signal = never_signal();
    let error = runtime
        .execute(failing_agent, "/goal", &[], &signal)
        .await
        .unwrap_err();
    assert_eq!(error.message, "append failed");
}

#[tokio::test]
async fn minted_ids_are_monotonic_per_instance() {
    let runtime = Arc::new(CommandRuntime::new());
    let handler: Arc<dyn CommandHandler> = Arc::new(StaticHandler {
        result: CommandResult::Success {
            text: None,
            source_event_seq: None,
        },
    });
    let _registration = runtime.register(definition("goal", handler), None).unwrap();
    let (agent, _) = agent("a");
    let signal = never_signal();
    let first = runtime
        .execute(agent.clone(), "/goal", &[], &signal)
        .await
        .unwrap()
        .unwrap();
    let second = runtime
        .execute(agent, "/goal", &[], &signal)
        .await
        .unwrap()
        .unwrap();
    let seq = |id: &CommandId| -> u64 { id.as_str().rsplit('-').next().unwrap().parse().unwrap() };
    assert_eq!(seq(&second.command_id), seq(&first.command_id) + 1);
    // Both ids share one instance token prefix.
    fn token(id: &CommandId) -> &str {
        id.as_str().split('-').nth(1).unwrap()
    }
    assert_eq!(token(&first.command_id), token(&second.command_id));
    assert_eq!(token(&first.command_id).len(), 8);
}

#[test]
fn normalize_result_boundaries() {
    assert!(
        normalize_result(
            "x",
            &CommandResult::Success {
                text: None,
                source_event_seq: Some(MAX_SAFE_INTEGER + 1),
            }
        )
        .unwrap_err()
        .contains("sourceEventSeq")
    );
    assert!(
        normalize_result(
            "x",
            &CommandResult::Success {
                text: None,
                source_event_seq: Some(0),
            }
        )
        .is_ok()
    );
}
