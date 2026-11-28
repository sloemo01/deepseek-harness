use super::types::{AbortSignal, ContentBlock, SubagentResult, SubagentStopReason};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};
use uuid::Uuid;

pub type JsonObject = Map<String, Value>;
pub type AsyncInput = Box<dyn AsyncRead + Send + Unpin>;
pub type AsyncOutput = Box<dyn AsyncWrite + Send + Unpin>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CodexPermissionMode {
    #[default]
    Never,
    ApproveForMe,
    DangerouslyBypassApprovalsAndSandbox,
}

impl CodexPermissionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::ApproveForMe => "approve-for-me",
            Self::DangerouslyBypassApprovalsAndSandbox => {
                "dangerously-bypass-approvals-and-sandbox"
            }
        }
    }

    /// Native non-interactive Codex modes mapped to official `thread/start` fields.
    pub fn thread_params(self) -> JsonObject {
        match self {
            Self::Never => json!({"approvalPolicy":"never"}),
            Self::ApproveForMe => json!({
                "approvalPolicy":"on-request",
                "approvalsReviewer":"auto_review",
                "sandbox":"workspace-write"
            }),
            Self::DangerouslyBypassApprovalsAndSandbox => json!({
                "approvalPolicy":"never",
                "sandbox":"danger-full-access"
            }),
        }
        .as_object()
        .expect("permission parameters are objects")
        .clone()
    }
}

pub const CODEX_PERMISSION_MODES: [CodexPermissionMode; 3] = [
    CodexPermissionMode::Never,
    CodexPermissionMode::ApproveForMe,
    CodexPermissionMode::DangerouslyBypassApprovalsAndSandbox,
];
pub const DEFAULT_CODEX_PERMISSION_MODE: CodexPermissionMode = CodexPermissionMode::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireCategory {
    Limit,
    AccessPolicy,
    Service,
    Transport,
    ProductError,
    InvalidResult,
    Unknown,
}

impl WireCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Limit => "limit",
            Self::AccessPolicy => "access-policy",
            Self::Service => "service",
            Self::Transport => "transport",
            Self::ProductError => "product-error",
            Self::InvalidResult => "invalid-result",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireStage {
    TurnStart,
    Turn,
}

impl WireStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TurnStart => "turn-start",
            Self::Turn => "turn",
        }
    }
}

/// Product facts owned by the Codex wire after publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexWireFailureFacts {
    pub stage: WireStage,
    pub category: WireCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedFailureInfo {
    pub category: WireCategory,
    pub http_status: Option<u16>,
    pub max_tokens: bool,
    pub sandbox_failure: bool,
}

impl ParsedFailureInfo {
    const UNKNOWN: Self = Self {
        category: WireCategory::Unknown,
        http_status: None,
        max_tokens: false,
        sandbox_failure: false,
    };
}

#[derive(Debug, Clone, PartialEq)]
pub struct WireError {
    pub message: String,
    pub code: Option<i64>,
    pub data: Option<Value>,
}

impl WireError {
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            data: None,
        }
    }

    pub fn response(code: Option<i64>, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            message: message.into(),
            code,
            data,
        }
    }
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for WireError {}

impl From<String> for WireError {
    fn from(message: String) -> Self {
        Self::transport(message)
    }
}

fn object<'a>(value: &'a Value, label: &str) -> Result<&'a JsonObject, String> {
    value
        .as_object()
        .ok_or_else(|| format!("subagent-codex: app-server returned invalid {label}"))
}

fn string(value: Option<&Value>, label: &str) -> Result<String, String> {
    match value.and_then(Value::as_str) {
        Some(text) if !text.is_empty() => Ok(text.into()),
        _ => Err(format!(
            "subagent-codex: app-server returned invalid {label}"
        )),
    }
}

fn object_params(value: Option<&Value>) -> JsonObject {
    match value {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

/// Select the unattended approval decision exactly as the protocol adapter does:
/// no list means decline, cancel outranks decline, and every other shape fails closed.
pub fn unattended_decision(params: &JsonObject) -> Result<&'static str, String> {
    let available = params.get("availableDecisions");
    if available.is_none() || available == Some(&Value::Null) {
        return Ok("decline");
    }
    if let Some(values) = available.and_then(Value::as_array) {
        if values.iter().any(|value| value == "cancel") {
            return Ok("cancel");
        }
        if values.iter().any(|value| value == "decline") {
            return Ok("decline");
        }
    }
    Err("subagent-codex: app-server offered no unattended approval decision".into())
}

fn numeric_http_status(value: Option<&Value>) -> Option<u16> {
    let number = value?.as_number()?;
    let integer = if let Some(value) = number.as_u64() {
        value
    } else if let Some(value) = number.as_i64() {
        u64::try_from(value).ok()?
    } else {
        let value = number.as_f64()?;
        if value.fract() != 0.0 || !value.is_finite() {
            return None;
        }
        if value > u64::MAX as f64 {
            return None;
        }
        value as u64
    };
    u16::try_from(integer).ok()
}

fn object_failure_info(value: &JsonObject) -> ParsedFailureInfo {
    if value.len() != 1 {
        return ParsedFailureInfo::UNKNOWN;
    }
    let (category, detail) = value.iter().next().expect("one key checked");
    let Some(fields) = detail.as_object() else {
        return ParsedFailureInfo::UNKNOWN;
    };
    match category.as_str() {
        "httpConnectionFailed"
        | "responseStreamConnectionFailed"
        | "responseStreamDisconnected"
        | "responseTooManyFailedAttempts" => ParsedFailureInfo {
            category: WireCategory::Transport,
            http_status: numeric_http_status(fields.get("httpStatusCode")),
            max_tokens: false,
            sandbox_failure: false,
        },
        "activeTurnNotSteerable" => ParsedFailureInfo {
            category: WireCategory::ProductError,
            ..ParsedFailureInfo::UNKNOWN
        },
        _ => ParsedFailureInfo::UNKNOWN,
    }
}

/// Classify the product-owned `codexErrorInfo` failure vocabulary.
pub fn failure_info(turn: &JsonObject) -> ParsedFailureInfo {
    if turn.get("status") != Some(&Value::String("failed".into())) {
        return ParsedFailureInfo::UNKNOWN;
    }
    let Some(error) = turn.get("error").and_then(Value::as_object) else {
        return ParsedFailureInfo::UNKNOWN;
    };
    let info = error.get("codexErrorInfo");
    if let Some(info) = info.and_then(Value::as_str) {
        return match info {
            "contextWindowExceeded" => ParsedFailureInfo {
                category: WireCategory::Limit,
                max_tokens: true,
                ..ParsedFailureInfo::UNKNOWN
            },
            "sessionBudgetExceeded" | "usageLimitExceeded" => ParsedFailureInfo {
                category: WireCategory::Limit,
                ..ParsedFailureInfo::UNKNOWN
            },
            "serverOverloaded" | "internalServerError" => ParsedFailureInfo {
                category: WireCategory::Service,
                ..ParsedFailureInfo::UNKNOWN
            },
            "cyberPolicy" | "misalignmentPolicyViolation" | "unauthorized" => ParsedFailureInfo {
                category: WireCategory::AccessPolicy,
                ..ParsedFailureInfo::UNKNOWN
            },
            "badRequest" | "threadRollbackFailed" | "other" => ParsedFailureInfo {
                category: WireCategory::ProductError,
                ..ParsedFailureInfo::UNKNOWN
            },
            "sandboxError" => ParsedFailureInfo {
                category: WireCategory::AccessPolicy,
                sandbox_failure: true,
                ..ParsedFailureInfo::UNKNOWN
            },
            _ => ParsedFailureInfo::UNKNOWN,
        };
    }
    info.and_then(Value::as_object)
        .map(object_failure_info)
        .unwrap_or(ParsedFailureInfo::UNKNOWN)
}

pub type UnattendedRequest = &'static str;
pub type UnattendedDecisionText = &'static str;

pub fn unattended_diagnostic(
    mode: CodexPermissionMode,
    request: &str,
    decision: &str,
    reason: &str,
) -> String {
    format!(
        "Codex unattended decision (mode: {}; request: {request}; decision: {decision}): {reason}",
        mode.as_str()
    )
}

/// Pick the terminal answer exactly as the wire does: final agent-message item
/// beats a completed-item partial answer; unphased text is the compatibility fallback.
pub fn terminal_answer(
    final_answer: Option<&str>,
    partial_answer: Option<&str>,
    unphased: Option<&str>,
) -> Option<String> {
    final_answer
        .or(partial_answer)
        .or(unphased)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

#[derive(Debug)]
struct TurnCompletion {
    params: JsonObject,
    order: u64,
}

struct EarlyNotification {
    method: String,
    params: JsonObject,
    order: u64,
}

struct PendingDiagnostic {
    order: u64,
    request: &'static str,
    decision: &'static str,
    reason: &'static str,
}

#[derive(Default)]
struct WireState {
    thread_id: Option<String>,
    turn_id: Option<String>,
    pending_turn_id: Option<String>,
    turn_completion_started: bool,
    turn_completion: Option<oneshot::Sender<TurnCompletion>>,
    early_turn_notifications: Vec<EarlyNotification>,
    last_final_answer: Option<String>,
    last_partial_answer: Option<String>,
    last_unphased_answer: Option<String>,
    diagnostic: Option<String>,
    failure: Option<CodexWireFailureFacts>,
    diagnostic_order: u64,
    observation_order: u64,
    pending_diagnostic: Option<PendingDiagnostic>,
    input_ended: bool,
    terminal_observed: bool,
    closed: bool,
}

struct WireInner {
    state: Mutex<WireState>,
    fatal_tx: watch::Sender<Option<String>>,
    transport_failure: Mutex<Option<WireError>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, WireError>>>>,
    output: AsyncMutex<AsyncOutput>,
    permission_mode: CodexPermissionMode,
}

impl WireInner {
    fn fatal(&self) -> Option<String> {
        self.fatal_tx.borrow().clone()
    }

    fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        if self.fatal().is_none() {
            let _ = self.fatal_tx.send(Some(message));
        }
    }

    fn transport_fail(&self, error: WireError) {
        {
            let mut stored = self
                .transport_failure
                .lock()
                .expect("transport failure poisoned");
            if stored.is_none() {
                *stored = Some(error.clone());
            }
        }
        let pending = std::mem::take(&mut *self.pending.lock().expect("pending poisoned"));
        let first = self
            .transport_failure
            .lock()
            .expect("transport failure poisoned")
            .clone()
            .unwrap_or(error);
        for (_, waiter) in pending {
            let _ = waiter.send(Err(first.clone()));
        }
    }

    fn next_observation_order(&self) -> u64 {
        let mut state = self.state.lock().expect("wire state poisoned");
        state.observation_order += 1;
        state.observation_order
    }
}

fn js_json(value: Option<&Value>) -> String {
    value.map_or_else(|| "undefined".into(), |value| value.to_string())
}

fn js_display(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                other => js_display(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn valid_id(value: Option<&Value>) -> Option<Value> {
    match value {
        Some(id @ Value::String(_)) | Some(id @ Value::Number(_)) => Some(id.clone()),
        _ => None,
    }
}

fn id_key(id: &Value) -> String {
    serde_json::to_string(id).expect("JSON-RPC id serializes")
}

/// One app-server connection and its single ephemeral thread/turn.
///
/// This is a direct port of the TypeScript product adapter. It deliberately
/// exposes no generic request surface beyond the fixed Codex operations.
pub struct CodexAppServerWire {
    inner: Arc<WireInner>,
    input: Mutex<Option<AsyncInput>>,
    reader: Mutex<Option<tokio::task::JoinHandle<()>>>,
    permission_mode: CodexPermissionMode,
    model: Option<String>,
}

impl CodexAppServerWire {
    pub fn new(
        input: AsyncInput,
        output: AsyncOutput,
        permission_mode: CodexPermissionMode,
        model: Option<String>,
    ) -> Self {
        let (fatal_tx, _) = watch::channel(None);
        Self {
            inner: Arc::new(WireInner {
                state: Mutex::new(WireState::default()),
                fatal_tx,
                transport_failure: Mutex::new(None),
                pending: Mutex::new(HashMap::new()),
                output: AsyncMutex::new(output),
                permission_mode,
            }),
            input: Mutex::new(Some(input)),
            reader: Mutex::new(None),
            permission_mode,
            model,
        }
    }

    /// Start reading app-server frames. Idempotent.
    pub fn start(&self) {
        let mut reader_slot = self.reader.lock().expect("reader poisoned");
        if reader_slot.is_some() {
            return;
        }
        let input = self.input.lock().expect("input poisoned").take();
        let Some(mut input) = input else {
            return;
        };
        let inner = self.inner.clone();
        reader_slot.replace(tokio::spawn(async move {
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match input.read(&mut chunk).await {
                    Ok(0) => {
                        process_buffer(&inner, &mut bytes, true).await;
                        {
                            let mut state = inner.state.lock().expect("wire state poisoned");
                            state.input_ended = true;
                        }
                        inner.fail("subagent-codex: app-server protocol stream closed");
                        inner.transport_fail(WireError::transport("JSON-RPC input closed"));
                        break;
                    }
                    Ok(count) => {
                        bytes.extend_from_slice(&chunk[..count]);
                        process_buffer(&inner, &mut bytes, false).await;
                    }
                    Err(error) => {
                        let message = error.to_string();
                        inner.fail(message.clone());
                        inner.transport_fail(WireError::transport(message));
                        break;
                    }
                }
            }
        }));
    }

    /// Whether protocol output ended before a terminal turn notification.
    pub fn ended_before_terminal(&self) -> bool {
        let state = self.inner.state.lock().expect("wire state poisoned");
        state.input_ended && !state.terminal_observed
    }

    /// Perform the required app-server initialize/initialized handshake.
    pub async fn initialize(&self, signal: &AbortSignal) -> Result<(), WireError> {
        let response = self
            .guarded(
                self.transport_request(
                    "initialize",
                    json!({
                        "clientInfo": {
                            "name": "deepseek-harness",
                            "title": "DeepSeek Harness",
                            "version": "0.0.1",
                        },
                        "capabilities": {
                            "experimentalApi": false,
                            "requestAttestation": false,
                        },
                    })
                    .as_object()
                    .expect("initialize params object")
                    .clone(),
                    Some(signal),
                ),
                signal,
            )
            .await?;
        object(&response, "initialize response").map_err(WireError::transport)?;
        self.notify("initialized", None).await?;
        self.guarded(self.flush(), signal).await
    }

    /// Create the run's private ephemeral thread and retain its identity.
    pub async fn start_thread(&self, cwd: &str, signal: &AbortSignal) -> Result<(), WireError> {
        let mut params = json!({
            "cwd": cwd,
            "ephemeral": true,
        })
        .as_object()
        .expect("thread params object")
        .clone();
        if let Some(model) = &self.model {
            params.insert("model".into(), Value::String(model.clone()));
        }
        for (key, value) in self.permission_mode.thread_params() {
            params.insert(key, value);
        }
        let response = self
            .guarded(
                self.transport_request("thread/start", params, Some(signal)),
                signal,
            )
            .await?;
        let response_object =
            object(&response, "thread/start response").map_err(WireError::transport)?;
        let thread = object(
            response_object.get("thread").unwrap_or(&Value::Null),
            "thread/start thread",
        )
        .map_err(WireError::transport)?;
        let id =
            string(thread.get("id"), "thread/start thread id").map_err(WireError::transport)?;
        if thread.get("ephemeral") != Some(&Value::Bool(true)) {
            return Err(WireError::transport(
                "subagent-codex: app-server did not create an ephemeral thread",
            ));
        }
        self.inner
            .state
            .lock()
            .expect("wire state poisoned")
            .thread_id = Some(id);
        Ok(())
    }

    /// Submit the one text-only task and wait for this thread/turn's terminal notification.
    pub async fn run_turn(
        &self,
        texts: &[String],
        signal: &AbortSignal,
    ) -> Result<SubagentResult, WireError> {
        let (sender, receiver) = oneshot::channel();
        let thread_id = {
            let mut state = self.inner.state.lock().expect("wire state poisoned");
            state.turn_completion_started = true;
            state.turn_completion = Some(sender);
            state.thread_id.clone()
        };
        let Some(thread_id) = thread_id else {
            self.record_failure(WireStage::TurnStart, WireCategory::Unknown, None);
            return Err(WireError::transport(
                "subagent-codex: app-server referenced a turn before thread/start",
            ));
        };

        let input = texts
            .iter()
            .map(|text| json!({"type":"text","text":text,"text_elements":[]}))
            .collect::<Vec<_>>();
        let turn_id = match self
            .guarded(
                self.transport_request(
                    "turn/start",
                    json!({"threadId":thread_id,"input":input})
                        .as_object()
                        .expect("turn params object")
                        .clone(),
                    Some(signal),
                ),
                signal,
            )
            .await
            .and_then(|response| {
                let response_object = object(&response, "turn/start response")?;
                let turn = object(
                    response_object.get("turn").unwrap_or(&Value::Null),
                    "turn/start turn",
                )?;
                let id = string(turn.get("id"), "turn/start turn id")?;
                self.commit_turn_id(&id)?;
                Ok(id)
            }) {
            Ok(id) => id,
            Err(error) => {
                self.record_failure(WireStage::TurnStart, WireCategory::Unknown, None);
                return Err(error);
            }
        };
        let _ = turn_id;

        let completion_wait = async {
            receiver
                .await
                .map_err(|_| WireError::transport("JSON-RPC transport closed"))
        };
        let completed = match self.guarded(completion_wait, signal).await {
            Ok(completed) => completed,
            Err(error) => {
                self.record_failure(WireStage::Turn, WireCategory::Unknown, None);
                return Err(error);
            }
        };
        let terminal = match object(
            completed.params.get("turn").unwrap_or(&Value::Null),
            "turn/completed turn",
        ) {
            Ok(terminal) => terminal.clone(),
            Err(error) => {
                self.record_failure(WireStage::Turn, WireCategory::Unknown, None);
                return Err(WireError::transport(error));
            }
        };
        let status = terminal.get("status");
        if status != Some(&Value::String("completed".into())) {
            let parsed = failure_info(&terminal);
            self.record_failure(WireStage::Turn, parsed.category, parsed.http_status);
            if parsed.sandbox_failure {
                self.record_diagnostic(
                    "sandbox execution",
                    "failed",
                    "Codex reported a sandbox failure",
                    Some(completed.order),
                );
            }
            if parsed.max_tokens {
                return Ok(SubagentResult::new(
                    self.collect_output(),
                    SubagentStopReason::MaxTokens,
                ));
            }
            let detail = if status == Some(&Value::String("failed".into())) {
                format!(": {}", parsed.category.as_str())
            } else {
                String::new()
            };
            return Err(WireError::transport(format!(
                "subagent-codex: Codex turn ended with status {}{detail}",
                js_display(status)
            )));
        }
        let output = self.collect_output();
        if output.is_empty() {
            self.record_failure(WireStage::Turn, WireCategory::InvalidResult, None);
            return Err(WireError::transport(
                "subagent-codex: Codex completed without an answer",
            ));
        }
        Ok(SubagentResult::new(output, SubagentStopReason::Completed))
    }

    /// Best-effort remote cancellation. Local settlement and process teardown
    /// remain authoritative when the child no longer accepts protocol requests.
    pub fn interrupt(&self) {
        let (thread_id, turn_id, closed) = {
            let state = self.inner.state.lock().expect("wire state poisoned");
            (state.thread_id.clone(), state.turn_id.clone(), state.closed)
        };
        let (Some(thread_id), Some(turn_id)) = (thread_id, turn_id) else {
            return;
        };
        if closed {
            return;
        }
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let params = json!({"threadId":thread_id,"turnId":turn_id})
                .as_object()
                .expect("interrupt params object")
                .clone();
            let _ = transport_request(&inner, "turn/interrupt", params, None).await;
        });
    }

    /// The best non-commentary answer observed so far, preserving exact bytes.
    pub fn collect_output(&self) -> Vec<ContentBlock> {
        let state = self.inner.state.lock().expect("wire state poisoned");
        terminal_answer(
            state.last_final_answer.as_deref(),
            state.last_partial_answer.as_deref(),
            state.last_unphased_answer.as_deref(),
        )
        .map(|text| vec![ContentBlock::text(text)])
        .unwrap_or_default()
    }

    /// The latest safe unattended permission fact observed for this run.
    pub fn collect_diagnostic(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .expect("wire state poisoned")
            .diagnostic
            .clone()
    }

    /// The structured failure fact observed for this published turn.
    pub fn collect_failure(&self) -> Option<CodexWireFailureFacts> {
        self.inner
            .state
            .lock()
            .expect("wire state poisoned")
            .failure
            .clone()
    }

    /// Detach JSON-RPC listeners and reject outstanding requests. Idempotent.
    /// Streams are not destroyed, as in the TypeScript transport.
    pub fn close(&self) {
        let mut state = self.inner.state.lock().expect("wire state poisoned");
        if state.closed {
            return;
        }
        state.closed = true;
        drop(state);
        if let Some(reader) = self.reader.lock().expect("reader poisoned").take() {
            reader.abort();
        }
        self.inner
            .transport_fail(WireError::transport("JSON-RPC transport closed"));
    }

    /// End the child stdin stream owned by this wire. This is the Rust split of
    /// the TypeScript child's shared Writable facade.
    pub async fn end_input(&self) -> std::io::Result<()> {
        let mut output = self.inner.output.lock().await;
        output.shutdown().await
    }

    async fn flush(&self) -> Result<(), WireError> {
        let mut output = self.inner.output.lock().await;
        output.flush().await.map_err(|error| {
            let message = error.to_string();
            self.inner.fail(message.clone());
            WireError::transport(message)
        })
    }

    async fn guarded<F, T>(&self, pending: F, signal: &AbortSignal) -> Result<T, WireError>
    where
        F: Future<Output = Result<T, WireError>>,
    {
        if let Some(message) = self.inner.fatal() {
            return Err(WireError::transport(message));
        }
        if signal.aborted() {
            return Err(WireError::transport(signal.app_server_abort_message()));
        }
        let fatal_wait = async {
            let mut receiver = self.inner.fatal_tx.subscribe();
            let _ = receiver.wait_for(Option::is_some).await;
            receiver
                .borrow()
                .clone()
                .unwrap_or_else(|| "subagent-codex: app-server protocol stream closed".into())
        };
        tokio::pin!(pending);
        tokio::select! {
            result = &mut pending => {
                // Promise.race semantics matter when several frames arrive in one chunk:
                // already-queued cancellation/fatal rejections remain authoritative over
                // a subsequently resolved operation.
                if signal.aborted() {
                    Err(WireError::transport(signal.app_server_abort_message()))
                } else if let Some(message) = self.inner.fatal() {
                    Err(WireError::transport(message))
                } else {
                    result
                }
            },
            message = fatal_wait => Err(WireError::transport(message)),
            _ = signal.cancelled() => Err(WireError::transport(signal.app_server_abort_message())),
        }
    }

    async fn transport_request(
        &self,
        method: &str,
        params: JsonObject,
        signal: Option<&AbortSignal>,
    ) -> Result<Value, WireError> {
        transport_request(&self.inner, method, params, signal).await
    }

    async fn notify(&self, method: &str, params: Option<JsonObject>) -> Result<(), WireError> {
        let mut frame = Map::new();
        frame.insert("jsonrpc".into(), Value::String("2.0".into()));
        frame.insert("method".into(), Value::String(method.into()));
        if let Some(params) = params {
            frame.insert("params".into(), Value::Object(params));
        }
        write_frame(&self.inner, Value::Object(frame)).await
    }

    fn record_failure(&self, stage: WireStage, category: WireCategory, http_status: Option<u16>) {
        self.inner
            .state
            .lock()
            .expect("wire state poisoned")
            .failure = Some(CodexWireFailureFacts {
            stage,
            category,
            http_status,
        });
    }

    fn commit_turn_id(&self, id: &str) -> Result<(), String> {
        let (pending_diagnostic, notifications) = {
            let mut state = self.inner.state.lock().expect("wire state poisoned");
            if state
                .pending_turn_id
                .as_deref()
                .is_some_and(|pending| pending != id)
            {
                return Err(
                    "subagent-codex: turn/start response did not match the active turn".into(),
                );
            }
            state.turn_id = Some(id.into());
            (
                state.pending_diagnostic.take(),
                std::mem::take(&mut state.early_turn_notifications),
            )
        };
        if let Some(pending) = pending_diagnostic {
            self.record_diagnostic(
                pending.request,
                pending.decision,
                pending.reason,
                Some(pending.order),
            );
        }
        for notification in notifications {
            handle_notification(
                &self.inner,
                self.permission_mode,
                &notification.method,
                notification.params,
                Some(notification.order),
            )?;
        }
        Ok(())
    }

    fn record_diagnostic(
        &self,
        request: &'static str,
        decision: &'static str,
        reason: &'static str,
        order: Option<u64>,
    ) {
        record_diagnostic(
            &self.inner,
            self.permission_mode,
            request,
            decision,
            reason,
            order,
        );
    }
}

impl Drop for CodexAppServerWire {
    fn drop(&mut self) {
        if let Some(reader) = self.reader.lock().expect("reader poisoned").take() {
            reader.abort();
        }
    }
}

async fn write_frame(inner: &Arc<WireInner>, frame: Value) -> Result<(), WireError> {
    let bytes = format!("{}\n", frame);
    let mut output = inner.output.lock().await;
    if let Err(error) = output.write_all(bytes.as_bytes()).await {
        let message = error.to_string();
        inner.fail(message.clone());
        inner.transport_fail(WireError::transport(message.clone()));
        return Err(WireError::transport(message));
    }
    if let Err(error) = output.flush().await {
        let message = error.to_string();
        inner.fail(message.clone());
        inner.transport_fail(WireError::transport(message.clone()));
        return Err(WireError::transport(message));
    }
    Ok(())
}

async fn transport_request(
    inner: &Arc<WireInner>,
    method: &str,
    params: JsonObject,
    signal: Option<&AbortSignal>,
) -> Result<Value, WireError> {
    if let Some(failure) = inner
        .transport_failure
        .lock()
        .expect("transport failure poisoned")
        .clone()
    {
        return Err(failure);
    }
    if signal.is_some_and(AbortSignal::aborted) {
        return Err(WireError::transport(
            signal.expect("checked").json_rpc_abort_message(),
        ));
    }
    let id = format!("req_{}", Uuid::new_v4().simple());
    let key = Value::String(id.clone()).to_string();
    let (sender, receiver) = oneshot::channel();
    inner
        .pending
        .lock()
        .expect("pending poisoned")
        .insert(key.clone(), sender);
    let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    if let Err(error) = write_frame(inner, frame).await {
        inner.pending.lock().expect("pending poisoned").remove(&key);
        return Err(error);
    }
    let waiting = async {
        receiver
            .await
            .unwrap_or_else(|_| Err(WireError::transport("JSON-RPC transport closed")))
    };
    match signal {
        None => waiting.await,
        Some(signal) => {
            tokio::pin!(waiting);
            tokio::select! {
                result = &mut waiting => result,
                _ = signal.cancelled() => {
                    inner.pending.lock().expect("pending poisoned").remove(&key);
                    Err(WireError::transport(signal.json_rpc_abort_message()))
                }
            }
        }
    }
}

async fn process_buffer(inner: &Arc<WireInner>, bytes: &mut Vec<u8>, flush: bool) {
    loop {
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let end = match newline {
            Some(index) => index,
            None if flush => bytes.len(),
            None => break,
        };
        if end == bytes.len() && !flush && newline.is_none() {
            break;
        }
        let raw: Vec<u8> = bytes.drain(..end).collect();
        if newline.is_some() && !bytes.is_empty() {
            bytes.remove(0);
        }
        let line = String::from_utf8_lossy(&raw).trim().to_owned();
        if !line.is_empty() {
            handle_line(inner, &line).await;
        }
        if flush {
            break;
        }
    }
}

async fn handle_line(inner: &Arc<WireInner>, line: &str) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Value::Object(frame) = value else {
        return;
    };
    let id = valid_id(frame.get("id"));
    let method = frame
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match (id, method) {
        (Some(id), Some(method)) => {
            let params = object_params(frame.get("params"));
            let response = match handle_server_request(inner, &method, &params) {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err(message) => {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":message}})
                }
            };
            let _ = write_frame(inner, response).await;
        }
        (Some(id), None) => {
            let waiter = inner
                .pending
                .lock()
                .expect("pending poisoned")
                .remove(&id_key(&id));
            if let Some(waiter) = waiter {
                let response = match frame.get("error") {
                    Some(error @ Value::Object(_)) => {
                        let object = error.as_object().expect("matched object");
                        Err(WireError::response(
                            object.get("code").and_then(Value::as_i64),
                            object
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("JSON-RPC error"),
                            object.get("data").cloned(),
                        ))
                    }
                    _ => Ok(frame.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = waiter.send(response);
            }
        }
        (None, Some(method)) => {
            let params = object_params(frame.get("params"));
            if let Err(message) =
                handle_notification(inner, inner.permission_mode, &method, params, None)
            {
                inner.fail(message);
            }
        }
        (None, None) => {}
    }
}

fn handle_server_request(
    inner: &Arc<WireInner>,
    method: &str,
    params: &JsonObject,
) -> Result<Value, String> {
    let mode = inner.permission_mode;
    match server_request_result(inner, mode, method, params) {
        Ok(result) => Ok(result),
        Err(message) => {
            inner.fail(message.clone());
            Err(message)
        }
    }
}

fn server_request_result(
    inner: &Arc<WireInner>,
    mode: CodexPermissionMode,
    method: &str,
    params: &JsonObject,
) -> Result<Value, String> {
    match method {
        "item/commandExecution/requestApproval" => {
            let provisional = validate_run_ids(inner, params, false)?;
            let decision = unattended_decision(params)?;
            record_request_diagnostic(
                inner,
                mode,
                provisional,
                "command approval",
                if decision == "cancel" {
                    "cancelled"
                } else {
                    "declined"
                },
                "the provider does not grant interactive approval",
            );
            Ok(json!({"decision":decision}))
        }
        "item/fileChange/requestApproval" => {
            let provisional = validate_run_ids(inner, params, false)?;
            let decision = unattended_decision(params)?;
            record_request_diagnostic(
                inner,
                mode,
                provisional,
                "file approval",
                if decision == "cancel" {
                    "cancelled"
                } else {
                    "declined"
                },
                "the provider does not grant interactive approval",
            );
            Ok(json!({"decision":decision}))
        }
        "item/permissions/requestApproval" => {
            let provisional = validate_run_ids(inner, params, false)?;
            record_request_diagnostic(
                inner,
                mode,
                provisional,
                "permission grant",
                "denied",
                "the provider grants no additional turn permissions",
            );
            Ok(json!({"permissions":{},"scope":"turn"}))
        }
        "item/tool/requestUserInput" => {
            let provisional = validate_run_ids(inner, params, false)?;
            record_request_diagnostic(
                inner,
                mode,
                provisional,
                "user input",
                "empty response",
                "the provider does not collect interactive answers",
            );
            Ok(json!({"answers":{}}))
        }
        "mcpServer/elicitation/request" => {
            let provisional = validate_run_ids(inner, params, true)?;
            record_request_diagnostic(
                inner,
                mode,
                provisional,
                "MCP elicitation",
                "declined",
                "the provider does not collect interactive MCP input",
            );
            Ok(json!({"action":"decline","content":null,"_meta":null}))
        }
        _ => Err(format!(
            "subagent-codex: unsupported app-server request {}",
            serde_json::to_string(method).expect("method serializes")
        )),
    }
}

fn validate_run_ids(
    inner: &Arc<WireInner>,
    params: &JsonObject,
    nullable_turn: bool,
) -> Result<bool, String> {
    let mut state = inner.state.lock().expect("wire state poisoned");
    let referenced_thread_matches = match params.get("threadId") {
        None => state.thread_id.is_none(),
        Some(Value::String(id)) => Some(id.as_str()) == state.thread_id.as_deref(),
        Some(_) => false,
    };
    if !referenced_thread_matches {
        return Err("subagent-codex: app-server request referenced another thread".into());
    }
    if nullable_turn && params.get("turnId") == Some(&Value::Null) {
        return Ok(false);
    }
    let id = string(params.get("turnId"), "server request turn id")?;
    if state.turn_id.is_none() {
        observe_pending_turn_id(&mut state, &id)?;
        return Ok(true);
    }
    if Some(id.as_str()) != state.turn_id.as_deref() {
        return Err("subagent-codex: app-server request referenced another turn".into());
    }
    Ok(false)
}

fn observe_pending_turn_id(state: &mut WireState, id: &str) -> Result<(), String> {
    if !state.turn_completion_started {
        return Err("subagent-codex: app-server referenced a turn before turn/start".into());
    }
    if state
        .pending_turn_id
        .as_deref()
        .is_some_and(|pending| pending != id)
    {
        return Err("subagent-codex: app-server referenced conflicting turns".into());
    }
    state.pending_turn_id = Some(id.into());
    Ok(())
}

fn record_request_diagnostic(
    inner: &Arc<WireInner>,
    mode: CodexPermissionMode,
    provisional: bool,
    request: &'static str,
    decision: &'static str,
    reason: &'static str,
) {
    let order = inner.next_observation_order();
    if provisional {
        inner
            .state
            .lock()
            .expect("wire state poisoned")
            .pending_diagnostic = Some(PendingDiagnostic {
            order,
            request,
            decision,
            reason,
        });
        return;
    }
    record_diagnostic(inner, mode, request, decision, reason, Some(order));
}

fn record_diagnostic(
    inner: &Arc<WireInner>,
    mode: CodexPermissionMode,
    request: &'static str,
    decision: &'static str,
    reason: &'static str,
    order: Option<u64>,
) {
    let order = order.unwrap_or_else(|| inner.next_observation_order());
    let mut state = inner.state.lock().expect("wire state poisoned");
    if order < state.diagnostic_order {
        return;
    }
    state.diagnostic_order = order;
    state.diagnostic = Some(unattended_diagnostic(mode, request, decision, reason));
}

fn record_declined_item(
    inner: &Arc<WireInner>,
    mode: CodexPermissionMode,
    item: &JsonObject,
    order: Option<u64>,
) -> bool {
    let item_type = item.get("type").and_then(Value::as_str);
    let status = item.get("status").and_then(Value::as_str);
    if item_type == Some("commandExecution") && status == Some("declined") {
        record_diagnostic(
            inner,
            mode,
            "command execution",
            "declined",
            "Codex declined the command under the selected permission mode",
            order,
        );
        return true;
    }
    if item_type == Some("fileChange") && status == Some("declined") {
        record_diagnostic(
            inner,
            mode,
            "file change",
            "declined",
            "Codex declined the file change under the selected permission mode",
            order,
        );
        return true;
    }
    false
}

fn handle_notification(
    inner: &Arc<WireInner>,
    mode: CodexPermissionMode,
    method: &str,
    params: JsonObject,
    order: Option<u64>,
) -> Result<(), String> {
    if method == "turn/started" {
        let thread_id = string(params.get("threadId"), "turn/started thread id")?;
        let mut state = inner.state.lock().expect("wire state poisoned");
        if Some(thread_id.as_str()) != state.thread_id.as_deref() {
            return Ok(());
        }
        let turn = object(
            params.get("turn").unwrap_or(&Value::Null),
            "turn/started turn",
        )?;
        if state.turn_completion_started && state.turn_id.is_none() {
            let id = string(turn.get("id"), "turn/started turn id")?;
            observe_pending_turn_id(&mut state, &id)?;
        }
        return Ok(());
    }

    if method == "item/completed" {
        let thread_id = string(params.get("threadId"), "item/completed thread id")?;
        let mut early = None;
        {
            let mut state = inner.state.lock().expect("wire state poisoned");
            if Some(thread_id.as_str()) != state.thread_id.as_deref() {
                return Ok(());
            }
            let id = string(params.get("turnId"), "item/completed turn id")?;
            if state.turn_id.is_none() {
                if state.turn_completion_started {
                    observe_pending_turn_id(&mut state, &id)?;
                    let notification_order = {
                        state.observation_order += 1;
                        state.observation_order
                    };
                    early = Some(notification_order);
                } else {
                    return Ok(());
                }
            } else if Some(id.as_str()) != state.turn_id.as_deref() {
                return Ok(());
            }
        }
        if let Some(notification_order) = early {
            inner
                .state
                .lock()
                .expect("wire state poisoned")
                .early_turn_notifications
                .push(EarlyNotification {
                    method: method.into(),
                    params,
                    order: notification_order,
                });
            return Ok(());
        }
        let item = object(
            params.get("item").unwrap_or(&Value::Null),
            "item/completed item",
        )?;
        if record_declined_item(inner, mode, item, order) {
            return Ok(());
        }
        if item.get("type").and_then(Value::as_str) != Some("agentMessage") {
            return Ok(());
        }
        let Some(text) = item.get("text").and_then(Value::as_str) else {
            return Err("subagent-codex: app-server returned an invalid agent message".into());
        };
        let phase = item.get("phase");
        let mut state = inner.state.lock().expect("wire state poisoned");
        if phase == Some(&Value::String("final_answer".into())) {
            state.last_final_answer = Some(text.into());
        } else if phase == Some(&Value::String("partial_answer".into())) {
            state.last_partial_answer = Some(text.into());
        } else if phase == Some(&Value::Null) {
            state.last_unphased_answer = Some(text.into());
        } else if phase != Some(&Value::String("commentary".into())) {
            return Err(format!(
                "subagent-codex: app-server returned an unknown agent message phase {}",
                js_json(phase)
            ));
        }
        return Ok(());
    }

    if method != "turn/completed" {
        return Ok(());
    }
    let thread_id = string(params.get("threadId"), "turn/completed thread id")?;
    let mut completion = None;
    let mut early_order = None;
    {
        let mut state = inner.state.lock().expect("wire state poisoned");
        if Some(thread_id.as_str()) != state.thread_id.as_deref() {
            return Ok(());
        }
        let turn = object(
            params.get("turn").unwrap_or(&Value::Null),
            "turn/completed turn",
        )?;
        let id = string(turn.get("id"), "turn/completed turn id")?;
        if !state.turn_completion_started {
            return Ok(());
        }
        if state.turn_id.is_none() {
            observe_pending_turn_id(&mut state, &id)?;
            state.observation_order += 1;
            early_order = Some(state.observation_order);
        } else if id != state.turn_id.as_deref().unwrap_or_default() {
            return Ok(());
        } else {
            state.terminal_observed = true;
            if !matches!(
                turn.get("status").and_then(Value::as_str),
                Some("completed" | "interrupted" | "failed")
            ) {
                return Err(format!(
                    "subagent-codex: app-server returned invalid terminal turn status {}",
                    js_display(turn.get("status"))
                ));
            }
            completion = state.turn_completion.take();
        }
    }
    if let Some(order) = early_order {
        inner
            .state
            .lock()
            .expect("wire state poisoned")
            .early_turn_notifications
            .push(EarlyNotification {
                method: method.into(),
                params,
                order,
            });
        return Ok(());
    }
    if let Some(sender) = completion {
        let _ = sender.send(TurnCompletion {
            params,
            order: order.unwrap_or_else(|| inner.next_observation_order()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u041b::types::AbortController;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::io::{DuplexStream, duplex};

    fn json_object(value: Value) -> JsonObject {
        value.as_object().expect("test object").clone()
    }

    async fn read_frame(peer: &mut DuplexStream) -> Value {
        let mut buf = Vec::new();
        loop {
            let mut byte = [0u8];
            peer.read_exact(&mut byte).await.expect("read frame byte");
            if byte[0] == b'\n' {
                break;
            }
            buf.push(byte[0]);
        }
        serde_json::from_slice(&buf).expect("frame json")
    }

    async fn write_frames(peer: &mut DuplexStream, frames: &[Value]) {
        for frame in frames {
            peer.write_all(frame.to_string().as_bytes()).await.unwrap();
            peer.write_all(b"\n").await.unwrap();
        }
    }

    async fn initialize_wire() -> (DuplexStream, Arc<CodexAppServerWire>, AbortController) {
        let (app, mut peer_out) = duplex(8192);
        let (app_in, app_out) = tokio::io::split(app);
        let wire = Arc::new(CodexAppServerWire::new(
            Box::new(app_in),
            Box::new(app_out),
            CodexPermissionMode::Never,
            None,
        ));
        wire.start();
        let controller = AbortController::new();
        let signal = controller.signal();
        let initialize = {
            let wire = wire.clone();
            let signal = signal.clone();
            tokio::spawn(async move { wire.initialize(&signal).await })
        };
        let request = read_frame(&mut peer_out).await;
        assert_eq!(request["method"], "initialize");
        write_frames(
            &mut peer_out,
            &[json!({"id":request["id"],"result":{"userAgent":"codex-cli 0.153.4"}})],
        )
        .await;
        initialize.await.expect("join").expect("initialize");
        let initialized = read_frame(&mut peer_out).await;
        assert_eq!(initialized, json!({"jsonrpc":"2.0","method":"initialized"}));
        (peer_out, wire, controller)
    }

    #[test]
    fn text_failure_classification_is_exact() {
        let turn = json_object(
            json!({"status":"failed","error":{"codexErrorInfo":"contextWindowExceeded"}}),
        );
        let parsed = failure_info(&turn);
        assert_eq!(parsed.category, WireCategory::Limit);
        assert!(parsed.max_tokens);
        let sandbox =
            json_object(json!({"status":"failed","error":{"codexErrorInfo":"sandboxError"}}));
        assert!(failure_info(&sandbox).sandbox_failure);
        let http = json_object(
            json!({"status":"failed","error":{"codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":503}}}}),
        );
        let parsed = failure_info(&http);
        assert_eq!(parsed.category, WireCategory::Transport);
        assert_eq!(parsed.http_status, Some(503));
    }

    #[test]
    fn unattended_decisions_match_provider_order() {
        assert_eq!(unattended_decision(&Map::new()).unwrap(), "decline");
        assert_eq!(
            unattended_decision(&json_object(
                json!({"availableDecisions":["decline","cancel"]})
            ))
            .unwrap(),
            "cancel"
        );
        assert!(
            unattended_decision(&json_object(json!({"availableDecisions":["accept"]}))).is_err()
        );
        assert!(unattended_decision(&json_object(json!({"availableDecisions":"cancel"}))).is_err());
    }

    #[tokio::test]
    async fn handshake_and_thread_payloads_are_fixed() {
        let (mut peer, wire, controller) = initialize_wire().await;
        let signal = controller.signal();
        let starting = {
            let wire = wire.clone();
            tokio::spawn(async move { wire.start_thread("/tmp", &signal).await })
        };
        let request = read_frame(&mut peer).await;
        assert_eq!(request["method"], "thread/start");
        assert_eq!(
            request["params"],
            json!({"cwd":"/tmp","ephemeral":true,"approvalPolicy":"never"})
        );
        write_frames(
            &mut peer,
            &[json!({"id":request["id"],"result":{"thread":{"id":"thread-1","ephemeral":true}}})],
        )
        .await;
        starting.await.expect("join").expect("thread");
    }

    #[tokio::test]
    async fn final_answer_wins_and_completed_turn_finishes() {
        let (mut peer, wire, controller) = initialize_wire().await;
        let signal = controller.signal();
        let starting = {
            let wire = wire.clone();
            let signal = signal.clone();
            tokio::spawn(async move { wire.start_thread("/tmp", &signal).await })
        };
        let thread_start = read_frame(&mut peer).await;
        write_frames(
            &mut peer,
            &[json!({"id":thread_start["id"],"result":{"thread":{"id":"thread-1","ephemeral":true}}})],
        )
        .await;
        starting.await.expect("join").expect("thread");
        let signal = controller.signal();
        let running = {
            let wire = wire.clone();
            tokio::spawn(async move { wire.run_turn(&["do it".into()], &signal).await })
        };
        let turn_start = read_frame(&mut peer).await;
        assert_eq!(turn_start["method"], "turn/start");
        assert_eq!(
            turn_start["params"]["input"],
            json!([{"type":"text","text":"do it","text_elements":[]}])
        );
        write_frames(
            &mut peer,
            &[
                json!({"id":turn_start["id"],"result":{"turn":{"id":"turn-1"}}}),
                json!({"method":"item/completed","params":{"threadId":"thread-1","turnId":"turn-1","item":{"type":"agentMessage","text":"partial","phase":"partial_answer"}}}),
                json!({"method":"item/completed","params":{"threadId":"thread-1","turnId":"turn-1","item":{"type":"agentMessage","text":"final","phase":"final_answer"}}}),
                json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","status":"completed","error":null}}}),
            ],
        )
        .await;
        let result = running.await.expect("join").expect("run");
        assert_eq!(result.stop_reason, SubagentStopReason::Completed);
        assert_eq!(result.output, vec![ContentBlock::text("final")]);
    }
}
