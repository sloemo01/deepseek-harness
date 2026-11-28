//! Host-side managed-worker state machine.
//!
//! Process spawning, sandbox confinement and control transport are owned by the
//! subprocess/sandbox integration crates. This unit implements the worker's
//! externally visible evaluation bookkeeping: idle/conflict rules, boot data,
//! output admission, timeout/cancellation wording, initialization acceptance,
//! binding-call budgets, image registration, cleanup transitions, and terminal
//! result construction.

use crate::units::u105a::json_wire::{PtcImageWire, decode_ptc_json_wire};
use crate::units::u105a::{
    OutputLedger, ProgramBootData, ProgramNamespace, PtcImageAttachment, PtcJsonValue, PtcOutput,
    PtcProgramFormat, PtcRunFailure, PtcRunFailureKind, PtcRunResult,
};
use dsh_prelude::uuid::Uuid;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;

/// Runtime error carrying the public stable code used by the TypeScript service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtcRuntimeError {
    pub message: String,
    pub code: &'static str,
}

impl PtcRuntimeError {
    pub fn new(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl fmt::Display for PtcRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PtcRuntimeError {}

/// Resolved program inputs relevant to worker orchestration.
#[derive(Debug, Clone, PartialEq)]
pub struct PtcRunSpec {
    pub program: String,
    pub cwd: String,
    pub timeout_ms: Option<u64>,
    pub discard_completion: Option<bool>,
    pub aborted: bool,
    pub abort_reason: Option<String>,
}

/// One host binding namespace visible to a program.
#[derive(Debug, Clone, PartialEq)]
pub struct PtcBindingNamespace {
    pub global: String,
    /// Function names in host insertion order. Object-key order is part of the
    /// child boot data even though the function payloads stay host-local.
    pub functions: Vec<(String, String)>,
    pub error_class: Option<crate::units::u105a::BindingErrorClassDecl>,
}

impl PtcBindingNamespace {
    pub fn function(&self, name: &str) -> Option<&str> {
        self.functions
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, function)| function.as_str())
    }
}

/// Sandbox facts surfaced beside every completed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtcRunSandbox {
    pub mode: String,
    pub enforcement: Option<String>,
    pub denied: bool,
}

/// A run result plus the sandbox evidence gathered by this worker.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkerRunResult {
    pub result: PtcRunResult,
    pub sandbox: PtcRunSandbox,
}

/// Worker lifecycle flags. They are separate because reuse is rejected both
/// while a run is active and while required process cleanup is incomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerLifecycle {
    pub running: bool,
    pub cleanup_pending: bool,
    pub closed: bool,
    pub ready: bool,
}

impl Default for WorkerLifecycle {
    fn default() -> Self {
        Self {
            running: false,
            cleanup_pending: false,
            closed: false,
            ready: false,
        }
    }
}

impl WorkerLifecycle {
    /// Reject reuse until the previous evaluation and required cleanup settle.
    pub fn assert_idle(&self) -> Result<(), PtcRuntimeError> {
        if self.running {
            return Err(PtcRuntimeError::new(
                "persistent PTC does not accept concurrent runs for one state owner",
                "PTC_RUNTIME_CONFLICT",
            ));
        }
        if self.cleanup_pending {
            return Err(PtcRuntimeError::new(
                "persistent PTC environment cleanup is incomplete; release the owner before running another program",
                "PTC_RUNTIME_UNAVAILABLE",
            ));
        }
        Ok(())
    }

    pub fn cleanup_complete(&self) -> bool {
        self.closed && !self.cleanup_pending
    }
}

/// Append the retained-state diagnostic suffix exactly where the worker owns it.
pub fn retained_state_message(retains_state: bool, message: &str) -> String {
    if retains_state {
        format!("{message}; retained variables were cleared")
    } else {
        message.to_owned()
    }
}

/// Message used when timeout fires before versus after code starts.
pub fn timeout_message(timeout_ms: u64, completion_started: bool) -> String {
    let phase = if completion_started {
        "during execution"
    } else {
        "before code started"
    };
    format!("execution timed out {phase} ({timeout_ms}ms)")
}

/// Timeout/cancellation suffix for a retained environment after interruption.
pub fn interrupted_retention_message(message: &str, preserved: bool) -> String {
    format!(
        "{message}; retained variables were {}",
        if preserved { "preserved" } else { "cleared" }
    )
}

/// Construct the exact boot data sent to the child. Initialization is consumed
/// once by the worker after host acceptance.
pub fn build_program_boot_data(
    code: String,
    initialization: Option<String>,
    format: PtcProgramFormat,
    retains_state: bool,
    discard_completion: Option<bool>,
    max_output_bytes: usize,
    bindings: &[PtcBindingNamespace],
) -> ProgramBootData {
    ProgramBootData {
        code,
        initialization,
        program_format: Some(format),
        retains_state,
        discard_completion,
        namespaces: bindings
            .iter()
            .map(|binding| ProgramNamespace {
                global: binding.global.clone(),
                names: binding
                    .functions
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect(),
                error_class: binding.error_class.clone(),
            })
            .collect(),
        max_output_bytes,
    }
}

/// Budget and ordering for output entries received from control messages and raw pipes.
pub struct WorkerOutput {
    pub ledger: OutputLedger,
    pub entries: Vec<PtcOutput>,
    pub discard_notified: bool,
}

impl WorkerOutput {
    pub fn new(max_output_bytes: usize) -> Self {
        Self {
            ledger: OutputLedger::new(max_output_bytes),
            entries: Vec::new(),
            discard_notified: false,
        }
    }

    /// Admit one entry. Return true when the caller must notify the child to
    /// discard subsequent output because this entry exhausted the budget.
    pub fn admit(&mut self, entry: PtcOutput) -> bool {
        if self.ledger.truncated {
            return false;
        }
        if self.ledger.admit(&entry, &mut self.entries) {
            return false;
        }
        self.discard_notified = true;
        true
    }

    pub fn success(self, value: Option<&PtcJsonValue>) -> PtcRunResult {
        self.ledger.success(&self.entries, value)
    }

    pub fn failure(self, error: PtcRunFailure) -> PtcRunResult {
        self.ledger.failure(&self.entries, error)
    }
}

/// Pending binding-call budget independent of process transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingCallBudget {
    pub pending: usize,
    pub pending_bytes: usize,
    pub max_pending_calls: usize,
    pub max_message_bytes: usize,
}

impl BindingCallBudget {
    pub fn new(max_pending_calls: usize, max_message_bytes: usize) -> Self {
        Self {
            pending: 0,
            pending_bytes: 0,
            max_pending_calls,
            max_message_bytes,
        }
    }

    /// Admit one wire payload, returning its byte cost for later release.
    pub fn admit(&mut self, wire: &Value) -> Result<usize, String> {
        let bytes = serde_json::to_string(wire)
            .map_err(|_| "binding arguments must be lossless JSON".to_owned())?
            .len();
        if self.pending >= self.max_pending_calls
            || self.pending_bytes + bytes > self.max_message_bytes
        {
            return Err("pending binding calls exceed configured limits".into());
        }
        self.pending += 1;
        self.pending_bytes += bytes;
        Ok(bytes)
    }

    pub fn release(&mut self, bytes: usize) {
        self.pending = self.pending.saturating_sub(1);
        self.pending_bytes = self.pending_bytes.saturating_sub(bytes);
    }
}

/// Validate one binding invocation arriving over untrusted control traffic.
pub fn validate_binding_invocation(
    ready: bool,
    active: bool,
    namespace: Option<&PtcBindingNamespace>,
    name: &str,
    wire: &Value,
    retains_state: bool,
) -> Result<PtcJsonValue, String> {
    if !ready || !active {
        return Err("binding call arrived without an active PTC evaluation".into());
    }
    let function_known = namespace
        .and_then(|namespace| namespace.function(name))
        .is_some();
    if !retains_state && !function_known {
        return Err("program requested an undeclared binding".into());
    }
    let tokens = serde_json::from_value::<Vec<crate::units::u105a::PtcJsonToken>>(wire.clone())
        .map_err(|_| "binding arguments must be lossless JSON".to_owned())?;
    decode_ptc_json_wire(&tokens, None)
        .ok_or_else(|| "binding arguments must be lossless JSON".into())
}

/// Registered-image store. IDs are random and unguessable because programs can
/// otherwise emit images produced for a different evaluation.
#[derive(Default)]
pub struct WorkerImages {
    images: HashMap<String, PtcImageAttachment>,
}

impl WorkerImages {
    pub fn register(
        &mut self,
        attachment: PtcImageAttachment,
        path: impl Into<String>,
    ) -> PtcImageWire {
        let id = Uuid::new_v4().to_string();
        let wire = PtcImageWire::new(
            id.clone(),
            attachment.attachment_id.clone(),
            path,
            attachment.width,
            attachment.height,
        );
        self.images.insert(id, attachment);
        wire
    }

    pub fn get(&self, id: &str) -> Option<&PtcImageAttachment> {
        self.images.get(id)
    }

    pub fn clear(&mut self) {
        self.images.clear();
    }
}

/// Exact process-exit diagnostic, including trailing stderr and any earlier
/// control-channel failure.
pub fn worker_exit_message(
    exit_code: Option<i32>,
    signal: Option<&str>,
    stderr: &str,
    control_failure: Option<&str>,
) -> String {
    let base = format!(
        "Node process exited ({}, signal {}){}",
        exit_code
            .map(|code| code.to_string())
            .unwrap_or_else(|| "null".into()),
        signal.unwrap_or("null"),
        if stderr.is_empty() {
            String::new()
        } else {
            format!(": {stderr}")
        }
    );
    match control_failure {
        Some(failure) => format!("{base}; control channel failed: {failure}"),
        None => base,
    }
}

/// Initialization acknowledgement validation performed by the host method.
pub fn validate_initialization_acknowledgement(
    ready: bool,
    has_active_evaluation: bool,
    initialization_pending: bool,
    settled: bool,
    aborted: bool,
) -> Result<(), String> {
    if !ready || !has_active_evaluation || !initialization_pending {
        return Err("unexpected environment initialization acknowledgement".into());
    }
    if settled || aborted {
        return Err("PTC evaluation ended before initialization completed".into());
    }
    Ok(())
}

/// Validate readiness transition. Duplicate readiness or a wrong version is a
/// protocol failure rather than a retryable process condition.
pub fn validate_readiness(
    version: u32,
    expected: u32,
    already_ready: bool,
    active: bool,
) -> Result<(), String> {
    if version != expected {
        return Err(
            "bootstrap protocol mismatch; upgrade launch.bootstrapPath with the host".into(),
        );
    }
    if already_ready || !active {
        return Err("duplicate program readiness".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_conflict_messages_are_exact() {
        let lifecycle = WorkerLifecycle {
            running: true,
            ..WorkerLifecycle::default()
        };
        assert_eq!(
            lifecycle.assert_idle().unwrap_err().code,
            "PTC_RUNTIME_CONFLICT"
        );
        let lifecycle = WorkerLifecycle {
            cleanup_pending: true,
            ..WorkerLifecycle::default()
        };
        assert_eq!(
            lifecycle.assert_idle().unwrap_err().message,
            "persistent PTC environment cleanup is incomplete; release the owner before running another program"
        );
    }

    #[test]
    fn timeout_and_retention_messages_match_worker_copy() {
        assert_eq!(
            timeout_message(25, false),
            "execution timed out before code started (25ms)"
        );
        assert_eq!(
            interrupted_retention_message("execution canceled", true),
            "execution canceled; retained variables were preserved"
        );
    }

    #[test]
    fn binding_budget_counts_serialized_wire_bytes() {
        let mut budget = BindingCallBudget::new(1, 20);
        let bytes = budget.admit(&serde_json::json!([])).unwrap();
        assert_eq!(bytes, 2);
        assert!(budget.admit(&serde_json::json!([])).is_err());
        budget.release(bytes);
        assert!(budget.admit(&serde_json::json!([])).is_ok());
    }
}

/// Typed operations implemented by either the per-call child or retained REPL.
/// Transport implementations own birpc framing and process lifetime; the
/// worker owns evaluation settlement, timeout and result validation.
#[dsh_prelude::async_trait]
pub trait ProgramControlChannel: Send + Sync {
    async fn run(&self, cwd: &str, data: &ProgramBootData) -> Result<Value, String>;
    async fn revoke(&self) -> Result<(), String>;
    async fn discard_output(&self) -> Result<(), String>;
}

/// One managed process; all mutable program state belongs to this process alone.
pub struct ProgramWorker {
    pub lifecycle: WorkerLifecycle,
    pub retains_state: bool,
    pending_initialization: Option<String>,
    pub images: WorkerImages,
    sandbox_mode: String,
}

impl ProgramWorker {
    pub fn new(
        retains_state: bool,
        pending_initialization: Option<String>,
        sandbox_mode: impl Into<String>,
    ) -> Self {
        Self {
            lifecycle: WorkerLifecycle::default(),
            retains_state,
            pending_initialization,
            images: WorkerImages::default(),
            sandbox_mode: sandbox_mode.into(),
        }
    }

    pub fn assert_idle(&self) -> Result<(), PtcRuntimeError> {
        self.lifecycle.assert_idle()
    }

    pub fn cleanup_complete(&self) -> bool {
        self.lifecycle.cleanup_complete()
    }

    pub fn pending_initialization(&self) -> Option<&str> {
        self.pending_initialization.as_deref()
    }

    /// Cancel active work and mark termination ownership. Output drainage is a
    /// subprocess integration concern; this transition exactly mirrors the
    /// worker-owned flags and image invalidation.
    pub fn dispose(&mut self) {
        self.lifecycle.closed = true;
        self.lifecycle.cleanup_pending = false;
        self.images.clear();
    }

    /// Evaluate through an already-started control channel. Raw stdout/stderr
    /// admission is deliberately outside this transport-independent method;
    /// integrations merge those entries into the returned output through
    /// [`WorkerOutput`] before finalizing. Timeout and protocol behavior are
    /// owned here and must not be duplicated by transports.
    pub async fn run<C: ProgramControlChannel>(
        &mut self,
        spec: PtcRunSpec,
        bindings: &[PtcBindingNamespace],
        channel: &C,
        format: PtcProgramFormat,
        max_output_bytes: usize,
        stop_grace_ms: u64,
    ) -> Result<WorkerRunResult, PtcRuntimeError> {
        self.assert_idle()?;
        self.lifecycle.running = true;
        let sandbox = PtcRunSandbox {
            mode: self.sandbox_mode.clone(),
            enforcement: None,
            denied: false,
        };
        let finish_running = |worker: &mut Self| worker.lifecycle.running = false;
        if spec.aborted {
            finish_running(self);
            let message = if self.retains_state {
                interrupted_retention_message("execution canceled", false)
            } else {
                spec.abort_reason
                    .unwrap_or_else(|| "execution canceled".into())
            };
            return Ok(WorkerRunResult {
                result: OutputLedger::new(max_output_bytes).failure(
                    &[],
                    PtcRunFailure {
                        kind: PtcRunFailureKind::Abort,
                        message,
                    },
                ),
                sandbox,
            });
        }
        let data = build_program_boot_data(
            spec.program.clone(),
            self.pending_initialization.clone(),
            format,
            self.retains_state,
            Some(spec.discard_completion.unwrap_or(false)),
            max_output_bytes,
            bindings,
        );
        let run = channel.run(&spec.cwd, &data);
        tokio::pin!(run);
        let mut timeout_preserved = false;
        let outcome = match spec.timeout_ms {
            Some(timeout_ms) => {
                match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), &mut run)
                    .await
                {
                    Ok(outcome) => Ok(outcome),
                    Err(_) => {
                        // Only a retained process attempts an interruption grace period;
                        // temporary workers are terminated by process integration at once.
                        if self.retains_state {
                            let _ = channel.revoke().await;
                            timeout_preserved = matches!(
                                tokio::time::timeout(
                                    std::time::Duration::from_millis(stop_grace_ms),
                                    &mut run,
                                )
                                .await,
                                Ok(Ok(_))
                            );
                        }
                        Err(timeout_message(timeout_ms, true))
                    }
                }
            }
            None => Ok(run.await),
        };
        let result = match outcome {
            Ok(Ok(value)) => {
                match serde_json::from_value::<crate::units::u105a::ProgramResult>(value)
                    .map_err(|_| "invalid program result")
                    .and_then(|result| crate::units::u105a::read_program_result(&result))
                {
                    Ok(decoded) => {
                        if decoded.output_truncated == Some(true) {
                            let _ = channel.discard_output().await;
                        }
                        let ledger = OutputLedger::new(max_output_bytes);
                        match decoded.error {
                            Some(error) => ledger.failure(&[], error),
                            None => {
                                if self.pending_initialization.is_some() {
                                    ledger.failure(
                                    &[],
                                    PtcRunFailure {
                                        kind: PtcRunFailureKind::Protocol,
                                        message: "environment initialization completed without Host acceptance".into(),
                                    },
                                )
                                } else {
                                    ledger.success(&[], decoded.value.as_ref())
                                }
                            }
                        }
                    }
                    Err(message) => OutputLedger::new(max_output_bytes).failure(
                        &[],
                        PtcRunFailure {
                            kind: PtcRunFailureKind::Protocol,
                            message: message.into(),
                        },
                    ),
                }
            }
            Ok(Err(message)) => OutputLedger::new(max_output_bytes).failure(
                &[],
                PtcRunFailure {
                    kind: PtcRunFailureKind::Protocol,
                    message: retained_state_message(self.retains_state, &message),
                },
            ),
            Err(message) => OutputLedger::new(max_output_bytes).failure(
                &[],
                PtcRunFailure {
                    kind: PtcRunFailureKind::Timeout,
                    message: if self.retains_state {
                        interrupted_retention_message(&message, timeout_preserved)
                    } else {
                        message
                    },
                },
            ),
        };
        finish_running(self);
        Ok(WorkerRunResult { result, sandbox })
    }

    /// Host initialization acknowledgement consumed exactly once.
    pub fn accept_initialization(
        &mut self,
        ready: bool,
        active: bool,
        settled: bool,
        aborted: bool,
    ) -> Result<(), String> {
        validate_initialization_acknowledgement(
            ready,
            active,
            self.pending_initialization.is_some(),
            settled,
            aborted,
        )?;
        self.pending_initialization = None;
        Ok(())
    }
}
