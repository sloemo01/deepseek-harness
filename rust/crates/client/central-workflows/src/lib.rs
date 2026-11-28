//! Central workflow/subagent surface wiring for the native GPUI client.
//!
//! This crate is additive integration glue owned by the
//! `central-workflows-subagents` lane. It composes public unit APIs — it does
//! not reimplement unit internals:
//!
//! - [`registry`]: the Conversation event Definition registry, ported from
//!   the oracle `ConversationEventRegistry` semantics (duplicate rejection,
//!   identity-based idempotent disposal, registration-order entries,
//!   unmatched-event fallback).
//! - [`engine`]: the definition-driven incremental Conversation engine,
//!   ported from the oracle assembler's event-dispatch layer: exclusive
//!   claims resolved order-independently, the latest-key reuse rule,
//!   append-order validation, and start-then-updates replay.
//! - [`location`]: the Turn/Step location index, ported from the oracle
//!   `ConversationLocationIndex` scan.
//! - [`workflow`]: the workflow-run Definition, delegating every business
//!   rule to `dsh-client-ui-workflow-run`'s public model API.
//! - [`chat`]: keyed Chat-node routing and native panel construction glue.
//!
//! Deliberate scope boundaries (owned by their own lanes, consumed here as
//! narrow seams): publication cadences, Location-data publication, grouping,
//! transient settlement, window prepend, the slot-renderer visual tree,
//! subagent/team sidebar surfaces, and the jobs/schedule/deliverables
//! `buildLocationData` definitions. See the crate README in the migration
//! notes for the exact handoff contract.

pub mod chat;
pub mod definition;
pub mod deliverables;
pub mod engine;
pub mod event;
pub mod location;
pub mod registry;
pub mod workflow;

pub use chat::{
    CONVERSATION_CHAT_NODE_SLOT, KeyedChatNode, WORKFLOW_RUN_CHAT_KEY, WorkflowChatNodePlan,
    render_workflow_chat_node, route_chat_node, workflow_payload,
};
pub use definition::{
    CentralLocationFacts, CentralMatch, CentralMatchResult, CentralNodeContextSnapshot,
    CentralNodeDefinition, CentralViewNode, DefinitionError, MatchRole, conversation_context_key,
};
pub use deliverables::{
    DELIVERABLES_KIND, DELIVERABLES_TURN_KEY, DeliverablesDefinition, deliverables_turn_data,
};
pub use engine::{CentralConversationEngine, EngineError};
pub use event::CentralEvent;
pub use location::{CentralLocation, EndReasonKind, LocationIndex, TurnFacts, TurnStatus};
pub use registry::{DefinitionRegistration, DefinitionRegistry, RegistryError};
pub use workflow::{WorkflowRunDefinition, classify_workflow_location};

/// Registration handles of every central workflow/subagent Conversation
/// Definition. Dropping a handle does not dispose; call `dispose` exactly as
/// the oracle effect disposers require.
pub struct CentralWorkflowEffects {
    /// Workflow-run durable Chat node definition.
    pub workflow_run: DefinitionRegistration,
    /// Turn-scoped deliverables projection definition.
    pub deliverables: DefinitionRegistration,
}

/// Compose every central workflow/subagent Conversation event Definition
/// into one registry, mirroring the oracle plugin `apply` bodies'
/// `uiConversation.events.register` calls.
///
/// # Errors
/// Propagates duplicate-kind registration failures; composition roots install
/// each definition once.
pub fn register_central_definitions(
    registry: &DefinitionRegistry,
) -> Result<CentralWorkflowEffects, RegistryError> {
    use std::rc::Rc;
    let workflow_run =
        registry.register(Rc::new(WorkflowRunDefinition) as Rc<dyn CentralNodeDefinition>)?;
    let deliverables =
        registry.register(Rc::new(DeliverablesDefinition) as Rc<dyn CentralNodeDefinition>)?;
    Ok(CentralWorkflowEffects {
        workflow_run,
        deliverables,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_ui_workflow_run::units::u156c::{
        WorkflowAgentOutcome, WorkflowRunStatus, WorkflowStopReason,
    };
    use dsh_prelude::serde_json::json;

    fn ev(type_name: &str, seq: u64, data: dsh_prelude::serde_json::Value) -> CentralEvent {
        CentralEvent::durable(type_name, seq, seq as i64, data)
    }

    fn engine() -> CentralConversationEngine {
        let registry = DefinitionRegistry::new();
        register_central_definitions(&registry).expect("central definitions");
        CentralConversationEngine::new(registry)
    }

    fn workflow_events() -> Vec<CentralEvent> {
        vec![
            ev("turn/start", 1, json!({ "turn": 1 })),
            ev("step/start", 2, json!({ "turn": 1, "step": 1 })),
            ev(
                "tool-workflow/run-start",
                3,
                json!({ "runId": "run-1", "name": "deploy" }),
            ),
            ev(
                "tool-workflow/agent-start",
                4,
                json!({ "runId": "run-1", "seq": 1, "label": "planner", "childId": "child-1", "phase": "plan" }),
            ),
            ev(
                "tool-workflow/agent-start",
                5,
                json!({ "runId": "run-1", "seq": 2, "label": "builder", "childId": "child-2", "phase": "build" }),
            ),
            ev(
                "tool-workflow/agent-end",
                6,
                json!({ "runId": "run-1", "seq": 1, "outcome": "completed" }),
            ),
            ev(
                "tool-workflow/run-end",
                7,
                json!({ "runId": "run-1", "stopReason": "completed" }),
            ),
            ev("step/end", 8, json!({ "turn": 1, "step": 1 })),
            ev(
                "turn/end",
                9,
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ),
        ]
    }

    #[test]
    fn workflow_run_projects_completed_phases() {
        let mut engine = engine();
        engine.replace_window(workflow_events()).expect("window");
        let nodes = engine.view_nodes("chat");
        assert_eq!(nodes.len(), 1);
        let node = &nodes[0];
        assert_eq!(node.kind, "workflow-run");
        assert_eq!(node.id, "run-1");
        assert_eq!(node.anchor_seq, 3);
        assert_eq!(node.visibility, "visible");
        let data = workflow_payload(node).expect("workflow payload");
        assert_eq!(data.name, "deploy");
        assert_eq!(data.status, WorkflowRunStatus::Completed);
        assert_eq!(data.phases.len(), 2);
        let plan = &data.phases[0];
        assert_eq!(plan.phase.as_deref(), Some("plan"));
        assert_eq!(plan.members.len(), 1);
        assert_eq!(plan.members[0].status, WorkflowRunStatus::Completed);
        let build = &data.phases[1];
        assert_eq!(build.members[0].status, WorkflowRunStatus::Running);
        // A completed member outcome overrides; an unfinished member of a
        // finished run keeps running — the oracle leaves it untouched.
        assert_eq!(data.phases[0].members[0].label, "planner");
    }

    #[test]
    fn interrupted_turn_marks_unfinished_members_interrupted() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev("step/start", 2, json!({ "turn": 1, "step": 1 })),
                ev(
                    "tool-workflow/run-start",
                    3,
                    json!({ "runId": "run-1", "name": "deploy" }),
                ),
                ev(
                    "tool-workflow/agent-start",
                    4,
                    json!({ "runId": "run-1", "seq": 1, "label": "planner", "childId": "child-1" }),
                ),
            ])
            .expect("initial window");
        // Before the Turn ends, the run and member are running.
        let nodes = engine.view_nodes("chat");
        let data = workflow_payload(&nodes[0]).expect("payload");
        assert_eq!(data.status, WorkflowRunStatus::Running);
        assert_eq!(data.phases[0].members[0].status, WorkflowRunStatus::Running);
        // An interrupted owning Turn proves abandonment even though no
        // run-end ever arrives.
        engine
            .append(ev(
                "turn/end",
                5,
                json!({ "turn": 1, "reason": { "kind": "interrupted" } }),
            ))
            .expect("append");
        let nodes = engine.view_nodes("chat");
        let data = workflow_payload(&nodes[0]).expect("payload");
        assert_eq!(data.status, WorkflowRunStatus::Interrupted);
        assert_eq!(
            data.phases[0].members[0].status,
            WorkflowRunStatus::Interrupted
        );
    }

    #[test]
    fn cancelled_run_end_projects_cancelled() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev(
                    "tool-workflow/run-start",
                    1,
                    json!({ "runId": "r", "name": "n" }),
                ),
                ev(
                    "tool-workflow/run-end",
                    2,
                    json!({ "runId": "r", "stopReason": "cancelled" }),
                ),
            ])
            .expect("window");
        let nodes = engine.view_nodes("chat");
        let data = workflow_payload(&nodes[0]).expect("payload");
        assert_eq!(data.status, WorkflowRunStatus::Cancelled);
    }

    #[test]
    fn failed_agent_end_projects_member_failure() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev(
                    "tool-workflow/run-start",
                    1,
                    json!({ "runId": "r", "name": "n" }),
                ),
                ev(
                    "tool-workflow/agent-start",
                    2,
                    json!({ "runId": "r", "seq": 7, "label": "w", "childId": "c" }),
                ),
                ev(
                    "tool-workflow/agent-end",
                    3,
                    json!({ "runId": "r", "seq": 7, "outcome": "failed" }),
                ),
            ])
            .expect("window");
        let nodes = engine.view_nodes("chat");
        let data = workflow_payload(&nodes[0]).expect("payload");
        assert_eq!(data.phases[0].members[0].status, WorkflowRunStatus::Failed);
        assert_eq!(data.phases[0].members[0].seq, 7);
    }

    #[test]
    fn runs_in_parallel_are_independent_contexts() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev(
                    "tool-workflow/run-start",
                    1,
                    json!({ "runId": "a", "name": "first" }),
                ),
                ev(
                    "tool-workflow/run-start",
                    2,
                    json!({ "runId": "b", "name": "second" }),
                ),
                ev(
                    "tool-workflow/run-end",
                    3,
                    json!({ "runId": "a", "stopReason": "completed" }),
                ),
            ])
            .expect("window");
        let nodes = engine.view_nodes("chat");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].id, "a");
        assert_eq!(nodes[1].id, "b");
        let first = workflow_payload(&nodes[0]).expect("first");
        let second = workflow_payload(&nodes[1]).expect("second");
        assert_eq!(first.status, WorkflowRunStatus::Completed);
        assert_eq!(second.status, WorkflowRunStatus::Running);
    }

    #[test]
    fn unrelated_events_are_inert() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev("user/message", 2, json!({ "text": "hi" })),
                ev(
                    "turn/end",
                    3,
                    json!({ "turn": 1, "reason": { "kind": "completed" } }),
                ),
            ])
            .expect("window");
        assert!(engine.view_nodes("chat").is_empty());
        // `turn/start` starts the state-only deliverables Context; it folds
        // no further events and materializes no view node.
        assert_eq!(engine.context_count(), 1);
    }

    #[test]
    fn absent_phase_and_empty_phase_are_distinct_identities() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev(
                    "tool-workflow/run-start",
                    1,
                    json!({ "runId": "r", "name": "n" }),
                ),
                ev(
                    "tool-workflow/agent-start",
                    2,
                    json!({ "runId": "r", "seq": 1, "label": "a", "childId": "c1" }),
                ),
                ev(
                    "tool-workflow/agent-start",
                    3,
                    json!({ "runId": "r", "seq": 2, "label": "b", "childId": "c2", "phase": "" }),
                ),
            ])
            .expect("window");
        let nodes = engine.view_nodes("chat");
        let data = workflow_payload(&nodes[0]).expect("payload");
        assert_eq!(data.phases.len(), 2);
        assert_eq!(data.phases[0].key, "missing");
        assert_eq!(data.phases[0].phase, None);
        assert_eq!(data.phases[1].phase.as_deref(), Some(""));
    }

    fn append_surface_event(
        type_name: &str,
        seq: u64,
        data: dsh_prelude::serde_json::Value,
    ) -> CentralEvent {
        CentralEvent::durable(type_name, seq, seq as i64, data)
            .with_surface_op(Some("append".to_owned()))
    }

    #[test]
    fn deliverables_accumulates_successful_mutations_per_turn() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev("step/start", 2, json!({ "turn": 1, "step": 1 })),
                ev(
                    "tool/call",
                    3,
                    json!({ "turn": 1, "step": 1, "callId": "c1", "name": "write", "arguments": "{\"file_path\":\"/w/a.rs\",\"content\":\"x\"}" }),
                ),
                append_surface_event(
                    "tool/result",
                    4,
                    json!({ "turn": 1, "step": 1, "message": { "source": { "callId": "c1" }, "isError": false } }),
                ),
                ev("turn/end", 5, json!({ "turn": 1, "reason": { "kind": "completed" } })),
            ])
            .expect("window");
        let data = deliverables_turn_data(&engine, 1).expect("turn data");
        assert_eq!(data.produced.len(), 1);
        assert_eq!(data.produced[0].path, "/w/a.rs");
        assert_eq!(data.produced[0].argument_path, None);
        assert!(data.presented.is_none());
        assert!(data.changes.is_none());
    }

    #[test]
    fn deliverables_ignores_failed_and_replacement_results() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev(
                    "tool/call",
                    2,
                    json!({ "turn": 1, "callId": "c1", "name": "write", "arguments": "{\"file_path\":\"/w/a.rs\",\"content\":\"x\"}" }),
                ),
                // Failed result produces nothing.
                append_surface_event(
                    "tool/result",
                    3,
                    json!({ "turn": 1, "message": { "source": { "callId": "c1" }, "isError": true } }),
                ),
                // Replacement copies never enter the transcript projection.
                CentralEvent::durable(
                    "tool/result",
                    4,
                    4,
                    json!({ "turn": 1, "message": { "source": { "callId": "c1" }, "isError": false } }),
                )
                .with_surface_op(Some("replace".to_owned())),
            ])
            .expect("window");
        let data = deliverables_turn_data(&engine, 1).expect("turn data");
        assert!(data.produced.is_empty());
    }

    #[test]
    fn deliverables_turns_are_independent() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev(
                    "tool/call",
                    2,
                    json!({ "turn": 1, "callId": "c1", "name": "write", "arguments": "{\"file_path\":\"/w/one.rs\",\"content\":\"x\"}" }),
                ),
                append_surface_event(
                    "tool/result",
                    3,
                    json!({ "turn": 1, "message": { "source": { "callId": "c1" }, "isError": false } }),
                ),
                ev("turn/end", 4, json!({ "turn": 1, "reason": { "kind": "completed" } })),
                ev("turn/start", 5, json!({ "turn": 2 })),
                ev("turn/end", 6, json!({ "turn": 2, "reason": { "kind": "completed" } })),
            ])
            .expect("window");
        assert_eq!(
            deliverables_turn_data(&engine, 1)
                .expect("turn 1")
                .produced
                .len(),
            1
        );
        assert!(
            deliverables_turn_data(&engine, 2)
                .expect("turn 2")
                .produced
                .is_empty()
        );
        assert!(deliverables_turn_data(&engine, 3).is_none());
    }

    #[test]
    fn deliverables_presented_and_changes_attach_to_their_turn() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                ev(
                    "deliverables/presented",
                    2,
                    json!({ "turn": 1, "callId": "present-1", "files": [{ "path": "/w/out.pdf", "description": "report" }] }),
                ),
                ev(
                    "workspace/changes",
                    3,
                    json!({ "turn": 1, "files": [{ "path": "a.rs", "added": 1, "deleted": 0 }] }),
                ),
            ])
            .expect("window");
        let data = deliverables_turn_data(&engine, 1).expect("turn data");
        let presented = data.presented.expect("presented");
        assert_eq!(presented.len(), 1);
        assert_eq!(presented[0].path, "/w/out.pdf");
        assert_eq!(presented[0].seq, 2);
        assert_eq!(data.changes.expect("changes").seq, 3);
    }

    #[test]
    fn deliverables_malformed_calls_never_produce() {
        let mut engine = engine();
        engine
            .replace_window(vec![
                ev("turn/start", 1, json!({ "turn": 1 })),
                // `write` without string content is not a mutation.
                ev(
                    "tool/call",
                    2,
                    json!({ "turn": 1, "callId": "c1", "name": "write", "arguments": "{\"file_path\":\"/w/a.rs\"}" }),
                ),
                append_surface_event(
                    "tool/result",
                    3,
                    json!({ "turn": 1, "message": { "source": { "callId": "c1" }, "isError": false } }),
                ),
                // Reads are not mutations.
                ev(
                    "tool/call",
                    4,
                    json!({ "turn": 1, "callId": "c2", "name": "read", "arguments": "{\"file_path\":\"/w/b.rs\"}" }),
                ),
                append_surface_event(
                    "tool/result",
                    5,
                    json!({ "turn": 1, "message": { "source": { "callId": "c2" }, "isError": false } }),
                ),
            ])
            .expect("window");
        assert!(
            deliverables_turn_data(&engine, 1)
                .expect("turn data")
                .produced
                .is_empty()
        );
    }

    #[test]
    fn agent_outcome_variants_roundtrip() {
        // serde representations match the durable payload discriminators.
        let outcome: WorkflowAgentOutcome =
            dsh_prelude::serde_json::from_value(json!("cancelled")).expect("outcome");
        assert_eq!(outcome, WorkflowAgentOutcome::Cancelled);
        let stop: WorkflowStopReason =
            dsh_prelude::serde_json::from_value(json!("error")).expect("stop reason");
        assert_eq!(stop, WorkflowStopReason::Error);
    }
}
