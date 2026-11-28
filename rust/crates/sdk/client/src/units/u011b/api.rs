//! High-level run API over [`HarnessClient`]: route text to prompts or native
//! commands and collect prompt activity for text and image input.

use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::{Map, Value};
use dsh_prelude::uuid::Uuid;
use tokio::sync::watch;

use super::client::{HarnessClient, QueryInput, SessionQueryOutcome, compact_json, query_input};
use super::types::{DeepSeekHarnessOptions, HarnessNotification, RunResult, SdkClientError};

/// Per-run Session identity, prompt time zone, and notification observer.
#[derive(Default)]
pub struct RunOptions {
    /// Session id to run on; omitted mints a fresh session per call.
    pub session_id: Option<String>,
    /// User time zone for a prompt: UTC or IANA Area/Location.
    pub time_zone: Option<String>,
    /// Observe the input's Session-tree activity in wire order until
    /// completion. The interval can include overlapping work from other inputs.
    pub on_notification: Option<Arc<dyn Fn(&HarnessNotification) + Send + Sync>>,
}

/// Client factory slot: integration tests inject fake-runtime clients.
type ClientFactory = Box<dyn Fn() -> HarnessClient + Send + Sync>;

struct HarnessShared {
    client: Mutex<HarnessClient>,
    factory: ClientFactory,
    cwd: String,
    provider: String,
    model: String,
    reasoning_effort: Option<String>,
    max_tokens: Option<u64>,
    approval_requests: Option<bool>,
    closed: Mutex<bool>,
    start: Mutex<StartState>,
    start_version: watch::Sender<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartState {
    Idle,
    Running,
    Ready,
}

/// Reusable SDK for running DeepSeek Harness agent turns in a runtime
/// subprocess. The subprocess starts lazily on first use and stays owned by
/// this instance until [`Self::close`]; always close so the child is reaped.
pub struct DeepSeekHarness {
    shared: Arc<HarnessShared>,
}

impl DeepSeekHarness {
    /// A harness over one resolved client (the oracle's constructor shape:
    /// options plus an injectable client factory for fake-runtime tests).
    pub fn new(options: DeepSeekHarnessOptions, client_factory: ClientFactory) -> Self {
        let client = client_factory();
        let caller_cwd = options
            .client
            .process_cwd
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        // Absolute before the handshake: the child spawns relative to THIS
        // process's cwd, but the wire cwd is resolved again inside the child —
        // a relative value would double-resolve.
        let cwd_input = options.cwd.clone().unwrap_or(caller_cwd);
        let cwd = super::launch::lexical_resolve(
            &std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
            &cwd_input,
        );
        Self {
            shared: Arc::new(HarnessShared {
                client: Mutex::new(client),
                factory: client_factory,
                cwd: cwd.to_string_lossy().into_owned(),
                provider: options
                    .provider
                    .unwrap_or_else(|| "deepseek-official".to_owned()),
                model: options
                    .model
                    .unwrap_or_else(|| "deepseek-v4-flash".to_owned()),
                reasoning_effort: options.reasoning_effort,
                max_tokens: options.max_tokens,
                approval_requests: options.approval_requests,
                closed: Mutex::new(false),
                start: Mutex::new(StartState::Idle),
                start_version: watch::channel(0u64).0,
            }),
        }
    }

    /// Construct the high-level API against a generic process for fake-runtime
    /// tests (oracle `createProcessDeepSeekHarness`).
    pub fn create_process_harness(
        runtime: Arc<super::launch::RuntimeProcessOptions>,
        mut options: DeepSeekHarnessOptions,
    ) -> Self {
        if options.client.process_cwd.is_none() {
            options.client.process_cwd = runtime.cwd.clone();
        }
        Self::new(
            options,
            Box::new(move || HarnessClient::create_process_client(runtime.clone())),
        )
    }

    /// The underlying JSON-RPC client (exposed for low-level access). A failed
    /// handshake swaps in a fresh instance only after cleanup proves the
    /// runtime exited; do not cache it across a failed [`Self::start`].
    pub fn client(&self) -> HarnessClient {
        self.shared.client.lock().expect("client poisoned").clone()
    }

    /// Start the subprocess and perform the `initialize` handshake once. On
    /// failure, successful SDK-owned cleanup reaps the runtime and installs a
    /// fresh client, so a later call retries with a new subprocess unless
    /// close already ended this harness. If cleanup also fails, the error
    /// preserves both causes (`initialization and cleanup failed`) and the
    /// failed client is retained.
    pub async fn start(&self) -> Result<(), SdkClientError> {
        loop {
            let phase = {
                let mut start = self.shared.start.lock().expect("start poisoned");
                match *start {
                    StartState::Ready => return Ok(()),
                    StartState::Running => None,
                    StartState::Idle => {
                        *start = StartState::Running;
                        Some(())
                    }
                }
            };
            match phase {
                Some(()) => return self.perform_start().await,
                None => {
                    let mut receiver = self.shared.start_version.subscribe();
                    loop {
                        let current = *self.shared.start.lock().expect("start poisoned");
                        if current != StartState::Running {
                            break;
                        }
                        if receiver.changed().await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }

    async fn finish_start(&self, state: StartState) {
        *self.shared.start.lock().expect("start poisoned") = state;
        self.shared
            .start_version
            .send_modify(|version| *version += 1);
    }

    async fn perform_start(&self) -> Result<(), SdkClientError> {
        let client = self.client();
        let mut params = Map::new();
        params.insert("cwd".to_owned(), Value::String(self.shared.cwd.clone()));
        params.insert(
            "provider".to_owned(),
            Value::String(self.shared.provider.clone()),
        );
        params.insert("model".to_owned(), Value::String(self.shared.model.clone()));
        if let Some(effort) = &self.shared.reasoning_effort {
            params.insert("reasoningEffort".to_owned(), Value::String(effort.clone()));
        }
        if let Some(max_tokens) = self.shared.max_tokens {
            params.insert("maxTokens".to_owned(), Value::Number(max_tokens.into()));
        }
        if let Some(approval) = self.shared.approval_requests {
            params.insert("approvalRequests".to_owned(), Value::Bool(approval));
        }
        let outcome = match client.start() {
            Err(error) => Err(error),
            Ok(()) => client.initialize(params).await.map(|_| ()),
        };
        match outcome {
            Ok(()) => {
                self.finish_start(StartState::Ready).await;
                Ok(())
            }
            Err(error) => {
                if let Err(cleanup) = client.close().await {
                    // Both causes preserved in order, matching the oracle's
                    // AggregateError rendering; the failed client is retained.
                    self.finish_start(StartState::Idle).await;
                    return Err(SdkClientError::TransportClosed(format!(
                        "DeepSeek Harness initialization and cleanup failed: {}; {}",
                        error.message(),
                        cleanup.message()
                    )));
                }
                if !*self.shared.closed.lock().expect("closed poisoned") {
                    let fresh = (self.shared.factory)();
                    *self.shared.client.lock().expect("client poisoned") = fresh;
                }
                self.finish_start(StartState::Idle).await;
                Err(error)
            }
        }
    }

    /// Open a session handle (no wire traffic; the runtime creates the session
    /// on its first prompt or working-directory operation).
    pub fn session(&self, session_id: Option<&str>) -> HarnessSession {
        let id = match session_id {
            Some(id) => id.to_owned(),
            None => format!("session-{}", Uuid::new_v4().simple()),
        };
        HarnessSession {
            harness: self.clone(),
            id,
        }
    }

    /// Start the runtime and restore a persisted session without sending input.
    pub async fn resume_session(
        &self,
        session_id: &str,
        options: Map<String, Value>,
    ) -> Result<HarnessSession, SdkClientError> {
        self.start().await?;
        self.client().resume_session(session_id, options).await?;
        Ok(HarnessSession {
            harness: self.clone(),
            id: session_id.to_owned(),
        })
    }

    /// Run text or content blocks on a fresh or named Session through native
    /// input routing.
    pub async fn run(
        &self,
        input: &QueryInput<'_>,
        options: RunOptions,
    ) -> Result<RunResult, SdkClientError> {
        self.session(options.session_id.as_deref())
            .run(input, options)
            .await
    }

    /// Shut down and reap the runtime subprocess. Idempotent and terminal —
    /// a closed harness no longer retries a failed handshake.
    pub async fn close(&self) -> Result<(), SdkClientError> {
        *self.shared.closed.lock().expect("closed poisoned") = true;
        self.client().close().await
    }
}

impl Clone for DeepSeekHarness {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

/// Collect one input's root events and Session-tree notifications from its admission.
struct RunActivity {
    command_done: bool,
    received: bool,
    events: Vec<Value>,
    notifications: Vec<HarnessNotification>,
    session_id: String,
    receipt: RunReceipt,
}

enum RunReceipt {
    Message { message_id: String },
    Command { command_id: String },
}

impl RunActivity {
    /// Ignore pre-receipt traffic; validate root events before invoking the observer.
    fn record(
        &mut self,
        notification: HarnessNotification,
        on_notification: &Option<Arc<dyn Fn(&HarnessNotification) + Send + Sync>>,
    ) -> Result<bool, SdkClientError> {
        if notification.method == "session.query.completed" {
            return Ok(false);
        }
        if !self.received {
            let is_receipt = notification.method == "session.event"
                && notification.params.get("sessionId").and_then(Value::as_str)
                    == Some(self.session_id.as_str())
                && self.matches_receipt(notification.params.get("event").unwrap_or(&Value::Null));
            if !is_receipt {
                return Ok(false);
            }
            self.received = true;
        }
        let event = if notification.method == "session.event"
            && notification.params.get("sessionId").and_then(Value::as_str)
                == Some(self.session_id.as_str())
        {
            let raw = notification.params.get("event").unwrap_or(&Value::Null);
            Some(validated_session_event(raw)?)
        } else {
            None
        };
        if let Some(event) = &event
            && event.get("type").and_then(Value::as_str) == Some("command/done")
            && let RunReceipt::Command { command_id } = &self.receipt
            && let Some(data) = event.get("data").filter(|data| data.is_object())
            && data.get("commandId").and_then(Value::as_str) == Some(command_id.as_str())
        {
            self.command_done = true;
        }
        self.notifications.push(notification.clone());
        if let Some(observer) = on_notification {
            observer(&notification);
        }
        if let Some(event) = event {
            self.events.push(event);
        }
        Ok(true)
    }

    fn matches_receipt(&self, event: &Value) -> bool {
        match &self.receipt {
            RunReceipt::Message { message_id } => is_inbox_receipt(event, message_id),
            RunReceipt::Command { command_id } => {
                event.get("type").and_then(Value::as_str) == Some("command/run")
                    && event
                        .get("data")
                        .filter(|data| data.is_object())
                        .and_then(|data| data.get("commandId"))
                        .and_then(Value::as_str)
                        == Some(command_id.as_str())
            }
        }
    }

    fn result(self, completed: Option<(String, String)>) -> Result<RunResult, SdkClientError> {
        if completed.is_some() && !self.command_done {
            return Err(SdkClientError::Protocol(
                "Command completion is missing matching lifecycle events".to_owned(),
            ));
        }
        let terminal = self
            .events
            .iter()
            .rev()
            .find(|event| event.get("type").and_then(Value::as_str) == Some("turn/end"));
        let finish_reason = match &completed {
            Some((_, reason)) => Some(reason.clone()),
            None => terminal.and_then(|event| {
                event
                    .get("data")
                    .and_then(|data| data.get("reason"))
                    .and_then(|reason| reason.get("kind"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
        };
        let final_response = match completed {
            Some((response, _)) => response,
            None => final_response(&self.events),
        };
        Ok(RunResult {
            session_id: self.session_id,
            final_response,
            finish_reason,
            events: self.events,
            notifications: self.notifications,
        })
    }
}

/// One SDK session: a stable id plus owned activity intervals.
pub struct HarnessSession {
    /// The owning harness (supplies the client and handshake).
    pub harness: DeepSeekHarness,
    /// The wire session id this handle runs on.
    pub id: String,
}

impl HarnessSession {
    /// Read the effective directory and recover a missing directory to the
    /// Session origin.
    pub async fn get_working_directory(&self) -> Result<String, SdkClientError> {
        self.harness.start().await?;
        self.harness.client().get_working_directory(&self.id).await
    }

    /// Change the effective directory without moving existing processes; the
    /// workspace-write boundary follows it.
    pub async fn set_working_directory(&self, path: &str) -> Result<String, SdkClientError> {
        self.harness.start().await?;
        self.harness
            .client()
            .set_working_directory(&self.id, path)
            .await
    }

    /// Run text or content blocks through native prompt-or-command routing.
    pub async fn run(
        &self,
        input: &QueryInput<'_>,
        options: RunOptions,
    ) -> Result<RunResult, SdkClientError> {
        self.harness.start().await?;
        let client = self.harness.client();
        let subscription = client.subscribe_session_tree(&self.id);
        let outcome = self
            .run_inner(&client, &subscription, input, &options)
            .await;
        subscription.close();
        outcome
    }

    async fn run_inner(
        &self,
        client: &HarnessClient,
        subscription: &super::client::NotificationSubscription,
        input: &QueryInput<'_>,
        options: &RunOptions,
    ) -> Result<RunResult, SdkClientError> {
        let response = query_input(client, &self.id, input, options.time_zone.as_deref()).await?;
        match response {
            SessionQueryOutcome::Command { execution } => {
                let mut activity = RunActivity {
                    command_done: false,
                    received: false,
                    events: Vec::new(),
                    notifications: Vec::new(),
                    session_id: self.id.clone(),
                    receipt: RunReceipt::Command {
                        command_id: execution.command_id.clone(),
                    },
                };
                loop {
                    let notification = subscription.next().await?;
                    let params = &notification.params;
                    if notification.method == "session.query.completed"
                        && params.get("sessionId").and_then(Value::as_str) == Some(self.id.as_str())
                    {
                        let command_id = params.get("commandId").and_then(Value::as_str);
                        match command_id {
                            Some(command_id) if !command_id.is_empty() => {}
                            _ => {
                                return Err(SdkClientError::Protocol(
                                    "Invalid session.query.completed command identity".to_owned(),
                                ));
                            }
                        }
                        if command_id != Some(execution.command_id.as_str()) {
                            continue;
                        }
                        let final_response = params.get("finalResponse").and_then(Value::as_str);
                        let finish_reason = params.get("finishReason").and_then(Value::as_str);
                        match (final_response, finish_reason) {
                            (Some(_), Some(reason)) if !reason.is_empty() => {}
                            _ => {
                                return Err(SdkClientError::Protocol(
                                    "Invalid session.query.completed result".to_owned(),
                                ));
                            }
                        }
                        // Failure completion can precede handler settlement;
                        // its lifecycle is queued before the RPC response.
                        while !activity.command_done {
                            match subscription.try_next() {
                                None => break,
                                Some(queued) => {
                                    activity.record(queued, &options.on_notification)?;
                                }
                            }
                        }
                        return activity.result(Some((
                            final_response.unwrap_or_default().to_owned(),
                            finish_reason.unwrap_or_default().to_owned(),
                        )));
                    }
                    activity.record(notification, &options.on_notification)?;
                }
            }
            SessionQueryOutcome::Prompt { message_id } => {
                let mut activity = RunActivity {
                    command_done: false,
                    received: false,
                    events: Vec::new(),
                    notifications: Vec::new(),
                    session_id: self.id.clone(),
                    receipt: RunReceipt::Message { message_id },
                };
                loop {
                    let notification = subscription.next().await?;
                    if !activity.record(notification.clone(), &options.on_notification)? {
                        continue;
                    }
                    if notification.method == "session.status"
                        && notification.params.get("sessionId").and_then(Value::as_str)
                            == Some(self.id.as_str())
                        && notification.params.get("status").and_then(Value::as_str) == Some("idle")
                    {
                        break;
                    }
                }
                activity.result(None)
            }
        }
    }
}

/// Validate the provider-read fields of one wire turn-end reason.
fn validated_turn_end_reason(value: &Value) -> Result<(), SdkClientError> {
    let Some(object) = value.as_object() else {
        return Err(SdkClientError::Protocol(format!(
            "turn/end carried no reason envelope: {}",
            compact_json(value)
        )));
    };
    let Some(kind) = object.get("kind").and_then(Value::as_str) else {
        return Err(SdkClientError::Protocol(format!(
            "turn/end carried no reason envelope: {}",
            compact_json(value)
        )));
    };
    if kind == "aborted" {
        let reason = object.get("reason");
        let reason_kind = reason
            .and_then(|reason| reason.as_object())
            .and_then(|reason| reason.get("kind"))
            .and_then(Value::as_str);
        let Some(reason_kind) = reason_kind else {
            return Err(SdkClientError::Protocol(format!(
                "turn/end carried a malformed aborted reason: {}",
                compact_json(value)
            )));
        };
        match reason_kind {
            "user" | "parent" | "disposed" | "legacy" => {}
            "hook" => {
                let has_reason = reason
                    .and_then(|reason| reason.as_object())
                    .and_then(|reason| reason.get("reason"))
                    .and_then(Value::as_str)
                    .is_some();
                if !has_reason {
                    return Err(SdkClientError::Protocol(format!(
                        "turn/end carried a malformed hook abort reason: {}",
                        compact_json(value)
                    )));
                }
            }
            _ => {
                return Err(SdkClientError::Protocol(format!(
                    "turn/end carried an unknown abort reason: {}",
                    compact_json(value)
                )));
            }
        }
    }
    Ok(())
}

/// Validate the event envelope and assistant/turn fields consumed by SDK readers.
pub fn validated_session_event(value: &Value) -> Result<Value, SdkClientError> {
    let Some(object) = value.as_object() else {
        return Err(SdkClientError::Protocol(format!(
            "session.event carried no event envelope: {}",
            compact_json(value)
        )));
    };
    let Some(kind) = object.get("type").and_then(Value::as_str) else {
        return Err(SdkClientError::Protocol(format!(
            "session.event carried no event envelope: {}",
            compact_json(value)
        )));
    };
    // The one variant this module reads into (finalResponse) must carry
    // kind-tagged content blocks; other variants pass through under their
    // envelope shape.
    if kind == "assistant/message" {
        let content = object
            .get("data")
            .filter(|data| data.is_object())
            .and_then(|data| data.get("message"))
            .filter(|message| message.is_object())
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array);
        let valid = content.is_some_and(|content| {
            content.iter().all(|block| {
                block
                    .as_object()
                    .is_some_and(|block| block.get("type").and_then(Value::as_str).is_some())
            })
        });
        if !valid {
            return Err(SdkClientError::Protocol(format!(
                "assistant/message event carried malformed content: {}",
                compact_json(value)
            )));
        }
    }
    if kind == "turn/end" {
        let Some(data) = object.get("data").filter(|data| data.is_object()) else {
            return Err(SdkClientError::Protocol(format!(
                "turn/end event carried malformed data: {}",
                compact_json(value)
            )));
        };
        validated_turn_end_reason(data.get("reason").unwrap_or(&Value::Null))?;
    }
    Ok(value.clone())
}

/// Whether a raw session event is the durable enqueue receipt for `messageId`.
fn is_inbox_receipt(value: &Value, message_id: &str) -> bool {
    if value.get("type").and_then(Value::as_str) != Some("agent/inbox/spliced") {
        return false;
    }
    let Some(inserted) = value
        .get("data")
        .filter(|data| data.is_object())
        .and_then(|data| data.get("inserted"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    inserted.iter().any(|message| {
        message
            .as_object()
            .is_some_and(|message| message.get("id").and_then(Value::as_str) == Some(message_id))
    })
}

/// Extract the concatenated text of the last assistant message.
pub fn final_response(events: &[Value]) -> String {
    for event in events.iter().rev() {
        if event.get("type").and_then(Value::as_str) != Some("assistant/message") {
            continue;
        }
        let content = event
            .get("data")
            .and_then(|data| data.get("message"))
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array);
        if let Some(content) = content {
            return content
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("");
        }
        return String::new();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn final_response_concatenates_last_assistant_text() {
        let events = vec![
            json!({"type": "assistant/message", "data": {"message": {"content": [
                {"type": "text", "text": "first"},
            ]}}}),
            json!({"type": "assistant/message", "data": {"message": {"content": [
                {"type": "text", "text": "hel"},
                {"type": "image", "data": "x"},
                {"type": "text", "text": "lo"},
            ]}}}),
        ];
        assert_eq!(final_response(&events), "hello");
        assert_eq!(final_response(&[]), "");
    }

    #[test]
    fn session_event_validation_text_exact() {
        let error = validated_session_event(&json!(null)).unwrap_err();
        assert_eq!(
            error.message(),
            "session.event carried no event envelope: null"
        );
        let malformed =
            json!({"type": "assistant/message", "data": {"message": {"content": "no"}}});
        let error = validated_session_event(&malformed).unwrap_err();
        assert_eq!(
            error.message(),
            format!(
                "assistant/message event carried malformed content: {}",
                compact_json(&malformed)
            )
        );
        // Reason-envelope errors stringify the reason itself, not the event.
        let unknown_reason = json!({"kind": "aborted", "reason": {"kind": "mystery"}});
        let unknown_abort = json!({"type": "turn/end", "data": {"reason": unknown_reason.clone()}});
        let error = validated_session_event(&unknown_abort).unwrap_err();
        assert_eq!(
            error.message(),
            format!(
                "turn/end carried an unknown abort reason: {}",
                compact_json(&unknown_reason)
            )
        );
        let hook_reason = json!({"kind": "aborted", "reason": {"kind": "hook"}});
        let hook = json!({"type": "turn/end", "data": {"reason": hook_reason.clone()}});
        let error = validated_session_event(&hook).unwrap_err();
        assert_eq!(
            error.message(),
            format!(
                "turn/end carried a malformed hook abort reason: {}",
                compact_json(&hook_reason)
            )
        );
    }

    #[test]
    fn inbox_receipt_matching() {
        let receipt = json!({"type": "agent/inbox/spliced", "data": {"inserted": [{"id": "m1"}]}});
        assert!(is_inbox_receipt(&receipt, "m1"));
        assert!(!is_inbox_receipt(&receipt, "m2"));
        assert!(!is_inbox_receipt(&json!({"type": "other"}), "m1"));
    }
}
