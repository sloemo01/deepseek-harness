//! `session_send_message` schema, presentation, validation, and delivery behavior.

use super::errors::{ErrorInfo, SessionControlError, SessionMessageErrorCode};
use super::facades::{
    ResolveAgentResult, SessionControllerHandle, ToolExecutionContext, WorkspaceRegistryHandle,
};
use super::message::{ContentBlock, create_relay_user_message};
use dsh_core::ids::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Cordis plugin name.
pub const NAME: &str = "tool-session-control";
/// Services used by Session message tools, in declaration order.
pub const INJECT: [&str; 3] = ["tools", "sessionController", "workspaceRegistry"];

pub const TOOL_NAME: &str = "session_send_message";
pub const TOOL_DESCRIPTION: &str = "Send a message to an independent session. Use this tool only when the user explicitly asks you to send a message to another session.";
pub const SESSION_ID_DESCRIPTION: &str = "The target session ID.";
pub const MESSAGE_DESCRIPTION: &str = "Nonblank message to deliver.";
pub const PRESENTATION_TITLE: &str = "Send message";

/// Typed valid arguments after the implicit open parameter-object schema passes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSendMessageArgs {
    pub session_id: String,
    pub message: String,
}

/// Canonical successful value returned by the tool body.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSendMessageOutput {
    pub message_id: String,
}

/// Pending-call Host presentation. This is pure data; UI renderers decide visuals.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GenericCallView {
    pub card: String,
    pub kind: String,
    pub title: String,
    #[serde(rename = "rawInput")]
    pub raw_input: String,
    pub content: Vec<ContentBlock>,
}

/// Compiled model-facing parameter schema.
pub fn parameter_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "session_id": {
                "type": "string",
                "description": SESSION_ID_DESCRIPTION,
            },
            "message": {
                "type": "string",
                "description": MESSAGE_DESCRIPTION,
            },
        },
        "required": ["session_id", "message"],
    })
}

/// Compiled canonical output schema enforced by the core tool executor.
pub fn output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "message_id": { "type": "string" },
        },
        "required": ["message_id"],
    })
}

/// Model-facing schema projection (`name`, `description`, `parameters` only).
pub fn tool_schema() -> Value {
    json!({
        "name": TOOL_NAME,
        "description": TOOL_DESCRIPTION,
        "parameters": parameter_schema(),
    })
}

fn push_missing_required(violations: &mut Vec<String>, object: &serde_json::Map<String, Value>) {
    for key in ["session_id", "message"] {
        if !object.contains_key(key) {
            violations.push(format!("missing required property \"{key}\""));
        }
    }
}

fn push_type_violations(violations: &mut Vec<String>, object: &serde_json::Map<String, Value>) {
    for key in ["session_id", "message"] {
        if let Some(value) = object.get(key) {
            if !value.is_string() {
                violations.push(format!("\"{key}\" must be a string"));
            }
        }
    }
}

/// Validate the exact raw JSON Schema subset produced for this tool.
///
/// The root parameter object intentionally has no `additionalProperties: false`:
/// the TypeScript DSL treats it as an implicit open object, so unrelated fields
/// such as a forged `sender` are ignored rather than rejected.
pub fn validate_arguments(args: &Value) -> Vec<String> {
    let Some(object) = args.as_object() else {
        return vec!["\"arguments\" must be an object".to_owned()];
    };
    let mut violations = Vec::new();
    push_missing_required(&mut violations, object);
    push_type_violations(&mut violations, object);
    violations
}

/// Parse already lossless JSON arguments or produce the same `ToolArgsError`
/// the `defineTool` wrapper raises before entering the tool body.
pub fn parse_arguments(args: &Value) -> Result<SessionSendMessageArgs, SessionControlError> {
    let violations = validate_arguments(args);
    if !violations.is_empty() {
        return Err(SessionControlError::invalid_arguments(violations));
    }
    let object = args.as_object().expect("validated arguments are an object");
    let string = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .expect("validated string property")
            .to_owned()
    };
    Ok(SessionSendMessageArgs {
        session_id: string("session_id"),
        message: string("message"),
    })
}

/// ECMAScript `String.prototype.trim` whitespace membership, including the
/// legacy zero-width no-break space that Rust's Unicode helper does not treat
/// as whitespace on every Unicode version.
fn is_js_trim_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn is_blank_like_js_trim(message: &str) -> bool {
    message.chars().all(is_js_trim_whitespace)
}

/// Pure output renderer: exactly one text block containing compact JSON.
pub fn render_output(value: &SessionSendMessageOutput) -> Vec<ContentBlock> {
    let text = serde_json::to_string(value).expect("serializing one string field cannot fail");
    vec![ContentBlock::text(text)]
}

/// Pure pending-call presenter. Invalid replayed arguments fall back to the
/// generic presentation exactly as `defineTool`'s soft validation requires.
pub fn present_call(args: &Value) -> Option<GenericCallView> {
    if !validate_arguments(args).is_empty() {
        return None;
    }
    let parsed = parse_arguments(args).ok()?;
    Some(GenericCallView {
        card: "generic".to_owned(),
        kind: "other".to_owned(),
        title: PRESENTATION_TITLE.to_owned(),
        raw_input: parsed.session_id,
        content: vec![ContentBlock::text(parsed.message)],
    })
}

/// Structured failure object carried by a normalized erroneous tool result.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ToolFailure {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<ErrorInfo>,
}

/// Successful tool-pipeline outcome convenience projection.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolInvocationSuccess {
    pub value: SessionSendMessageOutput,
    pub content: Vec<ContentBlock>,
}

/// Failed tool-pipeline outcome convenience projection.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolInvocationFailure {
    pub error: ToolFailure,
    pub content: Vec<ContentBlock>,
}

/// Normalized model-facing outcome. The core executor owns this projection in
/// production; this unit provides it so its behavior can be tested before that
/// parallel migration unit lands.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolInvocationOutcome {
    Success(ToolInvocationSuccess),
    Failure(ToolInvocationFailure),
}

impl ToolInvocationOutcome {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Failure(_))
    }

    pub fn content(&self) -> &[ContentBlock] {
        match self {
            Self::Success(success) => &success.content,
            Self::Failure(failure) => &failure.content,
        }
    }

    pub fn failure(&self) -> Option<&ToolFailure> {
        match self {
            Self::Success(_) => None,
            Self::Failure(failure) => Some(&failure.error),
        }
    }

    pub fn success_value(&self) -> Option<&SessionSendMessageOutput> {
        match self {
            Self::Success(success) => Some(&success.value),
            Self::Failure(_) => None,
        }
    }
}

fn failure_outcome(message: String, info: Option<ErrorInfo>) -> ToolInvocationOutcome {
    let content = vec![ContentBlock::text(format!("Error: {message}"))];
    ToolInvocationOutcome::Failure(ToolInvocationFailure {
        error: ToolFailure { message, info },
        content,
    })
}

fn aborted_outcome(before_dispatch: bool) -> ToolInvocationOutcome {
    let (message, code) = if before_dispatch {
        (
            "tool call aborted before dispatch",
            "ABORTED_BEFORE_DISPATCH",
        )
    } else {
        ("tool call aborted", "ABORTED")
    };
    failure_outcome(
        message.to_owned(),
        Some(ErrorInfo {
            name: "AbortError".to_owned(),
            code: code.to_owned(),
        }),
    )
}

/// Registered `session_send_message` implementation.
///
/// The controller and workspace handles are read at execution time. In
/// particular the archive projection is never cached across activation, which
/// preserves the oracle's before/after archive admission order.
#[derive(Clone)]
pub struct SessionSendMessageTool {
    session_controller: SessionControllerHandle,
    workspace_registry: WorkspaceRegistryHandle,
}

impl SessionSendMessageTool {
    pub fn new(
        session_controller: SessionControllerHandle,
        workspace_registry: WorkspaceRegistryHandle,
    ) -> Self {
        Self {
            session_controller,
            workspace_registry,
        }
    }

    pub fn name(&self) -> &'static str {
        TOOL_NAME
    }

    pub fn description(&self) -> &'static str {
        TOOL_DESCRIPTION
    }

    pub fn schema(&self) -> Value {
        tool_schema()
    }

    pub fn output_schema(&self) -> Value {
        output_schema()
    }

    pub fn present_call(&self, args: &Value) -> Option<GenericCallView> {
        present_call(args)
    }

    fn assert_unarchived(&self, id: &SessionId) -> Result<(), SessionControlError> {
        if self
            .workspace_registry
            .archived_session_ids()
            .iter()
            .any(|archived| archived == id)
        {
            return Err(SessionControlError::session_message(
                format!("session \"{id}\" is archived; unarchive it before sending a message"),
                SessionMessageErrorCode::Archived,
                None,
            ));
        }
        Ok(())
    }

    /// Execute valid typed arguments. This is the raw tool body contract: the
    /// implicit parameter schema has already been enforced by the caller.
    pub async fn execute_validated(
        &self,
        args: &SessionSendMessageArgs,
        exec: &ToolExecutionContext,
    ) -> Result<SessionSendMessageOutput, SessionControlError> {
        let caller = exec.agent.clone().ok_or_else(|| {
            SessionControlError::context_unavailable(
                "session_send_message requires a calling agent",
            )
        })?;
        if is_blank_like_js_trim(&args.message) {
            return Err(SessionControlError::invalid_arguments(vec![
                "message must contain non-whitespace text".to_owned(),
            ]));
        }
        let id = SessionId::from(args.session_id.clone());
        if id == caller.id() {
            return Err(SessionControlError::session_message(
                "session_send_message requires another session",
                SessionMessageErrorCode::SelfTarget,
                None,
            ));
        }
        self.assert_unarchived(&id)?;

        // JavaScript evaluates `resolveAgent(id)` before `untilAborted` checks
        // the signal. Spawning first gives the controller-owned future its own
        // lifetime; when this waiter loses the race, dropping the JoinHandle
        // detaches the restoration instead of cancelling it.
        let resolution = tokio::spawn(self.session_controller.resolve_agent(id.clone()));
        exec.signal.throw_if_aborted()?;
        let cancellation = exec.signal.wait();
        tokio::pin!(cancellation);
        let found = tokio::select! {
            biased;
            reason = &mut cancellation => return Err(SessionControlError::abort(&reason)),
            joined = resolution => match joined {
                Ok(found) => found,
                Err(join_error) if join_error.is_panic() => {
                    std::panic::resume_unwind(join_error.into_panic())
                }
                Err(join_error) => {
                    return Err(SessionControlError::inbox(format!(
                        "session controller resolution failed: {join_error}"
                    )));
                }
            },
        };

        let target = match found {
            ResolveAgentResult::Agent(agent) => agent,
            ResolveAgentResult::Error(error) if error.code == "session/agent-busy" => {
                return Err(SessionControlError::session_message(
                    format!("session \"{id}\" is not available to session_send_message"),
                    SessionMessageErrorCode::SubagentOwned,
                    Some(SessionControlError::remote(&error)),
                ));
            }
            ResolveAgentResult::Error(error) => return Err(SessionControlError::remote(&error)),
        };

        exec.signal.throw_if_aborted()?;
        self.assert_unarchived(&id)?;

        let message = create_relay_user_message(&caller.id(), &args.message);
        let message_id = message.message_id().to_owned();
        target.steer(message)?;
        Ok(SessionSendMessageOutput { message_id })
    }

    /// Execute lossless JSON arguments, including the same argument-schema gate
    /// installed by TypeScript `defineTool` before the body runs.
    pub async fn execute(
        &self,
        args: &Value,
        exec: &ToolExecutionContext,
    ) -> Result<SessionSendMessageOutput, SessionControlError> {
        let parsed = parse_arguments(args)?;
        self.execute_validated(&parsed, exec).await
    }

    /// Pipeline-equivalent convenience invocation for tests and early adapters.
    ///
    /// The production core executor owns batching, policy, durable recording,
    /// nested dispatch, and post-execute hooks. This method intentionally covers
    /// only the cancellation/error normalization visible in this package's
    /// oracle tests; it is not a replacement for that executor.
    pub async fn invoke(&self, args: &Value, exec: &ToolExecutionContext) -> ToolInvocationOutcome {
        if exec.signal.is_aborted() {
            return aborted_outcome(true);
        }
        match self.execute(args, exec).await {
            Ok(_) if exec.signal.is_aborted() => aborted_outcome(false),
            Ok(value) => {
                let content = render_output(&value);
                ToolInvocationOutcome::Success(ToolInvocationSuccess { value, content })
            }
            Err(error) if exec.signal.is_aborted() && error.is_unclassified_abort() => {
                aborted_outcome(false)
            }
            Err(error) => failure_outcome(error.message.clone(), error.info()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u023c::errors::{AbortReason, RemoteError};
    use crate::units::u023c::facades::{
        ResolveAgentFuture, ResolveAgentResult, SessionControlAgent, SessionControllerFacade,
        WorkspaceRegistryFacade,
    };
    use crate::units::u023c::message::RelayUserMessage;
    use crate::units::u023c::signal::AbortController;
    use std::sync::{Arc, Mutex};

    struct FakeAgent {
        id: SessionId,
        steered: Mutex<Vec<RelayUserMessage>>,
        steer_error: Mutex<Option<String>>,
        steer_hooks: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
    }

    impl FakeAgent {
        fn new(id: &str) -> Self {
            Self {
                id: SessionId::from(id),
                steered: Mutex::new(Vec::new()),
                steer_error: Mutex::new(None),
                steer_hooks: Mutex::new(Vec::new()),
            }
        }
    }

    impl SessionControlAgent for FakeAgent {
        fn id(&self) -> SessionId {
            self.id.clone()
        }

        fn steer(&self, message: RelayUserMessage) -> Result<(), SessionControlError> {
            if let Some(error) = self.steer_error.lock().unwrap().clone() {
                return Err(SessionControlError::inbox(error));
            }
            for hook in self.steer_hooks.lock().unwrap().iter() {
                hook();
            }
            self.steered.lock().unwrap().push(message);
            Ok(())
        }
    }

    struct SharedWorkspace {
        archived: Arc<Mutex<Vec<SessionId>>>,
    }

    impl WorkspaceRegistryFacade for SharedWorkspace {
        fn archived_session_ids(&self) -> Vec<SessionId> {
            self.archived.lock().unwrap().clone()
        }
    }

    fn fixture() -> (
        SessionSendMessageTool,
        Arc<FakeAgent>,
        Arc<FakeAgent>,
        Arc<Mutex<Vec<SessionId>>>,
        Arc<Mutex<Vec<SessionId>>>,
    ) {
        let caller = Arc::new(FakeAgent::new("sender"));
        let target = Arc::new(FakeAgent::new("recipient"));
        let archived = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let workspace = Arc::new(SharedWorkspace {
            archived: archived.clone(),
        });
        struct Controller {
            target: Arc<FakeAgent>,
            calls: Arc<Mutex<Vec<SessionId>>>,
        }
        impl SessionControllerFacade for Controller {
            fn resolve_agent(&self, session_id: SessionId) -> ResolveAgentFuture {
                let calls = self.calls.clone();
                let target = self.target.clone();
                Box::pin(async move {
                    calls.lock().unwrap().push(session_id);
                    ResolveAgentResult::agent(target)
                })
            }
        }
        let controller = Arc::new(Controller {
            target: target.clone(),
            calls: calls.clone(),
        });
        let tool = SessionSendMessageTool::new(
            SessionControllerHandle::new(controller),
            WorkspaceRegistryHandle::new(workspace),
        );
        (tool, caller, target, archived, calls)
    }

    fn exec_for(caller: Arc<FakeAgent>) -> (ToolExecutionContext, AbortController) {
        let (controller, signal) = AbortController::new();
        (ToolExecutionContext::new(Some(caller), signal), controller)
    }

    #[test]
    fn schema_and_presentation_match_the_exact_oracle_projection() {
        assert_eq!(tool_schema()["name"], json!(TOOL_NAME));
        assert_eq!(tool_schema()["description"], json!(TOOL_DESCRIPTION));
        assert_eq!(
            tool_schema()["parameters"]["required"],
            json!(["session_id", "message"])
        );
        assert_eq!(output_schema()["additionalProperties"], json!(false));
        let view = present_call(&json!({
            "session_id": "recipient",
            "message": "Review this",
            "sender": "forged",
        }))
        .unwrap();
        assert_eq!(view.card, "generic");
        assert_eq!(view.kind, "other");
        assert_eq!(view.title, "Send message");
        assert_eq!(view.raw_input, "recipient");
        assert_eq!(view.content, vec![ContentBlock::text("Review this")]);
        assert!(present_call(&json!({"session_id": "recipient"})).is_none());
        assert_eq!(
            validate_arguments(&json!({"message": 7})),
            vec![
                "missing required property \"session_id\"".to_owned(),
                "\"message\" must be a string".to_owned(),
            ]
        );
        assert_eq!(
            validate_arguments(&json!(null)),
            vec!["\"arguments\" must be an object".to_owned()]
        );
    }

    #[test]
    fn blank_detection_uses_javascript_trim_whitespace() {
        for blank in ["", " ", "\t\n", "\u{feff}", "\u{00a0}\u{2007}"] {
            assert!(is_blank_like_js_trim(blank), "{blank:?}");
        }
        assert!(!is_blank_like_js_trim(" x "));
    }

    #[tokio::test]
    async fn delivers_exact_relay_message_and_compact_receipt() {
        let (tool, caller, target, _archived, calls) = fixture();
        let (exec, _abort) = exec_for(caller.clone());
        let outcome = tool
            .invoke(
                &json!({
                    "session_id": "recipient",
                    "message": "  Please review.\nKeep the context.  ",
                    "sender": "forged",
                }),
                &exec,
            )
            .await;
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[SessionId::from("recipient")]
        );
        let success = outcome.success_value().expect("successful send");
        let steered = target.steered.lock().unwrap();
        assert_eq!(steered.len(), 1);
        let message = &steered[0];
        assert_eq!(success.message_id, message.id);
        assert_eq!(message.source.sender_session_id, caller.id());
        assert_eq!(message.content.len(), 2);
        assert_eq!(
            outcome.content(),
            &[ContentBlock::text(format!(
                "{{\"message_id\":\"{}\"}}",
                message.id
            ))]
        );
        assert!(caller.steered.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rejects_blank_self_and_archived_before_activation() {
        for blank in ["", " ", "\t\n", "\u{feff}"] {
            let (tool, caller, _target, _archived, calls) = fixture();
            let (exec, _abort) = exec_for(caller);
            let outcome = tool
                .invoke(&json!({"session_id":"recipient","message":blank}), &exec)
                .await;
            assert_eq!(
                outcome
                    .failure()
                    .and_then(|failure| failure.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("INVALID_ARGS")
            );
            assert!(calls.lock().unwrap().is_empty());
        }

        let (tool, caller, _target, archived, calls) = fixture();
        let (exec, _abort) = exec_for(caller.clone());
        let self_outcome = tool
            .invoke(&json!({"session_id":"sender","message":"Hello"}), &exec)
            .await;
        assert_eq!(
            self_outcome
                .failure()
                .and_then(|failure| failure.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("SESSION_MESSAGE_SELF")
        );
        archived.lock().unwrap().push(SessionId::from("recipient"));
        let archived_outcome = tool
            .invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
            .await;
        assert_eq!(
            archived_outcome
                .failure()
                .and_then(|failure| failure.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("SESSION_MESSAGE_ARCHIVED")
        );
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_caller_is_context_unavailable() {
        let (tool, _caller, _target, _archived, _calls) = fixture();
        let (_controller, signal) = AbortController::new();
        let exec = ToolExecutionContext::new(None, signal);
        let outcome = tool
            .invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
            .await;
        let info = outcome
            .failure()
            .and_then(|failure| failure.info.as_ref())
            .unwrap();
        assert_eq!(info.name, "ToolContextUnavailableError");
        assert_eq!(info.code, "TOOL_CONTEXT_UNAVAILABLE");
    }

    #[tokio::test]
    async fn subagent_failure_is_wrapped_and_other_remote_failure_is_preserved() {
        struct Controller;
        impl SessionControllerFacade for Controller {
            fn resolve_agent(&self, session_id: SessionId) -> ResolveAgentFuture {
                Box::pin(async move {
                    if session_id.as_str() == "child" {
                        ResolveAgentResult::error(RemoteError::new(
                            "session/agent-busy",
                            "session \"child\" is owned by subagent routing",
                            json!({"reason":"use subagent delivery for this child session"}),
                        ))
                    } else {
                        ResolveAgentResult::error(RemoteError::session_not_found(
                            session_id.as_str(),
                        ))
                    }
                })
            }
        }
        struct Workspace;
        impl WorkspaceRegistryFacade for Workspace {
            fn archived_session_ids(&self) -> Vec<SessionId> {
                Vec::new()
            }
        }
        let caller = Arc::new(FakeAgent::new("sender"));
        let tool = SessionSendMessageTool::new(
            SessionControllerHandle::new(Arc::new(Controller)),
            WorkspaceRegistryHandle::new(Arc::new(Workspace)),
        );
        let (exec, _abort) = exec_for(caller);
        let subagent = tool
            .invoke(&json!({"session_id":"child","message":"Hello"}), &exec)
            .await;
        let failure = subagent.failure().unwrap();
        assert_eq!(failure.info.as_ref().unwrap().name, "SessionMessageError");
        assert_eq!(
            failure.info.as_ref().unwrap().code,
            "SESSION_MESSAGE_SUBAGENT_OWNED"
        );
        assert_eq!(
            subagent.content(),
            &[ContentBlock::text(
                "Error: session \"child\" is not available to session_send_message"
            )]
        );
        let missing = tool
            .invoke(&json!({"session_id":"missing","message":"Hello"}), &exec)
            .await;
        assert_eq!(
            missing
                .failure()
                .and_then(|failure| failure.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("session/not-found")
        );
    }

    #[tokio::test]
    async fn cancellation_stops_waiting_and_never_delivers_after_resolution() {
        struct ControlledController {
            target: Arc<FakeAgent>,
            started: Arc<tokio::sync::Notify>,
            release: Arc<tokio::sync::Notify>,
            completed: Arc<tokio::sync::Notify>,
        }
        impl SessionControllerFacade for ControlledController {
            fn resolve_agent(&self, _session_id: SessionId) -> ResolveAgentFuture {
                let target = self.target.clone();
                let started = self.started.clone();
                let release = self.release.clone();
                let completed = self.completed.clone();
                Box::pin(async move {
                    started.notify_one();
                    release.notified().await;
                    completed.notify_one();
                    ResolveAgentResult::agent(target)
                })
            }
        }
        struct Workspace;
        impl WorkspaceRegistryFacade for Workspace {
            fn archived_session_ids(&self) -> Vec<SessionId> {
                Vec::new()
            }
        }
        let caller = Arc::new(FakeAgent::new("sender"));
        let target = Arc::new(FakeAgent::new("recipient"));
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let completed = Arc::new(tokio::sync::Notify::new());
        let tool = SessionSendMessageTool::new(
            SessionControllerHandle::new(Arc::new(ControlledController {
                target: target.clone(),
                started: started.clone(),
                release: release.clone(),
                completed: completed.clone(),
            })),
            WorkspaceRegistryHandle::new(Arc::new(Workspace)),
        );
        let (exec, abort) = exec_for(caller);
        let pending = tokio::spawn({
            let tool = tool.clone();
            let exec = exec.clone();
            async move {
                tool.invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
                    .await
            }
        });
        started.notified().await;
        abort.abort(AbortReason::cancelled("Cancelled"));
        let outcome = pending.await.unwrap();
        let info = outcome
            .failure()
            .and_then(|failure| failure.info.as_ref())
            .unwrap();
        assert_eq!(info.name, "AbortError");
        assert_eq!(info.code, "ABORTED");
        release.notify_one();
        completed.notified().await;
        assert!(target.steered.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn inbox_failure_propagates_its_message_without_harness_info() {
        let (tool, caller, target, _archived, _calls) = fixture();
        *target.steer_error.lock().unwrap() = Some("inbox write failed".to_owned());
        let (exec, _abort) = exec_for(caller);
        let outcome = tool
            .invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
            .await;
        let failure = outcome.failure().unwrap();
        assert_eq!(failure.message, "inbox write failed");
        assert!(failure.info.is_none());
        assert_eq!(
            outcome.content(),
            &[ContentBlock::text("Error: inbox write failed")]
        );
    }

    #[tokio::test]
    async fn cancellation_after_acceptance_does_not_retract_delivery() {
        let (tool, caller, target, _archived, _calls) = fixture();
        let (exec, abort) = exec_for(caller.clone());
        target.steer_hooks.lock().unwrap().push(Box::new(move || {
            abort.abort(AbortReason::cancelled("Cancelled after acceptance"));
        }));
        let outcome = tool
            .invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
            .await;
        assert!(outcome.is_error());
        let info = outcome
            .failure()
            .and_then(|failure| failure.info.as_ref())
            .unwrap();
        assert_eq!(info.name, "AbortError");
        assert_eq!(info.code, "ABORTED");
        assert_eq!(
            outcome.content(),
            &[ContentBlock::text("Error: tool call aborted")]
        );
        let steered = target.steered.lock().unwrap();
        assert_eq!(steered.len(), 1);
        assert_eq!(steered[0].source.sender_session_id, caller.id());
    }

    #[tokio::test]
    async fn archive_recheck_after_activation_rejects_before_inbox_acceptance() {
        struct Controller {
            target: Arc<FakeAgent>,
            archived: Arc<Mutex<Vec<SessionId>>>,
        }
        impl SessionControllerFacade for Controller {
            fn resolve_agent(&self, session_id: SessionId) -> ResolveAgentFuture {
                let archived = self.archived.clone();
                let target = self.target.clone();
                Box::pin(async move {
                    archived.lock().unwrap().push(session_id);
                    ResolveAgentResult::agent(target)
                })
            }
        }
        struct SharedWorkspace {
            archived: Arc<Mutex<Vec<SessionId>>>,
        }
        impl WorkspaceRegistryFacade for SharedWorkspace {
            fn archived_session_ids(&self) -> Vec<SessionId> {
                self.archived.lock().unwrap().clone()
            }
        }
        let caller = Arc::new(FakeAgent::new("sender"));
        let target = Arc::new(FakeAgent::new("recipient"));
        let archived = Arc::new(Mutex::new(Vec::new()));
        let tool = SessionSendMessageTool::new(
            SessionControllerHandle::new(Arc::new(Controller {
                target: target.clone(),
                archived: archived.clone(),
            })),
            WorkspaceRegistryHandle::new(Arc::new(SharedWorkspace { archived })),
        );
        let (exec, _abort) = exec_for(caller);
        let outcome = tool
            .invoke(&json!({"session_id":"recipient","message":"Hello"}), &exec)
            .await;
        assert_eq!(
            outcome
                .failure()
                .and_then(|failure| failure.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("SESSION_MESSAGE_ARCHIVED")
        );
        assert!(target.steered.lock().unwrap().is_empty());
    }
}
