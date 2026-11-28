//! Agent registry, handles, model-selection projection, turn-boundary projection,
//! archive admission, consumed-work tracking, and the model-switch notice.
//!
//! Ported from `packages/core/agent/src/{index,types,runtime-types,model-selection,projection,dispatch,archive-admission,consumed-work}.ts`.
//!
//! The cordis-specific machinery of the oracle (scope-carrier event dispatch,
//! `AsyncLocalStorage` initiator attribution, the factory/`Service` lifecycle)
//! has no native counterpart yet; the portable decision logic those code paths
//! execute is implemented here exactly and the integration hooks are reported
//! as unresolved.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

/// Live operational status of an Agent (`idle` ⇄ `running`). Disposal is not a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum AgentRuntimeStatus {
    #[default]
    Idle,
    Running,
}

/// Source reason passed to `agent/created`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionStartSource {
    Startup,
    Resume,
    Clear,
    Compact,
}

/// One of the two ordered pending-message lists owned by an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InboxTarget {
    #[serde(rename = "next-turn")]
    NextTurn,
    #[serde(rename = "next-step")]
    NextStep,
}

/// Delivery target for `Agent::send`; the oracle declares exactly the inbox targets.
pub type SendTarget = InboxTarget;

/// Wire-JSON pending Inbox value reconstructed from durable inbox splices.
///
/// The typed fold state's full user-message type cannot cross a remote
/// boundary, so the projection table keeps this JSON-safe form. Keys serialize
/// exactly as `next-turn` / `next-step`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InboxWireState {
    #[serde(rename = "next-turn")]
    pub next_turn: Vec<Value>,
    #[serde(rename = "next-step")]
    pub next_step: Vec<Value>,
}

/// Fixed send presets (`followup`, `steer`, `inject`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendPreset {
    pub target: SendTarget,
    pub wakeup: bool,
}

impl SendPreset {
    /// `followup`: queue an ordinary follow-up turn and wake the driver.
    pub const FOLLOWUP: Self = Self {
        target: SendTarget::NextTurn,
        wakeup: true,
    };
    /// `steer`: submit steering for the nearest step and wake the driver.
    pub const STEER: Self = Self {
        target: SendTarget::NextStep,
        wakeup: true,
    };
    /// `inject`: queue model-facing context for the next pre-step without waking.
    pub const INJECT: Self = Self {
        target: SendTarget::NextStep,
        wakeup: false,
    };
}

/// Options for `Agent::cancel`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CancelOptions {
    /// Preserve queued and steering inbox items instead of discarding them.
    /// The active turn is still aborted, and no canceled inbox splice is logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_inbox: Option<bool>,
}

/// Whether and with which messages the loop enters a proposed step.
///
/// Messages stay in wire-JSON form here; the loop lane owns the typed message
/// values and converts at its own boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum PreStepDecision {
    Reject,
    Enter {
        messages: Vec<Value>,
        /// Start a distinct model-message series before this step's admitted messages.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        starts_request_series: Option<bool>,
    },
}

/// Action returned by a listener that owns model-request recovery.
/// The oracle type is `{ kind: 'retry' } | undefined`; `None` leaves the failure terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum RequestErrorAction {
    Retry,
}

/// Per-agent model and generation options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

impl AgentOptions {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(mt) = self.max_tokens
            && (mt == 0 || mt > MAX_SAFE_INTEGER)
        {
            return Err("AgentOptions.maxTokens must be a positive safe integer".into());
        }
        Ok(())
    }
}

/// Complete model selection record. An absent effort is `exactOptional` in the
/// oracle schema: the key is omitted, never null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

impl ModelSelection {
    /// `toSelection`: build a detached selection, omitting an absent effort.
    pub fn detached(&self) -> Self {
        self.clone()
    }
}

/// Compare provider and model without comparing reasoning effort.
pub fn same_route(left: &ModelSelection, right: &ModelSelection) -> bool {
    left.provider == right.provider && left.model == right.model
}

/// Compare complete selections, treating absent effort as its own value.
pub fn same_model_selection(left: Option<&ModelSelection>, right: Option<&ModelSelection>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(l), Some(r)) => same_route(l, r) && l.reasoning_effort == r.reasoning_effort,
        _ => false,
    }
}

/// Durable model-selection state for one Session. Both fields are nullable in
/// the oracle state schema, so they serialize as explicit nulls rather than
/// omitted keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelectionProjectionState {
    /// Selection used by the latest recorded model request.
    pub last_used: Option<ModelSelection>,
    /// Later recorded selection not yet used by a matching model request.
    pub pending: Option<ModelSelection>,
}

/// Client view of the durable model-selection fold (`wire.view`):
/// `next` is the pending choice when present, otherwise the last used one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelectionProjection {
    pub last_used: Option<ModelSelection>,
    pub next: Option<ModelSelection>,
}

impl ModelSelectionProjectionState {
    /// Fold `model/selection` and `request/header` events.
    ///
    /// Recorded selections become the pending choice, and each request header
    /// retires a matching one. An effort the adapter defaulted on a recorded
    /// request is omitted, so later requests resolve the default again instead
    /// of pinning it as a choice.
    pub fn apply(&mut self, event: &EventEnvelope) {
        match event.kind.as_str() {
            "model/selection" => {
                if let (Some(provider), Some(model)) = (
                    event.data.get("provider").and_then(Value::as_str),
                    event.data.get("model").and_then(Value::as_str),
                ) {
                    self.pending = Some(ModelSelection {
                        provider: provider.to_owned(),
                        model: model.to_owned(),
                        reasoning_effort: event
                            .data
                            .get("reasoningEffort")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    });
                }
            }
            "request/header" => {
                let header = event.data.get("header").unwrap_or(&event.data);
                let cfg = header.get("config").unwrap_or(header);
                if let (Some(provider), Some(model)) = (
                    cfg.get("provider").and_then(Value::as_str),
                    cfg.get("model").and_then(Value::as_str),
                ) {
                    let adapter_defaulted_effort = header
                        .get("adapterDefaults")
                        .and_then(|defaults| defaults.get("reasoningEffort"))
                        .and_then(Value::as_bool)
                        == Some(true);
                    let used = ModelSelection {
                        provider: provider.to_owned(),
                        model: model.to_owned(),
                        reasoning_effort: if adapter_defaulted_effort {
                            None
                        } else {
                            cfg.get("reasoningEffort")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned)
                        },
                    };
                    if self.pending.as_ref() == Some(&used) {
                        self.pending = None;
                    }
                    self.last_used = Some(used);
                }
            }
            _ => {}
        }
    }

    /// The recorded selection: the pending choice when present, else the last request's.
    pub fn recorded(&self) -> Option<&ModelSelection> {
        self.pending.as_ref().or(self.last_used.as_ref())
    }

    /// Precedence: recorded pending choice > last request > live options.
    /// (`AgentModel.current()`: recorded choices take precedence over the last
    /// request and then the Agent's live options.)
    pub fn current(&self, live_options: &AgentOptions) -> Option<ModelSelection> {
        if let Some(recorded) = self.recorded() {
            return Some(recorded.detached());
        }
        match (&live_options.provider, &live_options.model) {
            (Some(provider), Some(model)) => Some(ModelSelection {
                provider: provider.clone(),
                model: model.clone(),
                reasoning_effort: live_options.reasoning_effort.clone(),
            }),
            _ => None,
        }
    }

    /// Whether `AgentModel.select()` would durably append a `model/selection`
    /// event: an equal RECORDED choice is a no-op, while an options-only
    /// fallback never suppresses the record.
    pub fn selection_record_needed(&self, selection: &ModelSelection) -> bool {
        !same_model_selection(self.recorded(), Some(selection))
    }

    /// The wire view: `{ lastUsed, next }` with `next = pending ?? lastUsed`.
    pub fn view(&self) -> ModelSelectionProjection {
        ModelSelectionProjection {
            last_used: self.last_used.clone(),
            next: self.pending.clone().or_else(|| self.last_used.clone()),
        }
    }
}

/// Character bound for one durable notice summary (`CONTEXT_SUMMARY_MAX_CHARS`).
pub const CONTEXT_SUMMARY_MAX_CHARS: usize = 120;

/// Bound one notice summary to the durable one-line bound, ellipsizing with `…`.
pub fn bound_context_summary(summary: &str) -> String {
    if summary.chars().count() <= CONTEXT_SUMMARY_MAX_CHARS {
        return summary.to_owned();
    }
    let mut out: String = summary
        .chars()
        .take(CONTEXT_SUMMARY_MAX_CHARS - 1)
        .collect();
    out.push('…');
    out
}

/// Label one route relative to another: the bare model when both selections
/// share a provider, otherwise `provider/model`.
pub fn route_label(route: &ModelSelection, other: &ModelSelection) -> String {
    if route.provider == other.provider {
        route.model.clone()
    } else {
        format!("{}/{}", route.provider, route.model)
    }
}

/// Exact model-visible text of the switch notice appended to a step whose fixed
/// route differs from the last request header.
pub fn model_switch_notice_text(previous: &ModelSelection, selected: &ModelSelection) -> String {
    let from = route_label(previous, selected);
    let to = route_label(selected, previous);
    format!(
        "[model changed: assistant turns above this point were generated by {from}; the session continues with {to}]"
    )
}

/// Bounded `${from} → ${to}` summary recorded as the notice's context summary.
pub fn model_switch_notice_summary(previous: &ModelSelection, selected: &ModelSelection) -> String {
    let from = route_label(previous, selected);
    let to = route_label(selected, previous);
    bound_context_summary(&format!("{from} → {to}"))
}

/// Build the complete wire-JSON user message of a model-switch notice:
/// `createUserMessage` with one text block and the `model-selection`/`notice`
/// source. The caller owns identity generation and passes the fresh message id.
pub fn model_switch_notice(
    id: &str,
    previous: &ModelSelection,
    selected: &ModelSelection,
) -> Value {
    json!({
        "id": id,
        "role": "user",
        "content": [{
            "type": "text",
            "text": model_switch_notice_text(previous, selected),
        }],
        "source": {
            "kind": "model-selection",
            "form": "notice",
            "summary": model_switch_notice_summary(previous, selected),
        },
    })
}

/// The notice gate of `installModelSelection`'s `agent/pre-step` listener:
/// whether a model-switch notice joins the step's admitted messages.
///
/// A notice is appended only when the step survives rejection and cancellation,
/// is not an emptied no-request decision, and the step's fixed route differs
/// from the last request header. Effort-only changes add no notice.
///
/// - `decision_rejected`: the waterfall's decision is `reject`.
/// - `signal_aborted`: the turn signal is already aborted.
/// - `decision_message_count`: messages in the decision after the waterfall.
/// - `step`: the proposed step number.
/// - `offered_message_count`: messages the loop removed from the inbox for this step.
/// - `previous_route`: `(provider, model)` of the last recorded request header
///   config, when one exists.
/// - `selection`: the captured step selection.
#[allow(clippy::too_many_arguments)]
pub fn switch_notice_applies(
    decision_rejected: bool,
    signal_aborted: bool,
    decision_message_count: usize,
    step: u64,
    offered_message_count: usize,
    previous_route: Option<(&str, &str)>,
    selection: &ModelSelection,
) -> bool {
    if decision_rejected || signal_aborted {
        return false;
    }
    // The loop skips an empty first step and an emptied offered continuation.
    if decision_message_count == 0 && (step == 1 || offered_message_count > 0) {
        return false;
    }
    match previous_route {
        None => false,
        Some((provider, model)) => !(provider == selection.provider && model == selection.model),
    }
}

/// Latest step boundary recorded in the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct StepBoundary {
    pub kind: StepBoundaryKind,
    pub seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum StepBoundaryKind {
    Start,
    End,
}

/// Turn-boundary projection readable without a live Agent (`turnBoundaryOf(session)`).
/// Nullable fields serialize as explicit nulls, matching the oracle state schema.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TurnBoundaryProjection {
    /// Seq of the open turn's `turn/start`, or null between turns.
    pub open_turn_start_seq: Option<u64>,
    /// Seq of the latest `step/start` event, or null before the first step.
    pub last_step_start_seq: Option<u64>,
    /// The latest step boundary and its seq, or null before the first step boundary.
    pub last_step_boundary: Option<StepBoundary>,
    /// Turn number of the latest `turn/start`; 0 before the first turn.
    pub last_turn: u64,
}

impl TurnBoundaryProjection {
    pub fn from_events(events: &[EventEnvelope]) -> Self {
        let mut proj = Self::default();
        for ev in events {
            proj.apply(ev);
        }
        proj
    }

    pub fn apply(&mut self, event: &EventEnvelope) {
        match event.kind.as_str() {
            "turn/start" => {
                self.open_turn_start_seq = Some(event.seq.get());
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    self.last_turn = turn;
                }
            }
            "turn/end" => {
                self.open_turn_start_seq = None;
            }
            "step/start" => {
                self.last_step_start_seq = Some(event.seq.get());
                self.last_step_boundary = Some(StepBoundary {
                    kind: StepBoundaryKind::Start,
                    seq: event.seq.get(),
                });
            }
            "step/end" => {
                self.last_step_boundary = Some(StepBoundary {
                    kind: StepBoundaryKind::End,
                    seq: event.seq.get(),
                });
            }
            _ => {}
        }
    }
}

/// How one agent log accounts for the work it consumed.
///
/// The turn and step vocabulary alone cannot answer this: a turn that stops
/// before its first step leaves a `turn/end` shaped exactly like the balanced
/// no-op turns a rejection or an empty claim produces. The missing fact is the
/// inbox's own record — `removedCount` and a cancellation's `outcome`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConsumedWork {
    /// The latest closed turn that accounts for consumed work: one that entered
    /// a model step, or one that claimed inbox input and then failed, was
    /// stopped, or was rejected. Absent when no turn closed over any work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<EventEnvelope>,
    /// Whether accepted work was cancelled out of the inbox, unrun, after that
    /// turn — the only account of input a cancellation took before any turn
    /// could open over it.
    pub dropped_unrun: bool,
}

/// Whether a turn that consumed input but never reached a step ends in a way
/// that accounts for that input. Only a `completed` end does not: it had
/// nothing left to run once its claim was rewritten away. A `blocked` end is
/// that input's ending too — the pre-step rejection that produced it discarded
/// the claimed messages, so the work it took will never run. An unnameable
/// ending over consumed input must not read as success.
fn accounts_for_claim(reason_kind: Option<&str>) -> bool {
    reason_kind != Some("completed")
}

/// Fold one agent log, or an owned suffix of one, into its account of consumed
/// work. Single pass, and every input is the log itself: no caller has to sample
/// live state before cancelling, so a cancellation issued by anyone reads the same.
pub fn fold_consumed_work(events: &[EventEnvelope]) -> ConsumedWork {
    let mut stepped: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut claimed: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut open: Option<u64> = None;
    let mut end: Option<EventEnvelope> = None;
    let mut dropped_unrun = false;
    for event in events {
        match event.kind.as_str() {
            "turn/start" => {
                open = event.data.get("turn").and_then(Value::as_u64);
            }
            "step/start" => {
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    stepped.insert(turn);
                }
            }
            "agent/inbox/spliced" => {
                let data = &event.data;
                let Some(_removed_count) = data.get("removedCount").and_then(Value::as_u64) else {
                    continue;
                };
                let inserted_len = data
                    .get("inserted")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if data.get("outcome").and_then(Value::as_str) == Some("canceled") {
                    // A replacement keeps the work pending under a new identity, so
                    // only a cancellation that leaves nothing behind drops it.
                    if inserted_len == 0 {
                        dropped_unrun = true;
                    }
                } else if let Some(turn) = open {
                    // Claims are the loop's own step-boundary reads, always inside a turn.
                    claimed.insert(turn);
                }
            }
            "turn/end" => {
                let turn = event.data.get("turn").and_then(Value::as_u64);
                open = None;
                let reason_kind = event
                    .data
                    .get("reason")
                    .and_then(|reason| reason.get("kind"))
                    .and_then(Value::as_str);
                let accounted = turn.is_some_and(|t| stepped.remove(&t))
                    || (turn.is_some_and(|t| claimed.remove(&t))
                        && accounts_for_claim(reason_kind));
                if accounted {
                    end = Some(event.clone());
                    // Anything dropped before this turn closed is what its own ending
                    // reports; only a later drop is still unaccounted for.
                    dropped_unrun = false;
                }
            }
            _ => {}
        }
    }
    ConsumedWork { end, dropped_unrun }
}

/// Archive-admission decision logic of `installTurnArchiveAdmission`.
///
/// The oracle answers `workspace/session-activity` with the `turn` family
/// while the Session's Agent is running (a turn waiting for an approval or an
/// answer included), ahead of later providers, and answers
/// `workspace/session-stop` by cancelling that turn with `{ kind: 'user' }`
/// and no `keepInbox`, so queued input is discarded with a logged inbox splice
/// instead of waking the archived Session later. An idle or unknown session
/// contributes nothing and is never cancelled. After the registry fiber is
/// disposed the listeners answer nothing — the native owner of that lifecycle
/// must unregister these answers at the same point.
pub struct TurnArchiveAdmission;

impl TurnArchiveAdmission {
    /// The activity kind this admission contributes for a running session.
    pub const TURN_ACTIVITY_KIND: &'static str = "turn";

    /// Whether the session's own agent contributes the `turn` activity family:
    /// only while a live agent is running. The contribution is prepended ahead
    /// of later providers.
    pub fn contributes_turn_activity(status: Option<AgentRuntimeStatus>) -> bool {
        status == Some(AgentRuntimeStatus::Running)
    }

    /// Whether `workspace/session-stop` cancels this session's agent. The cancel
    /// uses the user cause and no options — critically no `keepInbox`.
    pub fn cancels_on_session_stop(status: Option<AgentRuntimeStatus>) -> bool {
        status == Some(AgentRuntimeStatus::Running)
    }
}

/// Entry tracked inside `AgentRegistry`.
#[derive(Debug, Clone)]
pub struct RegisteredAgent {
    pub id: SessionId,
    pub status: AgentRuntimeStatus,
    pub options: AgentOptions,
    pub start_source: SessionStartSource,
    pub maintenance_active: bool,
}

/// Registry owning active Agents, archive admission checks, and idempotent disposal.
///
/// The oracle's registry is a cordis `Service` whose entries pair live Agent
/// objects with their scope carriers; this native core tracks the same
/// collision boundary (one exact entry per id) and the lifecycle facts the
/// portable decision logic reads.
#[derive(Clone, Default)]
pub struct AgentRegistry {
    agents: Arc<RwLock<HashMap<SessionId, RegisteredAgent>>>,
}

impl AgentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert an already-constructed agent. The authoritative collision boundary:
    /// concurrent creations may both prepare, but only one exact entry can publish.
    pub fn register(&self, agent: RegisteredAgent) -> Result<(), String> {
        agent.options.validate()?;
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if guard.contains_key(&agent.id) {
            return Err(format!("agent \"{}\" is already registered", agent.id));
        }
        guard.insert(agent.id.clone(), agent);
        Ok(())
    }

    pub fn get(&self, id: &SessionId) -> Option<RegisteredAgent> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .get(id)
            .cloned()
    }

    pub fn set_status(&self, id: &SessionId, status: AgentRuntimeStatus) -> bool {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if let Some(agent) = guard.get_mut(id) {
            agent.status = status;
            true
        } else {
            false
        }
    }

    /// Maintenance runs only when the agent is idle and no other maintenance task owns it
    /// (`runMaintenance` throws synchronously when turn-driving or another
    /// maintenance task already owns the agent).
    pub fn try_begin_maintenance(&self, id: &SessionId) -> Result<(), String> {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        let agent = guard
            .get_mut(id)
            .ok_or_else(|| format!("agent not found: {id}"))?;
        if agent.status != AgentRuntimeStatus::Idle {
            return Err("cannot run maintenance while agent is running".into());
        }
        if agent.maintenance_active {
            return Err("another maintenance task already owns this agent".into());
        }
        agent.maintenance_active = true;
        Ok(())
    }

    pub fn end_maintenance(&self, id: &SessionId) {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if let Some(agent) = guard.get_mut(id) {
            agent.maintenance_active = false;
        }
    }

    /// Whether this session contributes the `turn` archive-admission activity
    /// family: only while its live agent is running.
    pub fn archive_turn_activity(&self, id: &SessionId) -> bool {
        let guard = self.agents.read().expect("agent registry poisoned");
        TurnArchiveAdmission::contributes_turn_activity(guard.get(id).map(|agent| agent.status))
    }

    /// Whether `workspace/session-stop` cancels this session's agent (user
    /// cause, no `keepInbox`).
    pub fn archive_stop_cancels(&self, id: &SessionId) -> bool {
        let guard = self.agents.read().expect("agent registry poisoned");
        TurnArchiveAdmission::cancels_on_session_stop(guard.get(id).map(|agent| agent.status))
    }

    /// Idempotent disposal: removes the agent from the registry.
    pub fn dispose(&self, id: &SessionId) -> Option<RegisteredAgent> {
        self.agents
            .write()
            .expect("agent registry poisoned")
            .remove(id)
    }

    /// All live agents, in registration order is not guaranteed; use for inspection only.
    pub fn list(&self) -> Vec<RegisteredAgent> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .values()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use dsh_prelude::serde_json::json;

    fn envelope(seq: u64, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }
    }

    fn message(text: &str) -> Value {
        json!({
            "id": format!("m-{text}"),
            "role": "user",
            "content": [{ "type": "text", "text": text }],
            "source": { "kind": "user" },
        })
    }

    struct Log {
        events: Vec<EventEnvelope>,
    }

    impl Log {
        fn new() -> Self {
            Self { events: Vec::new() }
        }

        fn push(&mut self, kind: &str, data: Value) {
            let seq = self.events.len() as u64;
            self.events.push(envelope(seq, kind, data));
        }

        fn accept(&mut self, text: &str) {
            self.push(
                "agent/inbox/spliced",
                json!({ "target": "next-turn", "start": 0, "inserted": [message(text)] }),
            );
        }

        fn claim(&mut self) {
            self.push(
                "agent/inbox/spliced",
                json!({ "target": "next-turn", "start": 0, "removedCount": 1, "inserted": [] }),
            );
        }

        fn cancel_pending(&mut self) {
            self.push(
                "agent/inbox/spliced",
                json!({ "target": "next-turn", "start": 0, "removedCount": 1, "inserted": [], "outcome": "canceled" }),
            );
        }

        fn stepped_turn(&mut self, turn: u64, reason: Value) {
            self.push("turn/start", json!({ "turn": turn }));
            self.claim();
            self.push("step/start", json!({ "turn": turn, "step": 1 }));
            self.push("step/end", json!({ "turn": turn, "step": 1 }));
            self.push("turn/end", json!({ "turn": turn, "reason": reason }));
        }
    }

    #[test]
    fn model_selection_precedence_and_clear_on_matching_header() {
        let mut state = ModelSelectionProjectionState::default();
        let live = AgentOptions {
            provider: Some("deepseek".into()),
            model: Some("deepseek-chat".into()),
            reasoning_effort: None,
            max_tokens: Some(4096),
        };
        assert_eq!(state.current(&live).unwrap().model, "deepseek-chat");

        state.apply(&envelope(
            0,
            "model/selection",
            json!({ "provider": "deepseek", "model": "deepseek-reasoner" }),
        ));
        assert_eq!(state.current(&live).unwrap().model, "deepseek-reasoner");
        assert!(state.pending.is_some());

        state.apply(&envelope(
            1,
            "request/header",
            json!({ "header": { "config": { "provider": "deepseek", "model": "deepseek-reasoner" } } }),
        ));
        assert!(state.pending.is_none());
        assert_eq!(state.last_used.as_ref().unwrap().model, "deepseek-reasoner");
    }

    #[test]
    fn model_selection_state_serializes_nullable_fields_as_null() {
        let state = ModelSelectionProjectionState::default();
        let json = dsh_prelude::serde_json::to_value(&state).unwrap();
        assert_eq!(json, json!({ "lastUsed": null, "pending": null }));
    }

    #[test]
    fn model_selection_wire_view_next_is_pending_then_last_used() {
        let mut state = ModelSelectionProjectionState::default();
        assert_eq!(
            dsh_prelude::serde_json::to_value(state.view()).unwrap(),
            json!({ "lastUsed": null, "next": null })
        );
        let selected = ModelSelection {
            provider: "beta".into(),
            model: "b1".into(),
            reasoning_effort: Some("high".into()),
        };
        state.apply(&envelope(
            0,
            "model/selection",
            json!({ "provider": "beta", "model": "b1", "reasoningEffort": "high" }),
        ));
        let view = state.view();
        assert_eq!(view.next.as_ref(), Some(&selected));
        assert_eq!(view.last_used, None);
        state.apply(&envelope(
            1,
            "request/header",
            json!({ "header": { "config": { "provider": "beta", "model": "b1", "reasoningEffort": "high" } } }),
        ));
        let view = state.view();
        assert_eq!(view.last_used.as_ref(), Some(&selected));
        assert_eq!(view.next.as_ref(), Some(&selected));
    }

    #[test]
    fn adapter_defaulted_effort_is_omitted_while_explicit_effort_is_retained() {
        let mut state = ModelSelectionProjectionState::default();
        state.apply(&envelope(
            0,
            "model/selection",
            json!({ "provider": "beta", "model": "b1" }),
        ));
        state.apply(&envelope(
            1,
            "request/header",
            json!({ "header": { "config": { "provider": "beta", "model": "b1", "reasoningEffort": "high" }, "adapterDefaults": { "reasoningEffort": true } } }),
        ));
        // The adapter defaulted the effort, so the recorded selection has none —
        // and it still matches and retires the pending choice.
        assert!(state.pending.is_none());
        assert_eq!(state.last_used.as_ref().unwrap().reasoning_effort, None);
        state.apply(&envelope(
            2,
            "request/header",
            json!({ "header": { "config": { "provider": "beta", "model": "b1", "reasoningEffort": "low" } } }),
        ));
        assert_eq!(
            state
                .last_used
                .as_ref()
                .unwrap()
                .reasoning_effort
                .as_deref(),
            Some("low")
        );
    }

    #[test]
    fn select_noop_only_for_equal_recorded_selection() {
        let mut state = ModelSelectionProjectionState::default();
        let selected = ModelSelection {
            provider: "beta".into(),
            model: "b1".into(),
            reasoning_effort: None,
        };
        // An options-only fallback never suppresses the record.
        assert!(state.selection_record_needed(&selected));
        state.apply(&envelope(
            0,
            "model/selection",
            json!({ "provider": "beta", "model": "b1" }),
        ));
        assert!(!state.selection_record_needed(&selected));
        let effortful = ModelSelection {
            reasoning_effort: Some("high".into()),
            ..selected.clone()
        };
        assert!(state.selection_record_needed(&effortful));
    }

    #[test]
    fn route_label_uses_bare_model_within_one_provider() {
        let a = ModelSelection {
            provider: "alpha".into(),
            model: "a0".into(),
            reasoning_effort: None,
        };
        let b = ModelSelection {
            provider: "alpha".into(),
            model: "a1".into(),
            reasoning_effort: None,
        };
        let c = ModelSelection {
            provider: "beta".into(),
            model: "b1".into(),
            reasoning_effort: None,
        };
        assert_eq!(route_label(&a, &b), "a0");
        assert_eq!(route_label(&c, &a), "beta/b1");
    }

    #[test]
    fn switch_notice_matches_oracle_text_and_wire_shape() {
        let previous = ModelSelection {
            provider: "alpha".into(),
            model: "a0".into(),
            reasoning_effort: None,
        };
        let selected = ModelSelection {
            provider: "beta".into(),
            model: "b1".into(),
            reasoning_effort: None,
        };
        let notice = model_switch_notice("msg-1", &previous, &selected);
        assert_eq!(
            notice,
            json!({
                "id": "msg-1",
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": "[model changed: assistant turns above this point were generated by alpha/a0; the session continues with beta/b1]",
                }],
                "source": {
                    "kind": "model-selection",
                    "form": "notice",
                    "summary": "alpha/a0 → beta/b1",
                },
            })
        );
    }

    #[test]
    fn switch_notice_same_provider_labels_bare_models() {
        let previous = ModelSelection {
            provider: "alpha".into(),
            model: "a0".into(),
            reasoning_effort: None,
        };
        let selected = ModelSelection {
            provider: "alpha".into(),
            model: "a1".into(),
            reasoning_effort: None,
        };
        assert_eq!(
            model_switch_notice_text(&previous, &selected),
            "[model changed: assistant turns above this point were generated by a0; the session continues with a1]"
        );
        assert_eq!(model_switch_notice_summary(&previous, &selected), "a0 → a1");
    }

    #[test]
    fn bound_summary_ellipsizes_beyond_120_chars() {
        let long = "x".repeat(130);
        let bounded = bound_context_summary(&long);
        assert_eq!(bounded.chars().count(), 120);
        assert!(bounded.ends_with('…'));
        let exact = "y".repeat(120);
        assert_eq!(bound_context_summary(&exact), exact);
    }

    #[test]
    fn switch_notice_gate_matches_pre_step_rules() {
        let selected = ModelSelection {
            provider: "beta".into(),
            model: "b1".into(),
            reasoning_effort: None,
        };
        let different_previous = Some(("alpha", "a0"));
        // Baseline: admitted continuation step with a differing previous route.
        assert!(switch_notice_applies(
            false,
            false,
            1,
            2,
            0,
            different_previous,
            &selected
        ));
        // Rejection and cancellation suppress.
        assert!(!switch_notice_applies(
            true,
            false,
            1,
            2,
            0,
            different_previous,
            &selected
        ));
        assert!(!switch_notice_applies(
            false,
            true,
            1,
            2,
            0,
            different_previous,
            &selected
        ));
        // Empty first step and emptied offered continuation suppress.
        assert!(!switch_notice_applies(
            false,
            false,
            0,
            1,
            0,
            different_previous,
            &selected
        ));
        assert!(!switch_notice_applies(
            false,
            false,
            0,
            2,
            1,
            different_previous,
            &selected
        ));
        // An empty decision that still admits nothing with nothing offered is a no-op-free pass.
        assert!(switch_notice_applies(
            false,
            false,
            0,
            2,
            0,
            different_previous,
            &selected
        ));
        // No previous request, or the same route, suppresses.
        assert!(!switch_notice_applies(
            false, false, 1, 2, 0, None, &selected
        ));
        assert!(!switch_notice_applies(
            false,
            false,
            1,
            2,
            0,
            Some(("beta", "b1")),
            &selected
        ));
    }

    #[test]
    fn consumed_work_reports_nothing_for_a_log_that_consumed_no_work() {
        let mut log = Log::new();
        log.accept("queued");
        let work = fold_consumed_work(&log.events);
        assert_eq!(
            work,
            ConsumedWork {
                end: None,
                dropped_unrun: false
            }
        );
    }

    #[test]
    fn consumed_work_reports_latest_turn_that_entered_a_step() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.stepped_turn(2, json!({ "kind": "max-tokens" }));
        let work = fold_consumed_work(&log.events);
        let end = work.end.expect("an accounting turn closed");
        assert_eq!(end.kind, "turn/end");
        assert_eq!(
            end.data,
            json!({ "turn": 2, "reason": { "kind": "max-tokens" } })
        );
        assert!(!work.dropped_unrun);
    }

    #[test]
    fn consumed_work_reports_claimed_turn_that_failed_before_any_step() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.push("turn/start", json!({ "turn": 2 }));
        log.claim();
        log.push(
            "turn/end",
            json!({ "turn": 2, "reason": { "kind": "error", "error": { "message": "ENOSPC", "code": "UNKNOWN" } } }),
        );
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(2));
    }

    #[test]
    fn consumed_work_reports_claimed_turn_stopped_before_any_step() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.push("turn/start", json!({ "turn": 2 }));
        log.claim();
        log.push(
            "turn/end",
            json!({ "turn": 2, "reason": { "kind": "aborted", "reason": { "kind": "user" } } }),
        );
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(2));
    }

    #[test]
    fn consumed_work_ignores_turns_that_took_no_input() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        for (turn, reason) in [
            (
                2,
                json!({ "kind": "aborted", "reason": { "kind": "parent" } }),
            ),
            (
                3,
                json!({ "kind": "error", "error": { "message": "x", "code": "UNKNOWN" } }),
            ),
            (4, json!({ "kind": "blocked" })),
        ] {
            log.push("turn/start", json!({ "turn": turn }));
            log.push("turn/end", json!({ "turn": turn, "reason": reason }));
        }
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(1));
    }

    #[test]
    fn consumed_work_reports_claimed_input_discarded_by_rejection() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.push("turn/start", json!({ "turn": 2 }));
        log.claim();
        log.push(
            "turn/end",
            json!({ "turn": 2, "reason": { "kind": "blocked" } }),
        );
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(2));
    }

    #[test]
    fn consumed_work_ignores_a_claim_its_own_turn_emptied() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.push("turn/start", json!({ "turn": 2 }));
        log.claim();
        log.push(
            "turn/end",
            json!({ "turn": 2, "reason": { "kind": "completed" } }),
        );
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(1));
    }

    #[test]
    fn consumed_work_credits_a_claim_with_no_open_turn_to_no_turn() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        // An owned suffix can begin inside a turn whose start it does not contain.
        log.claim();
        log.push(
            "turn/end",
            json!({ "turn": 2, "reason": { "kind": "aborted", "reason": { "kind": "user" } } }),
        );
        let work = fold_consumed_work(&log.events);
        assert_eq!(work.end.unwrap().data["turn"], json!(1));
    }

    #[test]
    fn consumed_work_reports_cancellation_after_the_last_accounting_turn() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.accept("never runs");
        log.cancel_pending();
        let work = fold_consumed_work(&log.events);
        assert!(work.end.is_some());
        assert!(work.dropped_unrun);
    }

    #[test]
    fn consumed_work_keeps_a_replacement_pending_rather_than_dropped() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.push(
            "agent/inbox/spliced",
            json!({ "target": "next-turn", "start": 0, "removedCount": 1, "inserted": [message("rewritten")], "outcome": "canceled" }),
        );
        assert!(!fold_consumed_work(&log.events).dropped_unrun);
    }

    #[test]
    fn consumed_work_later_accounting_turn_absorbs_an_earlier_drop() {
        let mut log = Log::new();
        log.stepped_turn(1, json!({ "kind": "completed" }));
        log.cancel_pending();
        log.stepped_turn(2, json!({ "kind": "completed" }));
        let work = fold_consumed_work(&log.events);
        assert!(work.end.is_some());
        assert_eq!(work.end.unwrap().data["turn"], json!(2));
        assert!(!work.dropped_unrun);
    }

    #[test]
    fn consumed_work_omits_end_key_when_absent() {
        let work = ConsumedWork {
            end: None,
            dropped_unrun: true,
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&work).unwrap(),
            json!({ "droppedUnrun": true })
        );
    }

    #[test]
    fn inbox_wire_state_uses_oracle_key_names() {
        let state = InboxWireState::default();
        assert_eq!(
            dsh_prelude::serde_json::to_value(&state).unwrap(),
            json!({ "next-turn": [], "next-step": [] })
        );
    }

    #[test]
    fn archive_admission_matches_oracle_rules() {
        // Only a running live agent contributes the turn family or is cancelled.
        for status in [None, Some(AgentRuntimeStatus::Idle)] {
            assert!(!TurnArchiveAdmission::contributes_turn_activity(status));
            assert!(!TurnArchiveAdmission::cancels_on_session_stop(status));
        }
        assert!(TurnArchiveAdmission::contributes_turn_activity(Some(
            AgentRuntimeStatus::Running
        )));
        assert!(TurnArchiveAdmission::cancels_on_session_stop(Some(
            AgentRuntimeStatus::Running
        )));
        assert_eq!(TurnArchiveAdmission::TURN_ACTIVITY_KIND, "turn");
    }

    #[test]
    fn registry_maintenance_and_archive_admission() {
        let reg = AgentRegistry::new();
        let id = SessionId::from("s-1");
        reg.register(RegisteredAgent {
            id: id.clone(),
            status: AgentRuntimeStatus::Idle,
            options: AgentOptions::default(),
            start_source: SessionStartSource::Startup,
            maintenance_active: false,
        })
        .unwrap();
        assert!(!reg.archive_turn_activity(&id));
        assert!(!reg.archive_stop_cancels(&id));
        reg.try_begin_maintenance(&id).unwrap();
        assert!(reg.try_begin_maintenance(&id).is_err());
        // Maintenance leaves public status idle, so archive admission does not answer.
        assert!(!reg.archive_turn_activity(&id));
        reg.end_maintenance(&id);
        reg.set_status(&id, AgentRuntimeStatus::Running);
        assert!(reg.archive_turn_activity(&id));
        assert!(reg.archive_stop_cancels(&id));
        // Duplicate publication is rejected at the collision boundary.
        assert!(
            reg.register(RegisteredAgent {
                id: id.clone(),
                status: AgentRuntimeStatus::Idle,
                options: AgentOptions::default(),
                start_source: SessionStartSource::Startup,
                maintenance_active: false,
            })
            .is_err()
        );
        // Idempotent disposal.
        assert!(reg.dispose(&id).is_some());
        assert!(reg.dispose(&id).is_none());
        assert!(!reg.archive_turn_activity(&id));
    }
}
