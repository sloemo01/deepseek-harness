//! Shared escalation vocabulary and approval choreography.

use super::{HarnessError, SandboxMode, escalation_display_reason, javascript_trim};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::ops::Deref;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

/// Every [`SandboxEscalationError`] code in declaration order.
pub const SANDBOX_ESCALATION_ERROR_CODES: [SandboxEscalationErrorCode; 4] = [
    SandboxEscalationErrorCode::InvalidArgument,
    SandboxEscalationErrorCode::Unavailable,
    SandboxEscalationErrorCode::Rejected,
    SandboxEscalationErrorCode::Cancelled,
];

/** One machine-routable sandbox-escalation failure class. */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SandboxEscalationErrorCode {
    #[serde(rename = "SANDBOX_ESCALATION_INVALID_ARGUMENT")]
    InvalidArgument,
    #[serde(rename = "SANDBOX_ESCALATION_UNAVAILABLE")]
    Unavailable,
    #[serde(rename = "SANDBOX_ESCALATION_REJECTED")]
    Rejected,
    #[serde(rename = "SANDBOX_ESCALATION_CANCELLED")]
    Cancelled,
}

impl SandboxEscalationErrorCode {
    /// The exact stable wire/code string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "SANDBOX_ESCALATION_INVALID_ARGUMENT",
            Self::Unavailable => "SANDBOX_ESCALATION_UNAVAILABLE",
            Self::Rejected => "SANDBOX_ESCALATION_REJECTED",
            Self::Cancelled => "SANDBOX_ESCALATION_CANCELLED",
        }
    }
}

impl fmt::Display for SandboxEscalationErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/** A `sandbox_permissions` request that did not produce a grant; nothing executed. */
#[derive(Debug)]
pub struct SandboxEscalationError {
    /// The failure class consumers route on.
    pub code: SandboxEscalationErrorCode,
    inner: HarnessError,
}

impl SandboxEscalationError {
    pub fn new(message: impl Into<String>, code: SandboxEscalationErrorCode) -> Self {
        Self {
            code,
            inner: HarnessError::named("SandboxEscalationError", message, code.as_str()),
        }
    }

    /// Borrow the generic harness-error representation.
    pub fn as_harness_error(&self) -> &HarnessError {
        &self.inner
    }

    /// Convert into the generic harness-error representation.
    pub fn into_harness_error(self) -> HarnessError {
        self.inner
    }
}

impl Deref for SandboxEscalationError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SandboxEscalationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl Error for SandboxEscalationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

const READ_ONLY_WIDER: &[SandboxMode] =
    &[SandboxMode::WorkspaceWrite, SandboxMode::DangerFullAccess];
const WORKSPACE_WRITE_WIDER: &[SandboxMode] = &[SandboxMode::DangerFullAccess];

/**
 * The strictly-wider table in the TypeScript declaration order. Rust has no
 * heterogeneous object-map literal, so the exact keys and values are exposed
 * as immutable entries while [`wider_modes`] supplies keyed lookup.
 */
pub static WIDER_MODES: [(&str, &[SandboxMode]); 2] = [
    ("read-only", READ_ONLY_WIDER),
    ("workspace-write", WORKSPACE_WRITE_WIDER),
];

/**
 * What a call whose effective mode is `mode` may escalate TO. Checked at
 * execution, never baked into a tool schema.
 */
pub fn wider_modes(mode: SandboxMode) -> &'static [SandboxMode] {
    match mode {
        SandboxMode::ReadOnly => READ_ONLY_WIDER,
        SandboxMode::WorkspaceWrite => WORKSPACE_WRITE_WIDER,
        SandboxMode::DangerFullAccess => &[],
    }
}

/**
 * The closed escalation-target vocabulary — every mode a call could ever
 * escalate TO (`read-only` is the floor).
 */
pub const ESCALATION_TARGETS: [SandboxMode; 2] =
    [SandboxMode::WorkspaceWrite, SandboxMode::DangerFullAccess];

/**
 * Validate the escalation argument pairing a tool schema cannot express:
 * `sandbox_permissions` and `justification` travel together, and the
 * justification must be a non-empty sentence.
 */
pub fn validate_escalation_args(
    sandbox_permissions: Option<&str>,
    justification: Option<&str>,
) -> Result<(), SandboxEscalationError> {
    if sandbox_permissions.is_some() && justification.is_none() {
        return Err(SandboxEscalationError::new(
            "invalid escalation: sandbox_permissions requires a justification",
            SandboxEscalationErrorCode::InvalidArgument,
        ));
    }
    if justification.is_some() && sandbox_permissions.is_none() {
        return Err(SandboxEscalationError::new(
            "invalid escalation: justification is only valid together with sandbox_permissions",
            SandboxEscalationErrorCode::InvalidArgument,
        ));
    }
    if justification.is_some_and(|value| javascript_trim(value).is_empty()) {
        return Err(SandboxEscalationError::new(
            "invalid justification: expected a non-empty sentence",
            SandboxEscalationErrorCode::InvalidArgument,
        ));
    }
    Ok(())
}

/** The model-facing denial marker, exactly as the model sees it. */
pub fn sandbox_denial_marker(mode: SandboxMode) -> String {
    format!("[sandbox: file access denied under {} mode]", mode.as_str())
}

/** The same-turn escalation hint that rides a denial, exactly as the model sees it. */
pub fn escalation_hint_marker(subject: &str) -> String {
    format!(
        "[sandbox: escalation available — retry this exact {subject} once with sandbox_permissions (the narrowest wider mode that suffices) + justification; the approval prompt asks the user]"
    )
}

/** The model-facing `sandbox_permissions` parameter description. */
pub fn sandbox_permissions_description(subject: &str) -> String {
    format!(
        "The narrowest wider sandbox mode for a one-shot retry of the exact {subject} the sandbox just denied; the retry asks the user for approval."
    )
}

/** The closed outcome vocabulary of one escalation ask. */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EscalationOutcome {
    #[serde(rename = "allowed-once")]
    AllowedOnce,
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Debug)]
struct MessageError(String);

impl fmt::Display for MessageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for MessageError {}

/**
 * The caller-owned reason carried by an aborted approval signal. Rust cannot
 * rethrow JavaScript objects, so the reason preserves the original error as a
 * shared object whose identity is stable across clones.
 */
#[derive(Clone)]
pub struct AbortReason {
    inner: Arc<dyn Error + Send + Sync + 'static>,
}

impl AbortReason {
    pub fn new(error: impl Error + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(error),
        }
    }

    pub fn message(message: impl Into<String>) -> Self {
        Self::new(MessageError(message.into()))
    }

    pub fn error(&self) -> &(dyn Error + Send + Sync + 'static) {
        self.inner.as_ref()
    }
}

impl fmt::Debug for AbortReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("AbortReason")
            .field(&self.inner.to_string())
            .finish()
    }
}

impl fmt::Display for AbortReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

struct AbortState {
    reason: Mutex<Option<AbortReason>>,
    notify: dsh_prelude::tokio::sync::watch::Sender<bool>,
}

/** Controller owning the abort operation for one [`AbortSignal`]. */
pub struct AbortController {
    state: Arc<AbortState>,
}

impl AbortController {
    pub fn new() -> Self {
        let (notify, _) = dsh_prelude::tokio::sync::watch::channel(false);
        Self {
            state: Arc::new(AbortState {
                reason: Mutex::new(None),
                notify,
            }),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: self.state.clone(),
        }
    }

    /** Abort with `reason`; as in JavaScript, the first reason wins. */
    pub fn abort(&self, reason: AbortReason) {
        let mut slot = self.state.reason.lock().unwrap();
        if slot.is_none() {
            *slot = Some(reason);
            drop(slot);
            self.state.notify.send_replace(true);
        }
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/** Cloneable cancellation signal with the monotonic lifecycle of a JavaScript `AbortSignal`. */
#[derive(Clone)]
pub struct AbortSignal {
    state: Arc<AbortState>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        self.state.reason.lock().unwrap().is_some()
    }

    pub fn abort_reason(&self) -> Option<AbortReason> {
        self.state.reason.lock().unwrap().clone()
    }

    /** Wait until the signal is aborted. Returns immediately for an already-aborted signal. */
    pub async fn cancelled(&self) {
        let mut receiver = self.state.notify.subscribe();
        while !self.is_aborted() {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

impl fmt::Debug for AbortSignal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AbortSignal")
            .field("aborted", &self.is_aborted())
            .finish()
    }
}

/** The complete approval request handed to the approval service. */
#[derive(Debug)]
pub struct EscalationApprovalRequest<A, C> {
    pub agent: A,
    pub tool_name: String,
    pub call_id: C,
    pub reason: String,
    pub display_reason: super::LocalizedText,
    pub signal: Option<AbortSignal>,
}

/** Minimal approval-requester shape needed by [`approve_escalation`]. */
#[dsh_prelude::async_trait]
pub trait EscalationApprover<A: Send + 'static, C: Send + 'static>: Send + Sync {
    async fn request(&self, request: EscalationApprovalRequest<A, C>) -> EscalationOutcome;
}

/** The approval ingredients an escalating tool hands [`approve_escalation`]. */
pub struct EscalationApproval<A, C> {
    pub approver: Option<Arc<dyn EscalationApprover<A, C>>>,
    pub agent: Option<A>,
    pub call_id: C,
    pub tool_name: String,
    pub signal: Option<AbortSignal>,
}

/** One escalation request, as [`approve_escalation`] judges it. */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscalationRequest {
    pub requested_mode: String,
    pub justification: String,
    pub effective_mode: SandboxMode,
    pub subject: String,
}

/** Either the structured escalation failure or the caller-owned abort reason rethrown verbatim. */
#[derive(Debug)]
pub enum EscalationFailure {
    Escalation(SandboxEscalationError),
    Aborted(AbortReason),
}

impl EscalationFailure {
    pub fn escalation_code(&self) -> Option<SandboxEscalationErrorCode> {
        match self {
            Self::Escalation(error) => Some(error.code),
            Self::Aborted(_) => None,
        }
    }
}

impl fmt::Display for EscalationFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Escalation(error) => error.fmt(formatter),
            Self::Aborted(reason) => reason.fmt(formatter),
        }
    }
}

impl Error for EscalationFailure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Escalation(error) => error.source(),
            Self::Aborted(reason) => Some(reason.error() as &(dyn Error + 'static)),
        }
    }
}

impl From<SandboxEscalationError> for EscalationFailure {
    fn from(error: SandboxEscalationError) -> Self {
        Self::Escalation(error)
    }
}

fn invalid_width(mode: &str, effective_mode: SandboxMode) -> SandboxEscalationError {
    SandboxEscalationError::new(
        format!(
            "sandbox escalation to \"{mode}\" is not strictly wider than this call's current \"{}\" mode",
            effective_mode.as_str()
        ),
        SandboxEscalationErrorCode::InvalidArgument,
    )
}

/**
 * Resolve a sandbox permission request before execution. Repeating the call's
 * effective mode returns it without approval. A strictly wider mode requires
 * approval and applies only to this call; every non-grant outcome fails closed
 * before execution. A cancelled outcome on an aborted signal rethrows the
 * signal's caller-owned reason.
 */
pub async fn approve_escalation<A, C>(
    request: EscalationRequest,
    approval: EscalationApproval<A, C>,
) -> Result<SandboxMode, EscalationFailure>
where
    A: Send + Sync + 'static,
    C: Send + Sync + 'static,
{
    let mode = request.requested_mode.as_str();
    let effective_mode = request.effective_mode;
    if mode == effective_mode.as_str() {
        return Ok(effective_mode);
    }
    let requested = SandboxMode::from_str(mode).map_err(|_| invalid_width(mode, effective_mode))?;
    if !wider_modes(effective_mode).contains(&requested) {
        return Err(invalid_width(mode, effective_mode).into());
    }
    let Some(approver) = approval.approver else {
        return Err(SandboxEscalationError::new(
            format!(
                "sandbox escalation to \"{mode}\" requires approval, but no approval service is composed"
            ),
            SandboxEscalationErrorCode::Unavailable,
        )
        .into());
    };
    let Some(agent) = approval.agent else {
        return Err(SandboxEscalationError::new(
            format!(
                "sandbox escalation to \"{mode}\" requires approval, but the call has no agent to route it through"
            ),
            SandboxEscalationErrorCode::Unavailable,
        )
        .into());
    };
    let caller_signal = approval.signal.clone();
    // Self-contained for the audit trail: approval/asked stores this reason,
    // and the target mode is part of the grant's identity.
    let outcome = approver
        .request(EscalationApprovalRequest {
            agent,
            tool_name: approval.tool_name,
            call_id: approval.call_id,
            reason: format!("escalate sandbox to {mode}: {}", request.justification),
            display_reason: escalation_display_reason(mode, &request.justification),
            signal: approval.signal,
        })
        .await;
    match outcome {
        EscalationOutcome::AllowedOnce => Ok(requested),
        EscalationOutcome::Rejected => Err(SandboxEscalationError::new(
            format!(
                "the user rejected escalating this {} to \"{mode}\"; it stays denied, so stop and explain instead of working around it",
                request.subject
            ),
            SandboxEscalationErrorCode::Rejected,
        )
        .into()),
        EscalationOutcome::Cancelled => {
            if let Some(reason) = caller_signal.and_then(|signal| signal.abort_reason()) {
                return Err(EscalationFailure::Aborted(reason));
            }
            Err(SandboxEscalationError::new(
                format!("approval for escalating to \"{mode}\" was cancelled"),
                SandboxEscalationErrorCode::Cancelled,
            )
            .into())
        }
        EscalationOutcome::Unavailable => Err(SandboxEscalationError::new(
            format!(
                "sandbox escalation to \"{mode}\" requires approval, but no approval channel is available"
            ),
            SandboxEscalationErrorCode::Unavailable,
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn request() -> EscalationRequest {
        EscalationRequest {
            requested_mode: "workspace-write".into(),
            justification: "the user asked to write in the workspace".into(),
            effective_mode: SandboxMode::ReadOnly,
            subject: "command".into(),
        }
    }

    struct FixedApprover {
        outcome: EscalationOutcome,
        seen: StdMutex<Vec<(String, super::super::LocalizedText)>>,
    }

    #[dsh_prelude::async_trait]
    impl EscalationApprover<(), &'static str> for FixedApprover {
        async fn request(
            &self,
            request: EscalationApprovalRequest<(), &'static str>,
        ) -> EscalationOutcome {
            self.seen
                .lock()
                .unwrap()
                .push((request.reason, request.display_reason));
            self.outcome
        }
    }

    fn make_approval(
        outcome: EscalationOutcome,
    ) -> (EscalationApproval<(), &'static str>, Arc<FixedApprover>) {
        let approver = Arc::new(FixedApprover {
            outcome,
            seen: StdMutex::new(Vec::new()),
        });
        (
            EscalationApproval {
                approver: Some(approver.clone()),
                agent: Some(()),
                call_id: "call-1",
                tool_name: "bash".into(),
                signal: None,
            },
            approver,
        )
    }

    #[test]
    fn wider_ladder_and_target_vocabulary_are_closed() {
        assert_eq!(WIDER_MODES[0].0, "read-only");
        assert_eq!(WIDER_MODES[1].0, "workspace-write");
        assert_eq!(WIDER_MODES[0].1, wider_modes(SandboxMode::ReadOnly));
        assert_eq!(WIDER_MODES[1].1, wider_modes(SandboxMode::WorkspaceWrite));
        assert_eq!(
            wider_modes(SandboxMode::ReadOnly),
            &[SandboxMode::WorkspaceWrite, SandboxMode::DangerFullAccess]
        );
        assert_eq!(
            wider_modes(SandboxMode::WorkspaceWrite),
            &[SandboxMode::DangerFullAccess]
        );
        assert!(wider_modes(SandboxMode::DangerFullAccess).is_empty());
        assert_eq!(
            ESCALATION_TARGETS,
            [SandboxMode::WorkspaceWrite, SandboxMode::DangerFullAccess]
        );
    }

    #[test]
    fn validates_pairing_and_nonblank_justification() {
        assert!(validate_escalation_args(None, None).is_ok());
        assert!(validate_escalation_args(Some("workspace-write"), Some("reason")).is_ok());
        assert!(
            validate_escalation_args(Some("workspace-write"), Some("\u{0085}")).is_ok(),
            "NEL is Unicode whitespace in Rust but not JavaScript trim whitespace"
        );
        for (mode, justification, text) in [
            (Some("workspace-write"), None, "requires a justification"),
            (
                None,
                Some("orphan reason"),
                "only valid together with sandbox_permissions",
            ),
            (Some("workspace-write"), Some("   "), "non-empty sentence"),
        ] {
            let error = validate_escalation_args(mode, justification).unwrap_err();
            assert_eq!(error.code, SandboxEscalationErrorCode::InvalidArgument);
            assert_eq!(error.name, "SandboxEscalationError");
            assert!(error.to_string().contains(text));
        }
    }

    #[test]
    fn markers_and_parameter_copy_are_verbatim() {
        assert_eq!(
            sandbox_denial_marker(SandboxMode::ReadOnly),
            "[sandbox: file access denied under read-only mode]"
        );
        assert_eq!(
            sandbox_denial_marker(SandboxMode::WorkspaceWrite),
            "[sandbox: file access denied under workspace-write mode]"
        );
        assert_eq!(
            sandbox_permissions_description("command"),
            "The narrowest wider sandbox mode for a one-shot retry of the exact command the sandbox just denied; the retry asks the user for approval."
        );
        assert!(
            escalation_hint_marker("operation")
                .contains("retry this exact operation once with sandbox_permissions")
        );
    }

    #[test]
    fn grants_through_approver_with_verbatim_audit_reason() {
        let (approval, approver) = make_approval(EscalationOutcome::AllowedOnce);
        let granted = block_on(approve_escalation(request(), approval)).unwrap();
        assert_eq!(granted, SandboxMode::WorkspaceWrite);
        let seen = approver.seen.lock().unwrap();
        assert_eq!(
            seen[0].0,
            "escalate sandbox to workspace-write: the user asked to write in the workspace"
        );
        assert_eq!(
            seen[0].1.en,
            "Allow this operation with workspace-write permissions: the user asked to write in the workspace"
        );
        assert_eq!(
            seen[0].1.zh,
            "允许本次操作使用 workspace-write 权限：the user asked to write in the workspace"
        );
        assert_eq!(
            seen[0].1.ja,
            "workspace-write 権限でこの操作を許可します：the user asked to write in the workspace"
        );
    }

    #[test]
    fn repeating_effective_mode_never_asks() {
        for mode in ESCALATION_TARGETS {
            let (approval, approver) = make_approval(EscalationOutcome::Rejected);
            let mut req = request();
            req.requested_mode = mode.as_str().into();
            req.effective_mode = mode;
            assert_eq!(block_on(approve_escalation(req, approval)).unwrap(), mode);
            assert!(approver.seen.lock().unwrap().is_empty());

            let approval = EscalationApproval::<(), &'static str> {
                approver: None,
                agent: None,
                call_id: "call-1",
                tool_name: "bash".into(),
                signal: None,
            };
            let mut req = request();
            req.requested_mode = mode.as_str().into();
            req.effective_mode = mode;
            assert_eq!(block_on(approve_escalation(req, approval)).unwrap(), mode);
        }
    }

    #[test]
    fn narrower_or_unknown_modes_fail_before_asking() {
        for (requested, effective) in [
            ("read-only", SandboxMode::WorkspaceWrite),
            ("workspace-write", SandboxMode::DangerFullAccess),
            ("unknown-mode", SandboxMode::ReadOnly),
        ] {
            let (approval, approver) = make_approval(EscalationOutcome::AllowedOnce);
            let mut req = request();
            req.requested_mode = requested.into();
            req.effective_mode = effective;
            let error = block_on(approve_escalation(req, approval)).unwrap_err();
            assert_eq!(
                error.escalation_code(),
                Some(SandboxEscalationErrorCode::InvalidArgument)
            );
            assert!(error.to_string().contains("not strictly wider"));
            assert!(approver.seen.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn missing_approval_service_or_agent_fail_closed_with_distinct_text() {
        let (mut approval, _) = make_approval(EscalationOutcome::AllowedOnce);
        approval.approver = None;
        let error = block_on(approve_escalation(request(), approval)).unwrap_err();
        assert_eq!(
            error.escalation_code(),
            Some(SandboxEscalationErrorCode::Unavailable)
        );
        assert!(
            error
                .to_string()
                .contains("no approval service is composed")
        );

        let (mut approval, _) = make_approval(EscalationOutcome::AllowedOnce);
        approval.agent = None;
        let error = block_on(approve_escalation(request(), approval)).unwrap_err();
        assert_eq!(
            error.escalation_code(),
            Some(SandboxEscalationErrorCode::Unavailable)
        );
        assert!(error.to_string().contains("no agent to route it through"));
    }

    #[test]
    fn non_grant_outcomes_have_verbatim_texts_and_codes() {
        for (outcome, text, code) in [
            (
                EscalationOutcome::Rejected,
                "the user rejected escalating this operation to \"workspace-write\"; it stays denied, so stop and explain instead of working around it",
                SandboxEscalationErrorCode::Rejected,
            ),
            (
                EscalationOutcome::Cancelled,
                "approval for escalating to \"workspace-write\" was cancelled",
                SandboxEscalationErrorCode::Cancelled,
            ),
            (
                EscalationOutcome::Unavailable,
                "no approval channel is available",
                SandboxEscalationErrorCode::Unavailable,
            ),
        ] {
            let (approval, _) = make_approval(outcome);
            let mut req = request();
            req.subject = "operation".into();
            let error = block_on(approve_escalation(req, approval)).unwrap_err();
            assert_eq!(error.escalation_code(), Some(code));
            assert!(error.to_string().contains(text));
        }
    }

    #[test]
    fn cancelled_outcome_rethrows_aborted_call_reason() {
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort(AbortReason::message("caller stopped"));
        let (mut approval, _) = make_approval(EscalationOutcome::Cancelled);
        approval.signal = Some(signal);
        let error = block_on(approve_escalation(request(), approval)).unwrap_err();
        match error {
            EscalationFailure::Aborted(reason) => assert_eq!(reason.to_string(), "caller stopped"),
            EscalationFailure::Escalation(error) => panic!("expected abort reason, got {error}"),
        }
    }

    #[test]
    fn abort_signal_is_monotonic_first_reason_wins_and_waiters_observe_it() {
        let controller = AbortController::new();
        let signal = controller.signal();
        assert!(!signal.is_aborted());
        controller.abort(AbortReason::message("first"));
        controller.abort(AbortReason::message("second"));
        assert!(signal.is_aborted());
        assert_eq!(signal.abort_reason().unwrap().to_string(), "first");
        block_on(signal.cancelled());
    }
}
