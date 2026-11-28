//! Pure per-session submit-plane state machine.
//!
//! Events in, effects out; no GPUI, DOM, Cordis, or asynchronous runtime is
//! embedded here. The session input shell owns editor state and executes the
//! returned effects, preserving the single frozen in-flight submission slot.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::composer::draft_editor::{DraftQuote, Occurrence, ReferenceInsert};

/// Busy-Enter delivery behavior accepted at settings and input boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputSubmitMode {
    #[default]
    Queue,
    Steer,
}

/// Submission gesture selected by the composer chrome or keyboard chord.
/// Plain Enter and the primary Send button share `Enter`; the accelerated
/// chord intentionally selects the opposite of the configured busy-Enter behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerSubmitGesture {
    Enter,
    Accelerated,
}

/// Resolve one submission gesture against the busy-Enter preference. Queue is
/// the only safe mode outside a steer-capable running Session; direct steering
/// remains best-effort because the Agent owns the live delivery window.
pub fn resolve_submit_mode(
    preferred: InputSubmitMode,
    running: bool,
    gesture: ComposerSubmitGesture,
    steering_available: bool,
) -> InputSubmitMode {
    if !running || !steering_available {
        return InputSubmitMode::Queue;
    }
    if gesture == ComposerSubmitGesture::Enter {
        return preferred;
    }
    match preferred {
        InputSubmitMode::Queue => InputSubmitMode::Steer,
        InputSubmitMode::Steer => InputSubmitMode::Queue,
    }
}

/// Session facts captured when message submission starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSubmissionState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<SubmissionModel>,
    pub run_mode: RunMode,
    pub running: bool,
    pub new_session: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Model identity captured for submission analytics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmissionModel {
    pub provider: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// Agent run mode at submission time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Default,
    Plan,
    Goal,
}

/// Immutable occurrence and delivery intent carried by one composer attempt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageSubmission {
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SubmissionSource>,
    pub mode: InputSubmitMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<MessageSubmissionState>,
}

/// Submission gesture source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubmissionSource {
    Click,
    Enter,
}

/// Runtime identity of one unsent attachment draft.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DraftAttachmentId(pub String);

/// Command-mode credential supplied by one input-trigger source. The native
/// machine carries only immutable claim data; the shell owns the asynchronous
/// submit closure because the machine itself is pure and synchronous.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandClaim {
    pub name: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<bool>,
}

/// Result of trigger-source adjudication.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PickOutcome {
    Claim {
        claim: CommandClaim,
    },
    Insert {
        insert: ReferenceInsert,
    },
    Text {
        text: String,
        #[serde(default)]
        r#continue: Option<bool>,
    },
    Handled(String),
}

impl PickOutcome {
    pub fn handled() -> Self {
        Self::Handled("handled".into())
    }

    fn is_handled(&self) -> bool {
        matches!(self, Self::Handled(value) if value == "handled")
    }
}

/// Settled result of a command or default composer submission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitOutcome {
    pub kind: SubmitOutcomeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Settlement severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubmitOutcomeKind {
    Success,
    Error,
}

/// Cancellation signal carried by an in-flight attempt.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

impl PartialEq for AbortSignal {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.aborted, &other.aborted)
    }
}

impl Eq for AbortSignal {}

/// Native abort controller paired with one attempt.
#[derive(Clone, Debug)]
pub struct AbortController {
    signal: AbortSignal,
}

impl Default for AbortController {
    fn default() -> Self {
        Self {
            signal: AbortSignal {
                aborted: Arc::new(AtomicBool::new(false)),
            },
        }
    }
}

impl AbortController {
    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    pub fn abort(&self) {
        self.signal.aborted.store(true, Ordering::SeqCst);
    }
}

/// One in-flight submission attempt. `seq` is the only identity concept in
/// the submit plane; stale attempts are dropped by sequence comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct SubmitAttempt {
    pub seq: u64,
    pub signal: AbortSignal,
    pub draft_snapshot: String,
    pub occurrences: Vec<Occurrence>,
    pub quotes: Vec<DraftQuote>,
    pub attachment_ids: Vec<DraftAttachmentId>,
    pub mode: InputSubmitMode,
    pub submission: Option<MessageSubmission>,
}

/// Published submit phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputPhase {
    #[default]
    Plain,
    Adjudicating,
    Claimed,
    Submitting,
    Sending,
}

/// Submit-machine input events (the machine's single write path).
#[derive(Clone, Debug)]
pub enum InputEvent {
    DraftChanged {
        command: Option<CommandClaim>,
    },
    Claim {
        claim: CommandClaim,
    },
    Enter {
        allow_empty: bool,
        mode: InputSubmitMode,
        draft: String,
        occurrences: Vec<Occurrence>,
        quotes: Vec<DraftQuote>,
        attachment_ids: Vec<DraftAttachmentId>,
        submission: Option<MessageSubmission>,
    },
    Adjudicated {
        attempt: SubmitAttempt,
        outcome: Option<PickOutcome>,
    },
    AdjudicationFailed {
        attempt: SubmitAttempt,
        message: String,
    },
    SubmitSettled {
        attempt: SubmitAttempt,
        ok: bool,
        command: Option<CommandClaim>,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    },
    SinkSettled {
        attempt: SubmitAttempt,
        ok: bool,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    },
    Release,
}

/// Submit-machine output effects executed by the owning input shell.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEffect {
    Adjudicate {
        attempt: SubmitAttempt,
        draft: String,
    },
    BeginSubmit {
        attempt: SubmitAttempt,
        claim: CommandClaim,
        args: String,
    },
    DefaultSink {
        attempt: SubmitAttempt,
        draft: String,
        mode: InputSubmitMode,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    CommitDraft {
        retain_suffix_of: Option<String>,
    },
}

/// User-visible input notice level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    Info,
    Error,
}

/// The submit-plane slice of the published input state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitSnapshot {
    pub phase: InputPhase,
    pub claim: Option<CommandClaim>,
}

struct Inflight {
    attempt: SubmitAttempt,
    controller: AbortController,
}

/// Strip a claimed command token from its submit-time draft.
fn args_after(draft: &str, token: &str) -> String {
    let text = draft.trim_start();
    if let Some(rest) = text.strip_prefix(token) {
        return rest.to_owned();
    }
    let base = token.trim_end();
    if let Some(rest) = text.strip_prefix(base) {
        if rest.chars().next().is_some_and(char::is_whitespace) {
            return rest.chars().skip(1).collect();
        }
        return rest.to_owned();
    }
    String::new()
}

/// Pure phase, claim, and attempt owner for one session input.
#[derive(Default)]
pub struct SubmitMachine {
    phase: InputPhase,
    claim: Option<CommandClaim>,
    seq: u64,
    inflight: Option<Inflight>,
}

impl SubmitMachine {
    /// Read-only snapshot of the submit-plane state.
    pub fn state(&self) -> SubmitSnapshot {
        SubmitSnapshot {
            phase: self.phase,
            claim: self.claim.clone(),
        }
    }

    /// Attempt of the message being sent, only during the sending phase.
    pub fn sending_attempt(&self) -> Option<&SubmitAttempt> {
        (self.phase == InputPhase::Sending)
            .then(|| self.inflight.as_ref().map(|flight| &flight.attempt))
            .flatten()
    }

    /// Feed one event through the machine and return shell effects in order.
    pub fn dispatch(&mut self, event: InputEvent) -> Vec<InputEffect> {
        match event {
            InputEvent::DraftChanged { command } => self.follow_command(command),
            InputEvent::Claim { claim } => self.follow_command(Some(claim)),
            InputEvent::Enter {
                allow_empty,
                mode,
                draft,
                occurrences,
                quotes,
                attachment_ids,
                submission,
            } => self.on_enter(
                allow_empty,
                mode,
                draft,
                occurrences,
                quotes,
                attachment_ids,
                submission,
            ),
            InputEvent::Adjudicated { attempt, outcome } => self.on_adjudicated(&attempt, outcome),
            InputEvent::AdjudicationFailed { attempt, message } => {
                self.on_adjudication_failed(&attempt, message)
            }
            InputEvent::SubmitSettled {
                attempt,
                ok,
                command,
                outcome,
                message,
            } => self.on_submit_settled(&attempt, ok, command, outcome, message),
            InputEvent::SinkSettled {
                attempt,
                ok,
                outcome,
                message,
            } => self.on_sink_settled(&attempt, ok, outcome, message),
            InputEvent::Release => self.on_release(),
        }
    }

    fn follow_command(&mut self, command: Option<CommandClaim>) -> Vec<InputEffect> {
        if !matches!(self.phase, InputPhase::Plain | InputPhase::Claimed) {
            return Vec::new();
        }
        self.claim = command.clone();
        self.phase = if command.is_some() {
            InputPhase::Claimed
        } else {
            InputPhase::Plain
        };
        Vec::new()
    }

    fn begin_attempt(
        &mut self,
        mode: InputSubmitMode,
        draft: String,
        occurrences: Vec<Occurrence>,
        quotes: Vec<DraftQuote>,
        attachment_ids: Vec<DraftAttachmentId>,
        submission: Option<MessageSubmission>,
    ) -> SubmitAttempt {
        let controller = AbortController::default();
        self.seq += 1;
        let attempt = SubmitAttempt {
            seq: self.seq,
            signal: controller.signal(),
            draft_snapshot: draft,
            occurrences,
            quotes,
            attachment_ids,
            mode,
            submission,
        };
        self.inflight = Some(Inflight {
            attempt: attempt.clone(),
            controller,
        });
        attempt
    }

    fn send(&mut self, attempt: &SubmitAttempt) -> Vec<InputEffect> {
        self.claim = None;
        self.phase = InputPhase::Sending;
        vec![InputEffect::DefaultSink {
            attempt: attempt.clone(),
            draft: attempt.draft_snapshot.clone(),
            mode: attempt.mode,
        }]
    }

    #[allow(clippy::too_many_arguments)]
    fn on_enter(
        &mut self,
        allow_empty: bool,
        mode: InputSubmitMode,
        draft: String,
        occurrences: Vec<Occurrence>,
        quotes: Vec<DraftQuote>,
        attachment_ids: Vec<DraftAttachmentId>,
        submission: Option<MessageSubmission>,
    ) -> Vec<InputEffect> {
        if matches!(
            self.phase,
            InputPhase::Adjudicating | InputPhase::Submitting | InputPhase::Sending
        ) {
            return Vec::new();
        }
        if self.phase == InputPhase::Claimed && self.claim.is_some() {
            let claim = self.claim.clone().expect("claim checked above");
            let attempt = self.begin_attempt(
                mode,
                draft.clone(),
                occurrences,
                quotes,
                attachment_ids,
                submission,
            );
            self.phase = InputPhase::Submitting;
            return vec![InputEffect::BeginSubmit {
                attempt,
                args: args_after(&draft, &claim.token),
                claim,
            }];
        }
        let trimmed = draft.trim();
        if trimmed.is_empty() && attachment_ids.is_empty() && !allow_empty {
            return Vec::new();
        }
        let attempt = self.begin_attempt(
            mode,
            draft.clone(),
            occurrences,
            quotes,
            attachment_ids,
            submission,
        );
        if trimmed.starts_with('/') {
            self.phase = InputPhase::Adjudicating;
            return vec![InputEffect::Adjudicate { attempt, draft }];
        }
        self.send(&attempt)
    }

    fn on_adjudicated(
        &mut self,
        attempt: &SubmitAttempt,
        outcome: Option<PickOutcome>,
    ) -> Vec<InputEffect> {
        if self.phase != InputPhase::Adjudicating
            || self
                .inflight
                .as_ref()
                .is_none_or(|flight| flight.attempt.seq != attempt.seq)
        {
            return Vec::new();
        }
        match outcome {
            Some(PickOutcome::Claim { claim }) => {
                self.claim = Some(claim.clone());
                self.phase = InputPhase::Submitting;
                let args = self
                    .inflight
                    .as_ref()
                    .map(|flight| args_after(&flight.attempt.draft_snapshot, &claim.token))
                    .unwrap_or_default();
                vec![InputEffect::BeginSubmit {
                    attempt: attempt.clone(),
                    claim,
                    args,
                }]
            }
            Some(outcome) if outcome.is_handled() => {
                self.inflight = None;
                self.phase = InputPhase::Plain;
                Vec::new()
            }
            Some(_) => {
                self.inflight = None;
                self.phase = InputPhase::Plain;
                Vec::new()
            }
            None => self.send(attempt),
        }
    }

    fn on_adjudication_failed(
        &mut self,
        attempt: &SubmitAttempt,
        message: String,
    ) -> Vec<InputEffect> {
        if self.phase != InputPhase::Adjudicating
            || self
                .inflight
                .as_ref()
                .is_none_or(|flight| flight.attempt.seq != attempt.seq)
        {
            return Vec::new();
        }
        self.inflight = None;
        self.phase = InputPhase::Plain;
        vec![InputEffect::Notice {
            level: NoticeLevel::Error,
            text: message,
        }]
    }

    fn on_submit_settled(
        &mut self,
        attempt: &SubmitAttempt,
        ok: bool,
        command: Option<CommandClaim>,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    ) -> Vec<InputEffect> {
        if self.phase != InputPhase::Submitting
            || self
                .inflight
                .as_ref()
                .is_none_or(|flight| flight.attempt.seq != attempt.seq)
        {
            return Vec::new();
        }
        let flight = self.inflight.take().expect("inflight checked above");
        if ok {
            self.phase = InputPhase::Plain;
            self.claim = None;
            let mut effects = vec![InputEffect::CommitDraft {
                retain_suffix_of: Some(flight.attempt.draft_snapshot),
            }];
            if let Some(text) = outcome.as_ref().and_then(|outcome| outcome.text.clone()) {
                effects.push(InputEffect::Notice {
                    level: if outcome
                        .is_some_and(|outcome| outcome.kind == SubmitOutcomeKind::Error)
                    {
                        NoticeLevel::Error
                    } else {
                        NoticeLevel::Info
                    },
                    text,
                });
            }
            return effects;
        }
        let text = message.or_else(|| outcome.as_ref().and_then(|outcome| outcome.text.clone()));
        self.claim = command.clone();
        self.phase = if command.is_some() {
            InputPhase::Claimed
        } else {
            InputPhase::Plain
        };
        text.map(|text| {
            vec![InputEffect::Notice {
                level: NoticeLevel::Error,
                text,
            }]
        })
        .unwrap_or_default()
    }

    fn on_sink_settled(
        &mut self,
        attempt: &SubmitAttempt,
        ok: bool,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    ) -> Vec<InputEffect> {
        if self.phase != InputPhase::Sending
            || self
                .inflight
                .as_ref()
                .is_none_or(|flight| flight.attempt.seq != attempt.seq)
        {
            return Vec::new();
        }
        self.inflight = None;
        self.phase = InputPhase::Plain;
        let mut effects = if ok {
            vec![InputEffect::CommitDraft {
                retain_suffix_of: None,
            }]
        } else {
            Vec::new()
        };
        if let Some(text) =
            message.or_else(|| outcome.as_ref().and_then(|outcome| outcome.text.clone()))
        {
            effects.push(InputEffect::Notice {
                level: if ok
                    && outcome
                        .as_ref()
                        .is_none_or(|outcome| outcome.kind != SubmitOutcomeKind::Error)
                {
                    NoticeLevel::Info
                } else {
                    NoticeLevel::Error
                },
                text,
            });
        }
        effects
    }

    fn on_release(&mut self) -> Vec<InputEffect> {
        if let Some(flight) = self.inflight.take() {
            flight.controller.abort();
        }
        self.phase = InputPhase::Plain;
        self.claim = None;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(draft: &str) -> InputEvent {
        InputEvent::Enter {
            allow_empty: false,
            mode: InputSubmitMode::Queue,
            draft: draft.into(),
            occurrences: vec![],
            quotes: vec![],
            attachment_ids: vec![],
            submission: None,
        }
    }

    #[test]
    fn submit_mode_resolution_matches_busy_enter_policy() {
        assert_eq!(
            resolve_submit_mode(
                InputSubmitMode::Steer,
                false,
                ComposerSubmitGesture::Enter,
                true
            ),
            InputSubmitMode::Queue
        );
        assert_eq!(
            resolve_submit_mode(
                InputSubmitMode::Steer,
                true,
                ComposerSubmitGesture::Enter,
                false
            ),
            InputSubmitMode::Queue
        );
        assert_eq!(
            resolve_submit_mode(
                InputSubmitMode::Steer,
                true,
                ComposerSubmitGesture::Enter,
                true
            ),
            InputSubmitMode::Steer
        );
        assert_eq!(
            resolve_submit_mode(
                InputSubmitMode::Queue,
                true,
                ComposerSubmitGesture::Accelerated,
                true
            ),
            InputSubmitMode::Steer
        );
        assert_eq!(
            resolve_submit_mode(
                InputSubmitMode::Steer,
                true,
                ComposerSubmitGesture::Accelerated,
                true
            ),
            InputSubmitMode::Queue
        );
    }

    #[test]
    fn empty_plain_enter_is_ignored() {
        let mut machine = SubmitMachine::default();
        assert!(machine.dispatch(enter("  \n")).is_empty());
        assert_eq!(machine.state().phase, InputPhase::Plain);
    }

    #[test]
    fn ordinary_enter_freezes_and_acceptance_clears_draft() {
        let mut machine = SubmitMachine::default();
        let effects = machine.dispatch(enter("hello"));
        assert!(matches!(effects[0], InputEffect::DefaultSink { .. }));
        assert_eq!(machine.state().phase, InputPhase::Sending);
        let attempt = machine.sending_attempt().unwrap().clone();
        let effects = machine.dispatch(InputEvent::SinkSettled {
            attempt,
            ok: true,
            outcome: None,
            message: None,
        });
        assert_eq!(
            effects,
            vec![InputEffect::CommitDraft {
                retain_suffix_of: None
            }]
        );
        assert_eq!(machine.state().phase, InputPhase::Plain);
    }

    #[test]
    fn slash_line_adjudicates_then_command_claim_submits() {
        let mut machine = SubmitMachine::default();
        let effects = machine.dispatch(enter("/goal ship it"));
        assert!(matches!(effects[0], InputEffect::Adjudicate { .. }));
        let attempt = machine.inflight.as_ref().unwrap().attempt.clone();
        let claim = CommandClaim {
            name: "goal".into(),
            token: "/goal ".into(),
            hint: None,
            attachments: None,
        };
        let effects = machine.dispatch(InputEvent::Adjudicated {
            attempt: attempt.clone(),
            outcome: Some(PickOutcome::Claim {
                claim: claim.clone(),
            }),
        });
        assert_eq!(
            effects,
            vec![InputEffect::BeginSubmit {
                attempt,
                claim,
                args: "ship it".into(),
            }]
        );
        assert_eq!(machine.state().phase, InputPhase::Submitting);
    }

    #[test]
    fn release_aborts_inflight_attempt() {
        let mut machine = SubmitMachine::default();
        machine.dispatch(enter("hello"));
        let signal = machine.sending_attempt().unwrap().signal.clone();
        machine.dispatch(InputEvent::Release);
        assert!(signal.aborted());
        assert_eq!(machine.state().phase, InputPhase::Plain);
    }
}
