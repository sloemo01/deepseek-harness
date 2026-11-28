//! Durable workflow-run event vocabulary, projection, disclosure state machine,
//! and navigation derivation ported from `workflow-definition.ts` and the pure
//! parts of `WorkflowRunPanel.tsx`.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use super::locales;

/// Opaque durable Session identity used by workflow member payloads. The
/// session-controller lane owns the authoritative branded type; this transparent
/// facade keeps the exact wire shape without coupling the two migration lanes.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Direct-parent subagent mode carried in session projection values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubagentMode {
    OneShot,
    Continuable,
    Unknown,
}

/// Complete navigation target for one direct subagent child.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentAddress {
    pub parent_session_id: SessionId,
    pub child_session_id: SessionId,
    pub mode: SubagentMode,
}

/// The session-list facts consumed by the panel. This is the narrow read side
/// of `SessionListState`; the session-controller integration lane can project
/// its complete snapshot into this form.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkflowSessionListState {
    pub by_id: HashMap<SessionId, WorkflowChildSessionFacts>,
    /// Raw per-session projection value objects keyed by session. The panel
    /// reads only `values.subagent.mode` from the object stored here.
    pub subagent_modes: HashMap<SessionId, SubagentMode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowChildSessionFacts {
    pub id: SessionId,
    pub parent_id: Option<SessionId>,
    pub running: bool,
}

/// Status shown for a workflow, phase, or member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowRunStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl WorkflowRunStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }
}

/// Final renderer data for one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunMemberData {
    pub seq: u64,
    pub label: String,
    pub child_id: SessionId,
    pub status: WorkflowRunStatus,
}

/// Final renderer data for one exact phase identity. `None` is the absent
/// field; the empty string remains a distinct identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunPhaseData {
    pub key: String,
    pub phase: Option<String>,
    pub members: Vec<WorkflowRunMemberData>,
}

/// Final keyed Chat payload for one workflow run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunChatData {
    pub name: String,
    pub status: WorkflowRunStatus,
    pub phases: Vec<WorkflowRunPhaseData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowAgentOutcome {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStopReason {
    Completed,
    Cancelled,
    Error,
}

/// Durable `tool-workflow/run-start` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolWorkflowRunStartData {
    pub run_id: String,
    pub name: String,
}

/// Durable `tool-workflow/agent-start` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolWorkflowAgentStartData {
    pub run_id: String,
    pub seq: u64,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub child_id: SessionId,
}

/// Durable `tool-workflow/agent-end` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolWorkflowAgentEndData {
    pub run_id: String,
    pub seq: u64,
    pub outcome: WorkflowAgentOutcome,
}

/// Durable `tool-workflow/run-end` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolWorkflowRunEndData {
    pub run_id: String,
    pub stop_reason: WorkflowStopReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowMemberState {
    pub seq: u64,
    pub label: String,
    pub phase: Option<String>,
    pub child_id: SessionId,
    pub outcome: Option<WorkflowAgentOutcome>,
}

/// Fold state owned by one run id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowState {
    pub name: String,
    pub stop_reason: Option<WorkflowStopReason>,
    pub members: Vec<WorkflowMemberState>,
}

/// Build a collision-free phase key preserving absent versus empty identity.
pub fn workflow_phase_key(phase: Option<&str>) -> String {
    match phase {
        None => "missing".to_owned(),
        Some(phase) => format!("value:{}:{phase}", phase.encode_utf16().count()),
    }
}

pub const fn status_from_stop_reason(reason: WorkflowStopReason) -> WorkflowRunStatus {
    match reason {
        WorkflowStopReason::Completed => WorkflowRunStatus::Completed,
        WorkflowStopReason::Cancelled => WorkflowRunStatus::Cancelled,
        WorkflowStopReason::Error => WorkflowRunStatus::Failed,
    }
}

pub const fn status_from_outcome(outcome: WorkflowAgentOutcome) -> WorkflowRunStatus {
    match outcome {
        WorkflowAgentOutcome::Completed => WorkflowRunStatus::Completed,
        WorkflowAgentOutcome::Cancelled => WorkflowRunStatus::Cancelled,
        WorkflowAgentOutcome::Failed => WorkflowRunStatus::Failed,
    }
}

/// Narrow facade for the Conversation location facts this node consumes. The
/// conversation owner can adapt its complete location union without this UI
/// unit depending on that in-progress lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowTurnLocation {
    /// Session-level, unresolved, or any location outside a Turn/Step.
    OutsideTurn,
    /// The start event was inside a Step or Turn whose owning Turn is still open.
    OpenTurn,
    /// The start event was inside a Step or Turn whose owning Turn closed with
    /// `reason.kind = interrupted` or `forked`.
    AbandonedTurn,
}

/// A foreground run writes its run-end before its Tool Step ends, and a
/// background run outlives that Step, so ordinary closure says nothing about
/// liveness. Only an interrupted/forked owning Turn proves abandonment.
pub const fn turn_abandoned(location: WorkflowTurnLocation) -> bool {
    matches!(location, WorkflowTurnLocation::AbandonedTurn)
}

/// Project the folded durable state to the keyed Chat payload.
pub fn project_workflow(
    state: &WorkflowState,
    location: WorkflowTurnLocation,
) -> WorkflowRunChatData {
    let interrupted = state.stop_reason.is_none() && turn_abandoned(location);
    let mut phases: Vec<(String, Option<String>, Vec<WorkflowRunMemberData>)> = Vec::new();
    for member in &state.members {
        let phase = member.phase.clone();
        let key = workflow_phase_key(phase.as_deref());
        let index = match phases.iter().position(|(existing, _, _)| *existing == key) {
            Some(index) => index,
            None => {
                phases.push((key.clone(), phase, Vec::new()));
                phases.len() - 1
            }
        };
        let status = match member.outcome {
            Some(outcome) => status_from_outcome(outcome),
            None if interrupted => WorkflowRunStatus::Interrupted,
            None => WorkflowRunStatus::Running,
        };
        phases[index].2.push(WorkflowRunMemberData {
            seq: member.seq,
            label: member.label.clone(),
            child_id: member.child_id.clone(),
            status,
        });
    }
    WorkflowRunChatData {
        name: state.name.clone(),
        status: match state.stop_reason {
            Some(reason) => status_from_stop_reason(reason),
            None if interrupted => WorkflowRunStatus::Interrupted,
            None => WorkflowRunStatus::Running,
        },
        phases: phases
            .into_iter()
            .map(|(key, phase, members)| WorkflowRunPhaseData {
                key,
                phase,
                members,
            })
            .collect(),
    }
}

/// Conversation-definition constants for the keyed node family.
pub const WORKFLOW_RUN_KIND: &str = "workflow-run";
pub const WORKFLOW_RUN_TARGET: &str = "chat";

/// Classification required from the conversation location object. Keeping this
/// as a trait lets the conversation lane pass its exact location value through
/// view nodes while this unit reads only the abandonment fact it owns.
pub trait WorkflowLocationFacts {
    fn workflow_turn_location(&self) -> WorkflowTurnLocation;
}

impl WorkflowLocationFacts for WorkflowTurnLocation {
    fn workflow_turn_location(&self) -> WorkflowTurnLocation {
        *self
    }
}

/// Start provenance copied by `buildViewNode`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowNodeStart<L> {
    pub event_seq: u64,
    pub location: L,
}

/// Narrow conversation-node context read by the workflow Definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowNodeContext<L> {
    pub key: String,
    pub id: String,
    pub state: WorkflowState,
    pub start: Option<WorkflowNodeStart<L>>,
}

/// Exact Chat view-node shape emitted for a started workflow run. The location
/// remains generic so no fidelity is lost at the conversation boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunViewNode<L> {
    pub key: String,
    pub kind: &'static str,
    pub id: String,
    pub target: &'static str,
    pub anchor_seq: u64,
    pub location: L,
    pub visibility: &'static str,
    pub data: WorkflowRunChatData,
}

/// Port of `workflowRunDefinition.buildViewNode`: no start event means no node;
/// otherwise project from the start location and anchor at the start event seq.
pub fn build_view_node<L>(context: &WorkflowNodeContext<L>) -> Option<WorkflowRunViewNode<L>>
where
    L: Clone + WorkflowLocationFacts,
{
    let start = context.start.as_ref()?;
    let turn_location = start.location.workflow_turn_location();
    Some(WorkflowRunViewNode {
        key: context.key.clone(),
        kind: WORKFLOW_RUN_KIND,
        id: context.id.clone(),
        target: WORKFLOW_RUN_TARGET,
        anchor_seq: start.event_seq,
        location: start.location.clone(),
        visibility: "visible",
        data: project_workflow(&context.state, turn_location),
    })
}

pub fn update_agent_start(
    state: &WorkflowState,
    data: &ToolWorkflowAgentStartData,
) -> WorkflowState {
    let mut next = state.clone();
    next.members.push(WorkflowMemberState {
        seq: data.seq,
        label: data.label.clone(),
        phase: data.phase.clone(),
        child_id: data.child_id.clone(),
        outcome: None,
    });
    next
}

pub fn update_agent_end(state: &WorkflowState, data: &ToolWorkflowAgentEndData) -> WorkflowState {
    let mut next = state.clone();
    for member in &mut next.members {
        if member.seq == data.seq {
            member.outcome = Some(data.outcome);
        }
    }
    next
}

/// Definition match role for the durable workflow event family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowEventRole {
    Start,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowEventMatch {
    pub id: String,
    pub role: WorkflowEventRole,
}

fn run_id(data: &Value) -> Option<String> {
    data.get("runId").and_then(Value::as_str).map(str::to_owned)
}

/// Match the exact four durable event types and derive the keyed node id
/// (`String(event.data.runId)` in the TypeScript Definition).
pub fn match_workflow_event(kind: &str, data: &Value) -> Option<WorkflowEventMatch> {
    let role = match kind {
        "tool-workflow/run-start" => WorkflowEventRole::Start,
        "tool-workflow/agent-start" | "tool-workflow/agent-end" | "tool-workflow/run-end" => {
            WorkflowEventRole::Update
        }
        _ => return None,
    };
    Some(WorkflowEventMatch {
        id: run_id(data)?,
        role,
    })
}

/// Error produced by a defensive direct `start` call with the wrong event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunStartError;

impl std::fmt::Display for WorkflowRunStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("workflow-run start requires tool-workflow/run-start")
    }
}

impl std::error::Error for WorkflowRunStartError {}

/// Durable workflow event fold. Event ordering is append-only exactly as in the
/// TypeScript Definition; agent-end for an unknown seq is a no-op and unrelated
/// updates leave the state untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRunProjection {
    pub run_id: String,
    pub state: WorkflowState,
}

impl WorkflowRunProjection {
    pub fn start(data: &ToolWorkflowRunStartData) -> Self {
        Self {
            run_id: data.run_id.clone(),
            state: WorkflowState {
                name: data.name.clone(),
                stop_reason: None,
                members: Vec::new(),
            },
        }
    }

    pub fn apply_agent_start(&mut self, data: &ToolWorkflowAgentStartData) -> bool {
        if data.run_id != self.run_id {
            return false;
        }
        self.state = update_agent_start(&self.state, data);
        true
    }

    pub fn apply_agent_end(&mut self, data: &ToolWorkflowAgentEndData) -> bool {
        if data.run_id != self.run_id {
            return false;
        }
        self.state = update_agent_end(&self.state, data);
        true
    }

    pub fn apply_run_end(&mut self, data: &ToolWorkflowRunEndData) -> bool {
        if data.run_id != self.run_id {
            return false;
        }
        self.state.stop_reason = Some(data.stop_reason);
        true
    }

    pub fn project(&self, location: WorkflowTurnLocation) -> WorkflowRunChatData {
        project_workflow(&self.state, location)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisclosureMode {
    Clean,
    Running,
    Abnormal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisclosureFacts {
    pub mode: DisclosureMode,
    pub activity_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisclosureState {
    pub facts: DisclosureFacts,
    pub open: bool,
    pub pending_clean_collapse: bool,
}

pub const fn abnormal(status: WorkflowRunStatus) -> bool {
    matches!(
        status,
        WorkflowRunStatus::Failed | WorkflowRunStatus::Cancelled | WorkflowRunStatus::Interrupted
    )
}

pub fn phase_disclosure_facts(phase: &WorkflowRunPhaseData) -> DisclosureFacts {
    let mode = if phase.members.iter().any(|member| abnormal(member.status)) {
        DisclosureMode::Abnormal
    } else if phase
        .members
        .iter()
        .any(|member| member.status == WorkflowRunStatus::Running)
    {
        DisclosureMode::Running
    } else {
        DisclosureMode::Clean
    };
    DisclosureFacts {
        mode,
        activity_count: phase.members.len(),
    }
}

pub fn run_disclosure_facts(
    status: WorkflowRunStatus,
    phases: &[(String, DisclosureFacts)],
) -> DisclosureFacts {
    let mode = if abnormal(status)
        || phases
            .iter()
            .any(|(_, facts)| facts.mode == DisclosureMode::Abnormal)
    {
        DisclosureMode::Abnormal
    } else if status == WorkflowRunStatus::Running
        || phases
            .iter()
            .any(|(_, facts)| facts.mode == DisclosureMode::Running)
    {
        DisclosureMode::Running
    } else {
        DisclosureMode::Clean
    };
    DisclosureFacts {
        mode,
        activity_count: phases.iter().map(|(_, facts)| facts.activity_count).sum(),
    }
}

pub const fn initial_disclosure_state(facts: DisclosureFacts) -> DisclosureState {
    DisclosureState {
        facts,
        open: !matches!(facts.mode, DisclosureMode::Clean),
        pending_clean_collapse: false,
    }
}

/// Advance one status-driven disclosure. This is a line-for-line port of the
/// React reducer, including deferred clean collapse while content has focus.
pub fn advance_disclosure_state(
    current: DisclosureState,
    facts: DisclosureFacts,
    focus_within: bool,
) -> DisclosureState {
    if current.facts == facts {
        if !current.pending_clean_collapse || focus_within {
            return current;
        }
        return DisclosureState {
            open: false,
            pending_clean_collapse: false,
            ..current
        };
    }
    if facts.mode == DisclosureMode::Clean {
        let defer_collapse = current.open && focus_within;
        return DisclosureState {
            facts,
            open: defer_collapse,
            pending_clean_collapse: defer_collapse,
        };
    }
    if current.facts.mode == DisclosureMode::Clean
        || (facts.mode == DisclosureMode::Abnormal
            && current.facts.mode != DisclosureMode::Abnormal)
    {
        return DisclosureState {
            facts,
            open: true,
            pending_clean_collapse: false,
        };
    }
    DisclosureState {
        facts,
        open: current.open,
        pending_clean_collapse: false,
    }
}

pub const fn collapse_pending(state: DisclosureState) -> DisclosureState {
    if !state.pending_clean_collapse {
        state
    } else {
        DisclosureState {
            facts: state.facts,
            open: false,
            pending_clean_collapse: false,
        }
    }
}

/// Phase aggregate copy: active non-complete states in running/failed/
/// cancelled/interrupted order, with completed prepended only when interrupted
/// work also has completed members.
pub fn phase_status_summary(
    locale: dsh_ui_prelude::Locale,
    members: &[WorkflowRunMemberData],
) -> String {
    use WorkflowRunStatus::*;
    let count = |status| {
        members
            .iter()
            .filter(|member| member.status == status)
            .count()
    };
    let active = [Running, Failed, Cancelled, Interrupted]
        .into_iter()
        .filter(|status| count(*status) > 0)
        .collect::<Vec<_>>();
    if active.is_empty() {
        return locales::status_count(locale, Completed, count(Completed));
    }
    let mut visible = active.clone();
    if active.contains(&Interrupted) && count(Completed) > 0 {
        visible.insert(0, Completed);
    }
    visible
        .into_iter()
        .map(|status| locales::status_count(locale, status, count(status)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Per-session running facts supplied by the session-status lane. This narrow
/// facade is deliberate: `ui-session-status` is owned by another migration
/// unit, while the workflow panel needs only this boolean.
pub type WorkflowSessionStatuses = HashMap<SessionId, bool>;

fn projected_subagent_mode(
    sessions: &WorkflowSessionListState,
    child_id: &SessionId,
) -> Option<SubagentMode> {
    sessions.subagent_modes.get(child_id).copied()
}

/// Running members are navigable only while their own child Session is present
/// under this parent, has a valid subagent identity, and is observed running.
pub fn navigable_members(
    sessions: &WorkflowSessionListState,
    phases: &[WorkflowRunPhaseData],
    parent_id: &SessionId,
    statuses: &WorkflowSessionStatuses,
) -> HashMap<SessionId, SubagentMode> {
    let mut result = HashMap::new();
    for phase in phases {
        for member in &phase.members {
            let Some(child) = sessions.by_id.get(&member.child_id) else {
                continue;
            };
            let Some(mode) = projected_subagent_mode(sessions, &member.child_id) else {
                continue;
            };
            let running = statuses.get(&child.id).copied().unwrap_or(child.running);
            if member.status == WorkflowRunStatus::Running
                && child.parent_id.as_ref() == Some(parent_id)
                && running
            {
                result.insert(member.child_id.clone(), mode);
            }
        }
    }
    result
}

pub fn subagent_address(
    parent_session_id: &SessionId,
    child_session_id: &SessionId,
    mode: SubagentMode,
) -> SubagentAddress {
    SubagentAddress {
        parent_session_id: parent_session_id.clone(),
        child_session_id: child_session_id.clone(),
        mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(
        seq: u64,
        label: &str,
        phase: Option<&str>,
        status: WorkflowRunStatus,
    ) -> WorkflowMemberState {
        let _ = status;
        WorkflowMemberState {
            seq,
            label: label.into(),
            phase: phase.map(str::to_owned),
            child_id: SessionId::from(format!("child-{seq}")),
            outcome: None,
        }
    }

    #[test]
    fn phase_keys_preserve_absent_empty_and_collision_free_values() {
        assert_eq!(workflow_phase_key(None), "missing");
        assert_eq!(workflow_phase_key(Some("")), "value:0:");
        assert_eq!(workflow_phase_key(Some("ab")), "value:2:ab");
        assert_ne!(workflow_phase_key(None), workflow_phase_key(Some("")));
    }

    #[test]
    fn projection_groups_in_first_member_order_and_marks_abandoned_open_members() {
        let state = WorkflowState {
            name: "audit".into(),
            stop_reason: None,
            members: vec![
                member(1, "first", Some(""), WorkflowRunStatus::Running),
                member(2, "second", None, WorkflowRunStatus::Running),
            ],
        };
        let data = project_workflow(&state, WorkflowTurnLocation::AbandonedTurn);
        assert_eq!(data.status, WorkflowRunStatus::Interrupted);
        assert_eq!(data.phases[0].key, "value:0:");
        assert_eq!(data.phases[1].key, "missing");
        assert_eq!(
            data.phases[0].members[0].status,
            WorkflowRunStatus::Interrupted
        );
    }

    #[test]
    fn run_end_maps_error_to_failed_and_normal_turn_close_keeps_background_running() {
        let mut projection = WorkflowRunProjection::start(&ToolWorkflowRunStartData {
            run_id: "run".into(),
            name: "audit".into(),
        });
        assert_eq!(
            projection.project(WorkflowTurnLocation::OpenTurn).status,
            WorkflowRunStatus::Running
        );
        assert!(projection.apply_run_end(&ToolWorkflowRunEndData {
            run_id: "run".into(),
            stop_reason: WorkflowStopReason::Error,
        }));
        assert_eq!(
            projection.project(WorkflowTurnLocation::OpenTurn).status,
            WorkflowRunStatus::Failed
        );
    }

    #[test]
    fn disclosure_edges_match_the_react_reducer() {
        let running = DisclosureFacts {
            mode: DisclosureMode::Running,
            activity_count: 1,
        };
        let clean = DisclosureFacts {
            mode: DisclosureMode::Clean,
            activity_count: 1,
        };
        let state = initial_disclosure_state(running);
        assert!(state.open);
        let deferred = advance_disclosure_state(state, clean, true);
        assert!(deferred.open);
        assert!(deferred.pending_clean_collapse);
        assert_eq!(advance_disclosure_state(deferred, clean, true), deferred);
        let settled = advance_disclosure_state(deferred, clean, false);
        assert!(!settled.open);
        assert!(!settled.pending_clean_collapse);
    }

    #[test]
    fn phase_summary_orders_active_statuses_and_completed_interrupted_special_case() {
        let members = vec![
            WorkflowRunMemberData {
                seq: 1,
                label: "done".into(),
                child_id: "a".into(),
                status: WorkflowRunStatus::Completed,
            },
            WorkflowRunMemberData {
                seq: 2,
                label: "cut".into(),
                child_id: "b".into(),
                status: WorkflowRunStatus::Interrupted,
            },
        ];
        assert_eq!(
            phase_status_summary(dsh_ui_prelude::Locale::Zh, &members),
            "已完成 1 · 已中断 1"
        );
    }

    #[test]
    fn build_view_node_copies_identity_anchor_location_and_projects_start_state() {
        let context = WorkflowNodeContext {
            key: "key".into(),
            id: "run".into(),
            state: WorkflowState {
                name: "audit".into(),
                stop_reason: None,
                members: vec![],
            },
            start: Some(WorkflowNodeStart {
                event_seq: 42,
                location: WorkflowTurnLocation::OpenTurn,
            }),
        };
        let node = build_view_node(&context).expect("started node");
        assert_eq!(node.kind, "workflow-run");
        assert_eq!(node.target, "chat");
        assert_eq!(node.anchor_seq, 42);
        assert_eq!(node.visibility, "visible");
        assert_eq!(node.data.status, WorkflowRunStatus::Running);
    }

    #[test]
    fn navigation_requires_valid_identity_parent_and_running_child() {
        let parent = SessionId::from("parent");
        let child = SessionId::from("child");
        let sessions = WorkflowSessionListState {
            by_id: HashMap::from([(
                child.clone(),
                WorkflowChildSessionFacts {
                    id: child.clone(),
                    parent_id: Some(parent.clone()),
                    running: false,
                },
            )]),
            subagent_modes: HashMap::from([(child.clone(), SubagentMode::OneShot)]),
        };
        let phases = vec![WorkflowRunPhaseData {
            key: "missing".into(),
            phase: None,
            members: vec![WorkflowRunMemberData {
                seq: 1,
                label: "worker".into(),
                child_id: child.clone(),
                status: WorkflowRunStatus::Running,
            }],
        }];
        assert!(navigable_members(&sessions, &phases, &parent, &HashMap::new()).is_empty());
        let statuses = HashMap::from([(child.clone(), true)]);
        assert_eq!(
            navigable_members(&sessions, &phases, &parent, &statuses)[&child],
            SubagentMode::OneShot
        );
    }
}
