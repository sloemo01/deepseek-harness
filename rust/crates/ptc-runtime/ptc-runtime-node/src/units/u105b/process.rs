//! Child-process evaluation state, bounded log capture, and terminal-result preparation.
//!
//! The JavaScript child couples these pieces through Node streams and
//! AsyncLocalStorage. Rust keeps the same sequential-evaluation state machine
//! explicit so process integration cannot accidentally accept overlapping runs
//! or use bindings after revocation.

use crate::units::u105a::output_json::{
    json_string_bytes_up_to, json_value_bytes_up_to, truncate_json_string_bytes,
};
use crate::units::u105a::{
    ProgramResult, ProgramTerminalError, ProgramTerminalErrorKind, encode_ptc_json_wire,
};
use serde_json::Value;

/// Ordered text capture under the shared outer JSON-byte budget. The sink
/// receives each admitted item eagerly; once exhausted, one fitting prefix is
/// emitted and the limit callback fires once.
pub struct LogBuffer {
    bytes: usize,
    entries: usize,
    truncated: bool,
    max_bytes: usize,
    sink: Box<dyn FnMut(String) + Send>,
    on_limit: Box<dyn FnMut() + Send>,
}

impl LogBuffer {
    pub fn new(
        max_bytes: usize,
        sink: Box<dyn FnMut(String) + Send>,
        on_limit: Box<dyn FnMut() + Send>,
    ) -> Self {
        Self {
            bytes: 2,
            entries: 0,
            truncated: false,
            max_bytes,
            sink,
            on_limit,
        }
    }

    pub fn push(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        let separator = usize::from(self.entries > 0);
        let available = self.max_bytes.saturating_sub(self.bytes + separator);
        match json_string_bytes_up_to(text, available) {
            Some(bytes) => {
                self.bytes += bytes + separator;
                self.entries += 1;
                (self.sink)(text.to_owned());
            }
            None => {
                self.truncated = true;
                let prefix = truncate_json_string_bytes(text, available);
                if !prefix.is_empty()
                    && let Some(prefix_bytes) = json_string_bytes_up_to(&prefix, available)
                {
                    self.bytes += prefix_bytes + separator;
                    self.entries += 1;
                    (self.sink)(prefix);
                }
                (self.on_limit)();
            }
        }
    }

    pub fn discard(&mut self) {
        self.truncated = true;
    }

    pub fn overflowed(&self) -> bool {
        self.truncated
    }
}

/// Mutable state of one child-side evaluation.
pub struct ChildEvaluation {
    pub logs: LogBuffer,
    pub max_output_bytes: usize,
    pub active: bool,
    pub reusable: bool,
    pub revoked: bool,
}

impl ChildEvaluation {
    pub fn new(
        max_output_bytes: usize,
        reusable: bool,
        sink: Box<dyn FnMut(String) + Send>,
        on_limit: Box<dyn FnMut() + Send>,
    ) -> Self {
        Self {
            logs: LogBuffer::new(max_output_bytes, sink, on_limit),
            max_output_bytes,
            active: true,
            reusable,
            revoked: false,
        }
    }

    /// Whether binding invocations and output are still accepted.
    pub fn accepts_calls(&self) -> bool {
        self.active && !self.revoked
    }

    /// Revocation does not itself settle `run`; the evaluation owner still owns
    /// completion, matching the TypeScript cancellation contract.
    pub fn revoke(&mut self) {
        if self.active {
            self.revoked = true;
        }
    }

    /// Finish the evaluation. The result is produced by the caller after this
    /// transition so pending async work observes `active == false` first.
    pub fn finish(&mut self) {
        self.active = false;
    }

    /// The child-side cancellation checkpoint used before user code starts and
    /// before delivering completion.
    pub fn can_continue(&mut self) -> bool {
        if !self.active {
            return false;
        }
        if !self.revoked {
            return true;
        }
        self.finish();
        false
    }
}

/// Sequential-evaluation guard for the child process.
#[derive(Default)]
pub struct ChildEvaluationGate {
    active: bool,
}

impl ChildEvaluationGate {
    pub fn begin(&mut self) -> Result<(), String> {
        if self.active {
            Err("overlapping PTC evaluation".into())
        } else {
            self.active = true;
            Ok(())
        }
    }

    pub fn end(&mut self) {
        self.active = false;
    }

    pub fn active(&self) -> bool {
        self.active
    }
}

fn prepare_failure(
    kind: ProgramTerminalErrorKind,
    message: &str,
    available_bytes: usize,
) -> ProgramResult {
    let retained = truncate_json_string_bytes(message, available_bytes);
    ProgramResult {
        value: None,
        output_truncated: (retained != message).then_some(true),
        error: Some(ProgramTerminalError {
            kind,
            message: retained,
        }),
    }
}

/// Prepare the program completion value for the run result. Only lossless JSON
/// crosses the process boundary, and terminal data is measured independently
/// before the host performs its combined output accounting.
pub fn prepare_completion(
    value: Option<&Value>,
    available_bytes: usize,
    max_output_bytes: usize,
) -> ProgramResult {
    let Some(value) = value else {
        return ProgramResult {
            value: None,
            output_truncated: None,
            error: None,
        };
    };
    let Ok(wire) = encode_ptc_json_wire(value, None) else {
        return prepare_failure(
            ProgramTerminalErrorKind::InvalidOutput,
            "program completion must be lossless JSON",
            available_bytes,
        );
    };
    if json_value_bytes_up_to(value, available_bytes).is_none() {
        return ProgramResult {
            value: None,
            output_truncated: None,
            error: Some(ProgramTerminalError {
                kind: ProgramTerminalErrorKind::OutputLimit,
                message: format!("completion value exceeded {max_output_bytes} bytes"),
            }),
        };
    }
    ProgramResult {
        value: Some(wire),
        output_truncated: None,
        error: None,
    }
}

/// Prepare one already-rendered thrown diagnostic. JavaScript stack extraction
/// belongs to the evaluator backend; this function owns the exact truncation
/// and outputTruncated behavior at the boundary.
pub fn prepare_exception_message(message: &str, available_bytes: usize) -> ProgramResult {
    prepare_failure(
        ProgramTerminalErrorKind::Exception,
        message,
        available_bytes,
    )
}

/// Environment initialization may complete successfully only while the first
/// run remains active and the host acknowledges it. This transition records
/// host acceptance atomically from the child's perspective.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitializationState {
    NotRequired,
    Pending,
    Accepted,
    EndedBeforeAcceptance,
}

impl InitializationState {
    pub fn accept(self, active: bool) -> Self {
        match (self, active) {
            (Self::Pending, true) => Self::Accepted,
            (Self::Pending, false) => Self::EndedBeforeAcceptance,
            (state, _) => state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn log_buffer_emits_prefix_and_limit_once() {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let limits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sent_sink = sent.clone();
        let limit_sink = limits.clone();
        let mut logs = LogBuffer::new(
            8,
            Box::new(move |text| sent_sink.lock().unwrap().push(text)),
            Box::new(move || {
                limit_sink.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }),
        );
        logs.push("abcdef");
        assert_eq!(sent.lock().unwrap().as_slice(), vec!["abcd"]);
        assert_eq!(limits.load(std::sync::atomic::Ordering::Relaxed), 1);
        logs.push("x");
        assert_eq!(limits.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(logs.overflowed());
    }

    #[test]
    fn oversized_completion_uses_output_limit_kind() {
        let result = prepare_completion(Some(&json!("abcdef")), 4, 30);
        assert_eq!(
            result.error.as_ref().map(|error| error.kind),
            Some(ProgramTerminalErrorKind::OutputLimit)
        );
    }
}

/// One decoded control-channel input for the child process endpoint.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlIncoming {
    Call {
        id: u64,
        method: String,
        args: Vec<Value>,
    },
    Event {
        method: String,
        args: Vec<Value>,
    },
    Ended,
}

/// Transport seam for the child control pipe. Implementations own birpc
/// framing; this state machine owns program lifecycle and host-method gating.
#[dsh_prelude::async_trait]
pub trait ProcessControlWire: Send + Sync {
    async fn receive(&self) -> ControlIncoming;
    async fn send_call_result(&self, id: u64, result: Result<Value, String>);
    async fn call_host(&self, method: &str, args: Vec<Value>) -> Result<Value, String>;
    async fn notify_host(&self, method: &str, args: Vec<Value>) -> Result<(), String>;
}

/// Shared cancellation state exposed to one evaluation instead of relying on
/// AsyncLocalStorage. Rust passes it explicitly through the executor seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildSharedState {
    pub active: bool,
    pub reusable: bool,
    pub revoked: bool,
    pub discard_output: bool,
}

impl ChildSharedState {
    pub fn accepts_calls(self) -> bool {
        self.active && !self.revoked
    }
}

/// Host operations available during one evaluation.
pub struct EvaluationIo<C: ProcessControlWire + ?Sized> {
    control: std::sync::Arc<C>,
    state: std::sync::Arc<tokio::sync::Mutex<ChildSharedState>>,
}

impl<C: ProcessControlWire + ?Sized> EvaluationIo<C> {
    pub fn new(
        control: std::sync::Arc<C>,
        state: std::sync::Arc<tokio::sync::Mutex<ChildSharedState>>,
    ) -> Self {
        Self { control, state }
    }

    async fn accepts(&self) -> bool {
        self.state.lock().await.accepts_calls()
    }

    /// Invoke a host binding under the originating host execution context.
    pub async fn invoke(&self, global: &str, name: &str, args: Value) -> Result<Value, String> {
        if !self.accepts().await {
            return Err("PTC evaluation ended".into());
        }
        let value = self
            .control
            .call_host("invoke", vec![Value::from(global), Value::from(name), args])
            .await?;
        if !self.accepts().await {
            return Err("PTC evaluation canceled".into());
        }
        Ok(value)
    }

    pub async fn initialized(&self) -> Result<(), String> {
        if !self.accepts().await {
            return Err("PTC evaluation ended".into());
        }
        self.control.call_host("initialized", vec![]).await?;
        if self.accepts().await {
            Ok(())
        } else {
            Err("PTC evaluation canceled".into())
        }
    }

    /// Admit captured output if this evaluation still accepts it.
    pub async fn log(&self, text: String) {
        let state = *self.state.lock().await;
        if state.accepts_calls() && !state.discard_output {
            let _ = self
                .control
                .notify_host("log", vec![Value::from(text)])
                .await;
        }
    }

    pub async fn image(&self, id: String) {
        let state = *self.state.lock().await;
        if state.accepts_calls() && !state.discard_output {
            let _ = self
                .control
                .notify_host("image", vec![Value::from(id)])
                .await;
        }
    }

    pub async fn output_limit(&self) {
        if self.accepts().await {
            let _ = self.control.notify_host("outputLimit", vec![]).await;
        }
    }

    pub async fn state(&self) -> ChildSharedState {
        *self.state.lock().await
    }
}

/// Attach the TypeScript runner's evaluation-ended import gating to a
/// runner-local handler. The state is deliberately a small synchronous lock:
/// native module hooks cannot await a Tokio mutex while JavaScript resolution
/// is in progress.
pub fn import_handler_for_evaluation(
    state: std::sync::Arc<std::sync::Mutex<ChildSharedState>>,
    inner: super::types::ProgramImportHandler,
) -> super::types::ProgramImportHandler {
    std::sync::Arc::new(move |request| {
        let inactive_error = |pending: bool| {
            let current = *state.lock().expect("PTC cancellation state poisoned");
            let error = if pending {
                crate::units::u105c::ImportEvaluationEndedError::pending(current.reusable)
            } else {
                crate::units::u105c::ImportEvaluationEndedError::new(current.reusable)
            };
            error.to_import_failure()
        };
        if !state
            .lock()
            .expect("PTC cancellation state poisoned")
            .active
        {
            return super::types::ProgramImportDecision::Ready(Err(inactive_error(false)));
        }
        match inner(request) {
            super::types::ProgramImportDecision::Ready(result) => {
                if !state
                    .lock()
                    .expect("PTC cancellation state poisoned")
                    .active
                {
                    super::types::ProgramImportDecision::Ready(Err(inactive_error(true)))
                } else {
                    super::types::ProgramImportDecision::Ready(result)
                }
            }
            super::types::ProgramImportDecision::Pending(future) => {
                let async_state = state.clone();
                super::types::ProgramImportDecision::Pending(Box::pin(async move {
                    let result = future.await;
                    if !async_state
                        .lock()
                        .expect("PTC cancellation state poisoned")
                        .active
                    {
                        let current = *async_state.lock().expect("PTC cancellation state poisoned");
                        return Err(crate::units::u105c::ImportEvaluationEndedError::pending(
                            current.reusable,
                        )
                        .to_import_failure());
                    }
                    result
                }))
            }
        }
    })
}

/// Complete JavaScript evaluation supplied by the Node-compatible process
/// backend. It receives explicit host I/O and cancellation state; the control
/// endpoint remains owned here.
#[dsh_prelude::async_trait]
pub trait NodeProgramExecutor<C: ProcessControlWire + ?Sized>: Send + Sync {
    async fn evaluate(
        &self,
        cwd: String,
        data: crate::units::u105a::ProgramBootData,
        io: EvaluationIo<C>,
    ) -> crate::units::u105a::ProgramResult;
}

/// Serve sequential evaluations until the control channel ends. This is the
/// transport-independent form of `runNodeMain`: readiness is announced before
/// dispatch, overlapping runs reject, `revoke` and `discardOutput` mutate only
/// the active evaluation, and run results are settled after the evaluation is
/// marked inactive so late binding work cannot continue as active work.
pub async fn run_node_main<C, E>(
    control: std::sync::Arc<C>,
    max_message_bytes: usize,
    default_format: crate::units::u105a::PtcProgramFormat,
    executor: std::sync::Arc<E>,
) -> Result<(), String>
where
    C: ProcessControlWire + ?Sized + 'static,
    E: NodeProgramExecutor<C> + 'static,
{
    if max_message_bytes == 0 || max_message_bytes > 9_007_199_254_740_991 {
        return Err("invalid control message limit".into());
    }
    control
        .notify_host(
            "ready",
            vec![Value::from(crate::units::u105a::PROGRAM_PROTOCOL_VERSION)],
        )
        .await?;
    let active = std::sync::Arc::new(tokio::sync::Mutex::new(false));
    let current: std::sync::Arc<
        tokio::sync::Mutex<Option<std::sync::Arc<tokio::sync::Mutex<ChildSharedState>>>>,
    > = std::sync::Arc::new(tokio::sync::Mutex::new(None));
    loop {
        let incoming = control.receive().await;
        let (id, method, args) = match incoming {
            ControlIncoming::Ended => break,
            ControlIncoming::Event { method, args } => (None, method, args),
            ControlIncoming::Call { id, method, args } => (Some(id), method, args),
        };
        match method.as_str() {
            "run" => {
                let Some(id) = id else { continue };
                if args.len() != 2 || !args[0].is_string() {
                    control
                        .send_call_result(id, Err("invalid program invocation".into()))
                        .await;
                    continue;
                }
                let mut data: crate::units::u105a::ProgramBootData =
                    match serde_json::from_value(args[1].clone()) {
                        Ok(data) => data,
                        Err(_) => {
                            control
                                .send_call_result(id, Err("invalid program boot data".into()))
                                .await;
                            continue;
                        }
                    };
                if data.program_format.is_none() {
                    data.program_format = Some(default_format);
                }
                let mut occupied = active.lock().await;
                if *occupied {
                    drop(occupied);
                    control
                        .send_call_result(id, Err("overlapping PTC evaluation".into()))
                        .await;
                    continue;
                }
                *occupied = true;
                drop(occupied);
                let state = std::sync::Arc::new(tokio::sync::Mutex::new(ChildSharedState {
                    active: true,
                    reusable: data.retains_state,
                    revoked: false,
                    discard_output: false,
                }));
                *current.lock().await = Some(state.clone());
                let task_control = control.clone();
                let task_executor = executor.clone();
                let task_active = active.clone();
                let task_current = current.clone();
                let cwd = args[0].as_str().unwrap_or_default().to_owned();
                tokio::spawn(async move {
                    let io = EvaluationIo::new(task_control.clone(), state.clone());
                    let result = task_executor.evaluate(cwd, data, io).await;
                    state.lock().await.active = false;
                    let value = serde_json::to_value(result)
                        .map_err(|error| format!("invalid program result: {error}"));
                    task_control.send_call_result(id, value).await;
                    *task_current.lock().await = None;
                    *task_active.lock().await = false;
                });
            }
            "revoke" => {
                if let Some(state) = current.lock().await.clone() {
                    let mut state = state.lock().await;
                    if state.active {
                        state.revoked = true;
                    }
                }
            }
            "discardOutput" => {
                if let Some(state) = current.lock().await.clone() {
                    let mut state = state.lock().await;
                    if state.active {
                        state.discard_output = true;
                    }
                }
            }
            _ => {
                if let Some(id) = id {
                    control
                        .send_call_result(id, Err(format!("unknown program method: {method}")))
                        .await;
                }
            }
        }
    }
    Ok(())
}
