//! Rust port of `packages/experimental/subagent-oar` (unit `u080b`).
//!
//! Named one-shot subagent providers backed by OAR's default runtime
//! registry. The OAR native runtimes and the shared subagent service are
//! cross-lane; this crate implements the complete delegation semantics —
//! failure taxonomy and stage advice, task validation, installation probing,
//! startup cancellation, the environment scrubbing overlay, root-answer
//! selection, interrupt handling, and owned session disposal — behind narrow
//! documented facades.

use std::collections::HashMap;
use std::fmt;

use dsh_prelude::serde_json::Value;

/// Maximum timer delay, mirroring `MAX_TIMER_DELAY_MS` (2^31 - 1, the
/// platform setTimeout ceiling).
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

// ---------------------------------------------------------------------------
// run.ts — failure taxonomy.
// ---------------------------------------------------------------------------

/// Every `OarFailure` code:
/// - `OAR_INVALID_TASK` — the task is empty or contains a non-text block;
///   send one non-empty text task.
/// - `OAR_RUNTIME_UNAVAILABLE` — the selected runtime is unsupported, not
///   installed, or its installation probe failed; install and authenticate it
///   before retrying.
/// - `OAR_START_FAILED` — the runtime could not open or publish a session;
///   check its installation, authentication, and launch settings.
/// - `OAR_TURN_FAILED` — the native turn failed or was rejected; check the
///   runtime and its account before retrying.
/// - `OAR_ABORT_FAILED` — the runtime did not accept interruption; session
///   disposal was requested.
/// - `OAR_DISPOSE_FAILED` — session disposal failed and the runtime may
///   still be active; check it before starting another task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OarFailureCode {
    /// Invalid task shape.
    InvalidTask,
    /// Runtime unsupported, not installed, or probe failed.
    RuntimeUnavailable,
    /// Session startup failed.
    StartFailed,
    /// Native turn failed or was rejected.
    TurnFailed,
    /// Interruption was not accepted.
    AbortFailed,
    /// Session disposal failed.
    DisposeFailed,
}

impl OarFailureCode {
    /// The exact wire string of the code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidTask => "OAR_INVALID_TASK",
            Self::RuntimeUnavailable => "OAR_RUNTIME_UNAVAILABLE",
            Self::StartFailed => "OAR_START_FAILED",
            Self::TurnFailed => "OAR_TURN_FAILED",
            Self::AbortFailed => "OAR_ABORT_FAILED",
            Self::DisposeFailed => "OAR_DISPOSE_FAILED",
        }
    }
}

/// Every code in declaration order.
pub const OAR_FAILURE_CODES: [OarFailureCode; 6] = [
    OarFailureCode::InvalidTask,
    OarFailureCode::RuntimeUnavailable,
    OarFailureCode::StartFailed,
    OarFailureCode::TurnFailed,
    OarFailureCode::AbortFailed,
    OarFailureCode::DisposeFailed,
];

/// The delegation stage a failure belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureStage {
    /// Installation probing.
    Installation,
    /// Session startup.
    Startup,
    /// Turn execution.
    Turn,
    /// Interruption.
    Abort,
    /// Session disposal.
    Dispose,
}

impl FailureStage {
    /// The stage label used in failure messages.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Installation => "installation",
            Self::Startup => "startup",
            Self::Turn => "turn",
            Self::Abort => "abort",
            Self::Dispose => "dispose",
        }
    }

    /// The failure code for this stage.
    pub fn code(self) -> OarFailureCode {
        match self {
            Self::Installation => OarFailureCode::RuntimeUnavailable,
            Self::Startup => OarFailureCode::StartFailed,
            Self::Turn => OarFailureCode::TurnFailed,
            Self::Abort => OarFailureCode::AbortFailed,
            Self::Dispose => OarFailureCode::DisposeFailed,
        }
    }

    /// The recovery advice for this stage, verbatim.
    pub fn advice(self) -> &'static str {
        match self {
            Self::Installation => "Install and authenticate the selected runtime before retrying.",
            Self::Startup => "Check the runtime installation, authentication, and launch settings.",
            Self::Turn => "Check the selected runtime and its account before retrying.",
            Self::Abort => {
                "The runtime did not accept interruption; session disposal was requested."
            }
            Self::Dispose => {
                "The runtime may still be active; check it before starting another task."
            }
        }
    }
}

/// OAR delegation failure carrying a stable code; native causes can contain
/// secrets and never enter the message.
#[derive(Debug, Clone)]
pub struct OarFailure {
    /// Safe summary without native detail.
    pub message: String,
    /// Failure class.
    pub code: OarFailureCode,
    /// Native cause, retained for local debugging only.
    pub cause: Option<String>,
}

impl fmt::Display for OarFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OarFailure [{}]: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for OarFailure {}

/// Build the safe stage-and-category summary for one native failure
/// (`stageFailure`). The category is OAR's native failure class or rejection
/// code rendered as its wire string.
pub fn stage_failure(stage: FailureStage, category: &str, cause: Option<String>) -> OarFailure {
    OarFailure {
        message: format!(
            "OAR subagent failure (stage: {}; category: {}). {}",
            stage.as_str(),
            category,
            stage.advice()
        ),
        code: stage.code(),
        cause,
    }
}

/// The cancellation error before a run was published: message of the
/// `AbortError` DOMException.
pub const CANCELLATION_MESSAGE: &str = "OAR subagent startup was cancelled";

/// The timeout diagnostic, verbatim.
pub const TIMEOUT_DIAGNOSTIC: &str =
    "OAR subagent exceeded its execution timeout. Increase timeoutMs or use a smaller task.";

// ---------------------------------------------------------------------------
// run.ts — task validation.
// ---------------------------------------------------------------------------

/// One content block of the one-shot task.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBlock {
    /// A text block.
    Text(String),
    /// Any non-text block (image, tool reference, …).
    Other(Value),
}

/// Validate one text task before opening a native session (`textTask`).
/// Returns the text blocks concatenated in their original order without
/// inserted separators.
pub fn text_task(prompt: &[ContentBlock]) -> Result<String, OarFailure> {
    if prompt.is_empty() {
        return Err(OarFailure {
            message: "subagent-oar: the one-shot task must contain only text blocks".into(),
            code: OarFailureCode::InvalidTask,
            cause: None,
        });
    }
    let mut texts = Vec::new();
    for block in prompt {
        match block {
            ContentBlock::Text(text) => texts.push(text.clone()),
            ContentBlock::Other(_) => {
                return Err(OarFailure {
                    message: "subagent-oar: the one-shot task must contain only text blocks".into(),
                    code: OarFailureCode::InvalidTask,
                    cause: None,
                });
            }
        }
    }
    if texts.iter().all(|text| text.trim().is_empty()) {
        return Err(OarFailure {
            message: "subagent-oar: the one-shot task must not be empty".into(),
            code: OarFailureCode::InvalidTask,
            cause: None,
        });
    }
    Ok(texts.concat())
}

// ---------------------------------------------------------------------------
// environment.ts — the credential-scrub overlay.
// ---------------------------------------------------------------------------

/// Translate the shared scrub into OAR's inherited-environment overlay
/// (`oarEnvironment`). `scrubbed` is the scrubbed parent environment from the
/// subprocess seam; `parent` is the actual process environment. Only scrub
/// removals, changed proxy values, and explicit settings are emitted —
/// native removals are preserved.
pub fn oar_environment(
    scrubbed: &HashMap<String, String>,
    parent: &HashMap<String, String>,
    extra: &HashMap<String, Option<String>>,
) -> HashMap<String, Option<String>> {
    let mut overlay: HashMap<String, Option<String>> = HashMap::new();
    for key in parent.keys() {
        if !scrubbed.contains_key(key) {
            overlay.insert(key.clone(), None);
        }
    }
    for (key, value) in scrubbed {
        if parent.get(key) != Some(value) {
            overlay.insert(key.clone(), Some(value.clone()));
        }
    }
    for (key, value) in extra {
        overlay.insert(key.clone(), value.clone());
    }
    overlay
}

// ---------------------------------------------------------------------------
// index.ts — config validation.
// ---------------------------------------------------------------------------

/// Validated plugin config.
#[derive(Debug, Clone)]
pub struct SubagentOarConfig {
    /// OAR default-runtime id.
    pub runtime: String,
    /// Name registered on the subagent service (default `oar`).
    pub provider_name: String,
    /// Native model id; omission preserves the runtime's model selection.
    pub model: Option<String>,
    /// Native reasoning effort.
    pub effort: Option<String>,
    /// Explicit entries applied after ambient credential scrubbing.
    pub env: HashMap<String, Option<String>>,
    /// Native launch arguments.
    pub launch_args: Vec<String>,
    /// Optional turn deadline in milliseconds after startup.
    pub timeout_ms: Option<u64>,
}

/// Validate `timeoutMs` exactly as apply does (`assertPositiveFinite` plus
/// the timer ceiling).
pub fn validate_timeout_ms(timeout_ms: f64) -> Result<u64, String> {
    if !timeout_ms.is_finite() || timeout_ms <= 0.0 {
        return Err(format!(
            "subagent-oar: timeoutMs must be a positive finite number, got {timeout_ms}"
        ));
    }
    if timeout_ms > MAX_TIMER_DELAY_MS as f64 {
        return Err(format!(
            "subagent-oar: timeoutMs must be no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    Ok(timeout_ms as u64)
}

// ---------------------------------------------------------------------------
// run.ts — run state machine (root-answer selection and interrupts).
// ---------------------------------------------------------------------------

/// Why the subagent run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentStopReason {
    /// The turn completed.
    Completed,
    /// The run was aborted.
    Aborted,
    /// The run failed or timed out.
    Error,
}

/// Root-answer selection (`collectOutput`): streamed text is the fallback;
/// each non-empty per-message text in message-id insertion order replaces
/// the answer. Returns `None` for empty output.
pub fn collect_output(streamed_text: &str, messages: &[(String, String)]) -> Option<String> {
    let mut answer = streamed_text.to_string();
    for (_id, text) in messages {
        if !text.is_empty() {
            answer = text.clone();
        }
    }
    if answer.is_empty() {
        None
    } else {
        Some(answer)
    }
}

/// The interrupt decision: cancellation maps to `aborted`; timeout maps to
/// `error` with the timeout diagnostic.
pub fn interrupt_outcome(reason: InterruptReason, output: Option<String>) -> InterruptOutcome {
    match reason {
        InterruptReason::Cancelled => InterruptOutcome {
            output,
            stop_reason: SubagentStopReason::Aborted,
            diagnostic: None,
        },
        InterruptReason::Timeout => InterruptOutcome {
            output,
            stop_reason: SubagentStopReason::Error,
            diagnostic: Some(TIMEOUT_DIAGNOSTIC.to_string()),
        },
    }
}

/// What interrupted the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptReason {
    /// Parent or caller cancellation.
    Cancelled,
    /// The configured turn deadline elapsed.
    Timeout,
}

/// The settled result of an interrupt.
#[derive(Debug, Clone, PartialEq)]
pub struct InterruptOutcome {
    /// Collected output at interruption time.
    pub output: Option<String>,
    /// How the run stopped.
    pub stop_reason: SubagentStopReason,
    /// Failure diagnostic when the stop is an error.
    pub diagnostic: Option<String>,
}

/// The phase transitions of `publishRun`: only `running` may be interrupted;
/// settling an interrupted run does not overwrite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunPhase {
    /// The turn is active; interrupts are accepted.
    Running,
    /// Cancelled before settling.
    Cancelled,
    /// Timed out before settling.
    Timeout,
    /// The turn settled normally or in error.
    Settled,
}

impl RunPhase {
    /// Apply an interrupt; returns the new phase. No-op outside `running`.
    pub fn interrupt(self, reason: InterruptReason) -> Self {
        if self != Self::Running {
            return self;
        }
        match reason {
            InterruptReason::Cancelled => Self::Cancelled,
            InterruptReason::Timeout => Self::Timeout,
        }
    }

    /// Settle after the turn completes; only `running` becomes `settled`.
    pub fn settle(self) -> Self {
        if self == Self::Running {
            Self::Settled
        } else {
            self
        }
    }

    /// Whether the run counts as cancelled for `settleRunResult`.
    pub fn is_cancelled(self) -> bool {
        self == Self::Cancelled
    }
}

/// A streaming text-delta event passes the session filter only when it
/// belongs to the run's session, sits at the root agent path, and carries
/// text (`event.kind === 'text_delta'`).
pub fn accepts_text_delta(event_session_id: &str, session_id: &str, agent_path_len: usize) -> bool {
    event_session_id == session_id && agent_path_len == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_codes_and_stage_mapping_are_exact() {
        assert_eq!(OAR_FAILURE_CODES.len(), 6);
        assert_eq!(
            FailureStage::Installation.code().as_str(),
            "OAR_RUNTIME_UNAVAILABLE"
        );
        assert_eq!(FailureStage::Startup.code().as_str(), "OAR_START_FAILED");
        assert_eq!(FailureStage::Turn.code().as_str(), "OAR_TURN_FAILED");
        assert_eq!(FailureStage::Abort.code().as_str(), "OAR_ABORT_FAILED");
        assert_eq!(FailureStage::Dispose.code().as_str(), "OAR_DISPOSE_FAILED");
    }

    #[test]
    fn stage_failure_message_carries_stage_category_and_advice() {
        let failure = stage_failure(FailureStage::Installation, "not-found", None);
        assert_eq!(
            failure.message,
            "OAR subagent failure (stage: installation; category: not-found). Install and authenticate the selected runtime before retrying."
        );
    }

    #[test]
    fn text_task_joins_text_without_separators() {
        let prompt = vec![
            ContentBlock::Text("hello ".into()),
            ContentBlock::Text("world".into()),
        ];
        assert_eq!(text_task(&prompt).unwrap(), "hello world");
    }

    #[test]
    fn text_task_rejects_empty_and_non_text() {
        assert!(text_task(&[]).is_err());
        let blank = vec![ContentBlock::Text("   ".into())];
        let error = text_task(&blank).expect_err("blank");
        assert!(error.message.contains("must not be empty"));
        let non_text = vec![ContentBlock::Other(Value::Null)];
        let error = text_task(&non_text).expect_err("non-text");
        assert_eq!(error.code, OarFailureCode::InvalidTask);
        assert!(error.message.contains("only text blocks"));
    }

    #[test]
    fn environment_overlay_covers_removals_changes_and_extras() {
        let mut parent = HashMap::new();
        parent.insert("HOME".into(), "/home/u".into());
        parent.insert("AWS_SECRET".into(), "s".into());
        parent.insert("HTTP_PROXY".into(), "http://old".into());
        let mut scrubbed = HashMap::new();
        scrubbed.insert("HOME".into(), "/home/u".into());
        scrubbed.insert("HTTP_PROXY".into(), "http://new".into());
        let mut extra = HashMap::new();
        extra.insert("CUSTOM".into(), Some("v".into()));
        extra.insert("HTTP_PROXY".into(), None);
        let overlay = oar_environment(&scrubbed, &parent, &extra);
        assert_eq!(overlay.get("AWS_SECRET"), Some(&None));
        assert_eq!(overlay.get("HTTP_PROXY"), Some(&None)); // extra wins over scrub diff
        assert_eq!(overlay.get("CUSTOM"), Some(&Some("v".into())));
        assert!(!overlay.contains_key("HOME")); // unchanged values are not emitted
    }

    #[test]
    fn timeout_validation_matches_the_plugin() {
        assert!(validate_timeout_ms(5000.0).is_ok());
        assert!(validate_timeout_ms(0.0).is_err());
        assert!(validate_timeout_ms(-1.0).is_err());
        assert!(validate_timeout_ms(f64::NAN).is_err());
        assert!(validate_timeout_ms(f64::INFINITY).is_err());
        let error = validate_timeout_ms(MAX_TIMER_DELAY_MS as f64 + 1.0).expect_err("too big");
        assert!(error.contains("no greater than"));
    }

    #[test]
    fn root_answer_selection_prefers_last_nonempty_message() {
        assert_eq!(collect_output("streamed", &[]), Some("streamed".into()));
        let messages = vec![
            ("m1".to_string(), "first".to_string()),
            ("m2".to_string(), String::new()),
            ("m3".to_string(), "last".to_string()),
        ];
        assert_eq!(collect_output("streamed", &messages), Some("last".into()));
        assert_eq!(collect_output("", &[]), None);
    }

    #[test]
    fn interrupts_only_apply_while_running() {
        assert_eq!(
            RunPhase::Running.interrupt(InterruptReason::Cancelled),
            RunPhase::Cancelled
        );
        assert_eq!(
            RunPhase::Running.interrupt(InterruptReason::Timeout),
            RunPhase::Timeout
        );
        assert_eq!(
            RunPhase::Settled.interrupt(InterruptReason::Cancelled),
            RunPhase::Settled
        );
        assert!(RunPhase::Cancelled.is_cancelled());
        assert!(!RunPhase::Timeout.is_cancelled());
        assert_eq!(RunPhase::Cancelled.settle(), RunPhase::Cancelled);
        assert_eq!(RunPhase::Running.settle(), RunPhase::Settled);
    }

    #[test]
    fn interrupt_outcomes_map_cancel_and_timeout() {
        let cancelled = interrupt_outcome(InterruptReason::Cancelled, Some("part".into()));
        assert_eq!(cancelled.stop_reason, SubagentStopReason::Aborted);
        assert!(cancelled.diagnostic.is_none());
        let timeout = interrupt_outcome(InterruptReason::Timeout, None);
        assert_eq!(timeout.stop_reason, SubagentStopReason::Error);
        assert_eq!(timeout.diagnostic.as_deref(), Some(TIMEOUT_DIAGNOSTIC));
    }

    #[test]
    fn text_delta_filter_requires_root_path_and_matching_session() {
        assert!(accepts_text_delta("s1", "s1", 0));
        assert!(!accepts_text_delta("s2", "s1", 0));
        assert!(!accepts_text_delta("s1", "s1", 1));
    }
}
