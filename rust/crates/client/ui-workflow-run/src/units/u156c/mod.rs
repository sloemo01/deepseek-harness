//! Migration unit `u156c`: durable workflow-run Chat node and native GPUI panel.
//!
//! The public surface intentionally mirrors the TypeScript oracle in three
//! layers: exact dictionaries, durable event projection / disclosure logic, and
//! the native presentation entity. Conversation-assembler and slot registration
//! are owned by other migration lanes; this unit exposes narrow typed facades
//! (`WorkflowTurnLocation`, `WorkflowSessionStatuses`, and `OpenSession`) for
//! those integration points.

pub mod locales;
pub mod model;
pub mod panel;

pub use locales::{
    NAMESPACE, WorkflowRunKey, format as workflow_run_message, member_count, message, open_member,
    readable_member, readable_phase, status_count, status_count_key, status_key, status_text,
};
pub use model::{
    DisclosureFacts, DisclosureMode, DisclosureState, SessionId, SubagentAddress, SubagentMode,
    ToolWorkflowAgentEndData, ToolWorkflowAgentStartData, ToolWorkflowRunEndData,
    ToolWorkflowRunStartData, WORKFLOW_RUN_KIND, WORKFLOW_RUN_TARGET, WorkflowAgentOutcome,
    WorkflowChildSessionFacts, WorkflowEventMatch, WorkflowEventRole, WorkflowLocationFacts,
    WorkflowNodeContext, WorkflowNodeStart, WorkflowRunChatData, WorkflowRunMemberData,
    WorkflowRunPhaseData, WorkflowRunProjection, WorkflowRunStartError, WorkflowRunStatus,
    WorkflowRunViewNode, WorkflowSessionListState, WorkflowSessionStatuses, WorkflowState,
    WorkflowStopReason, WorkflowTurnLocation, advance_disclosure_state, build_view_node,
    collapse_pending, initial_disclosure_state, match_workflow_event, navigable_members,
    phase_disclosure_facts, phase_status_summary, project_workflow, run_disclosure_facts,
    status_from_outcome, status_from_stop_reason, subagent_address, turn_abandoned,
    update_agent_end, update_agent_start, workflow_phase_key,
};
pub use panel::{OpenSession, WorkflowRunPanel};
