//! Workflow-run Conversation Definition wiring.
//!
//! Exact port of the oracle `workflowRunDefinition` composition, delegating
//! every business rule to the `dsh-client-ui-workflow-run` unit's public
//! model API. This module owns only the type-erasure glue between the central
//! engine and the unit's typed fold.

use std::any::Any;
use std::rc::Rc;

use dsh_client_ui_workflow_run::units::u156c::{
    ToolWorkflowAgentEndData, ToolWorkflowAgentStartData, ToolWorkflowRunEndData,
    ToolWorkflowRunStartData, WORKFLOW_RUN_KIND, WORKFLOW_RUN_TARGET, WorkflowRunChatData,
    WorkflowRunProjection, WorkflowState, WorkflowTurnLocation, match_workflow_event,
    project_workflow,
};
use dsh_prelude::serde_json;

use crate::definition::{
    CentralLocationFacts, CentralMatch, CentralMatchResult, CentralNodeContextSnapshot,
    CentralNodeDefinition, CentralViewNode, DefinitionError, MatchRole,
};
use crate::location::{CentralLocation, EndReasonKind};

/// Durable workflow event family folded into one keyed Chat node.
///
/// The type-erased engine state is [`WorkflowState`]; the keyed Chat payload
/// materialized in view nodes is `Rc<WorkflowRunChatData>`.
pub struct WorkflowRunDefinition;

impl WorkflowRunDefinition {
    /// Shared instance; the Definition is stateless.
    pub fn shared() -> Rc<Self> {
        Rc::new(Self)
    }
}

/// Classify the oracle `ConversationLocation` of the start event into the
/// unit's narrow turn-location union, using live Turn-end facts.
///
/// A normally closed Turn still classifies as `OpenTurn` for projection
/// purposes: background runs outlive ordinary Turn closure, so only an
/// interrupted or forked owning Turn proves abandonment — exactly the oracle
/// `turnAbandoned` rule. The projection reads only `turn_abandoned` from the
/// classification.
pub fn classify_workflow_location(
    location: CentralLocation,
    facts: &dyn CentralLocationFacts,
) -> WorkflowTurnLocation {
    let Some(turn) = location.turn_number() else {
        return WorkflowTurnLocation::OutsideTurn;
    };
    match facts.turn_end_reason(turn) {
        Some(EndReasonKind::Interrupted | EndReasonKind::Forked) => {
            WorkflowTurnLocation::AbandonedTurn
        }
        _ => WorkflowTurnLocation::OpenTurn,
    }
}

fn parse<T: serde::de::DeserializeOwned>(
    data: &dsh_prelude::serde_json::Value,
    event_type: &str,
) -> Result<T, DefinitionError> {
    serde_json::from_value(data.clone()).map_err(|error| {
        DefinitionError::Lifecycle(format!(
            "workflow-run: malformed {event_type} payload: {error}"
        ))
    })
}

fn downcast_state(state: Box<dyn Any>) -> Result<WorkflowState, DefinitionError> {
    state
        .downcast::<WorkflowState>()
        .map(|boxed| *boxed)
        .map_err(|_| {
            DefinitionError::StateTypeMismatch(
                "workflow-run: engine handed foreign state to update".to_owned(),
            )
        })
}

impl CentralNodeDefinition for WorkflowRunDefinition {
    fn kind(&self) -> &str {
        WORKFLOW_RUN_KIND
    }

    fn target(&self) -> Option<&str> {
        Some(WORKFLOW_RUN_TARGET)
    }

    fn matches(&self, event: &crate::event::CentralEvent) -> Option<CentralMatchResult> {
        let matched = match_workflow_event(&event.type_name, &event.data)?;
        Some(CentralMatchResult {
            id: matched.id,
            role: match matched.role {
                dsh_client_ui_workflow_run::units::u156c::WorkflowEventRole::Start => {
                    MatchRole::Start
                }
                dsh_client_ui_workflow_run::units::u156c::WorkflowEventRole::Update => {
                    MatchRole::Update
                }
            },
            exclusive: false,
        })
    }

    fn start(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        start_match: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        if start_match.event.type_name != "tool-workflow/run-start" {
            // Oracle: `throw new Error('workflow-run start requires tool-workflow/run-start')`.
            return Err(DefinitionError::Lifecycle(
                "workflow-run start requires tool-workflow/run-start".to_owned(),
            ));
        }
        let data: ToolWorkflowRunStartData =
            parse(&start_match.event.data, "tool-workflow/run-start")?;
        Ok(Box::new(WorkflowRunProjection::start(&data).state))
    }

    fn update(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        state: Box<dyn Any>,
        match_: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        let state = downcast_state(state)?;
        let run_id = match_
            .event
            .data
            .get("runId")
            .and_then(|id| id.as_str())
            .unwrap_or("");
        let mut projection = WorkflowRunProjection {
            run_id: run_id.to_owned(),
            state,
        };
        // The projection guards run-id mismatches internally exactly like the
        // oracle state updates: unrelated updates leave the state untouched.
        match match_.event.type_name.as_str() {
            "tool-workflow/agent-start" => {
                let data: ToolWorkflowAgentStartData =
                    parse(&match_.event.data, "tool-workflow/agent-start")?;
                projection.apply_agent_start(&data);
            }
            "tool-workflow/agent-end" => {
                let data: ToolWorkflowAgentEndData =
                    parse(&match_.event.data, "tool-workflow/agent-end")?;
                projection.apply_agent_end(&data);
            }
            "tool-workflow/run-end" => {
                let data: ToolWorkflowRunEndData =
                    parse(&match_.event.data, "tool-workflow/run-end")?;
                projection.apply_run_end(&data);
            }
            _ => {}
        }
        Ok(Box::new(projection.state))
    }

    fn build_view_node(
        &self,
        context: &CentralNodeContextSnapshot<'_>,
        state: &dyn Any,
        facts: &dyn CentralLocationFacts,
    ) -> Option<CentralViewNode> {
        // Oracle `buildViewNode`: no start event means no node.
        let start = context.start?;
        let state = state.downcast_ref::<WorkflowState>()?;
        let turn_location = classify_workflow_location(start.location, facts);
        let data: WorkflowRunChatData = project_workflow(state, turn_location);
        Some(CentralViewNode {
            key: context.key.to_owned(),
            kind: WORKFLOW_RUN_KIND.to_owned(),
            id: context.id.to_owned(),
            target: WORKFLOW_RUN_TARGET.to_owned(),
            anchor_seq: start.event.seq,
            location: start.location,
            visibility: "visible",
            data: Rc::new(data),
        })
    }
}
