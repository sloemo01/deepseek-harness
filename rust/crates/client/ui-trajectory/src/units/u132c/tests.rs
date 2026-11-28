//! Additional behavior tests for u132c.

use std::collections::HashMap;

use dsh_prelude::serde_json::json;
use dsh_util_values::units::u079c::PartialArguments;

use crate::units::u132b::contract::{
    ConversationLocation, ConversationMatch, ConversationMatchRole, ConversationNodeContext,
    LocationBoundary, RequestStatus, RunningToolCall, SessionEvent, ToolCallBlock, ToolCallPhase,
    TrajectoryContribution,
};

use super::tool_definition::{
    TrajectoryToolDefinition, accepts_edge, fallback_state, root_call, update_dispatch,
};

fn event(seq: f64, event_type: &str, data: dsh_prelude::serde_json::Value) -> SessionEvent {
    SessionEvent::new(seq, 1_700_000_000_000.0 + seq, event_type, data)
}

fn update_match(event: SessionEvent, location: ConversationLocation) -> ConversationMatch {
    ConversationMatch::new(event, ConversationMatchRole::Update, location)
}

fn running(id: &str, name: &str, time: f64) -> RunningToolCall {
    RunningToolCall {
        call_id: id.into(),
        parent_call_id: None,
        name: name.into(),
        turn: 1,
        step: 1,
        time,
        args_raw: "{}".into(),
        args: PartialArguments::empty(),
        phase: ToolCallPhase::Start,
        sub_calls: Vec::new(),
    }
}

#[test]
fn ptc_edges_reject_cycles_and_duplicate_descendants() {
    let mut state = super::tool_definition::ToolState {
        root_id: "root".into(),
        calls: HashMap::new(),
        children: HashMap::new(),
        parents: HashMap::new(),
    };
    state.children.insert("root".into(), vec!["child".into()]);
    state.parents.insert("child".into(), "root".into());
    assert!(accepts_edge(&state, "child", "grand"));
    assert!(!accepts_edge(&state, "child", "root"));
    assert!(accepts_edge(&state, "grand", "root"));
    state.parents.insert("grand".into(), "other".into());
    assert!(!accepts_edge(&state, "root", "grand"));
}

#[test]
fn ptc_dispatch_accumulates_children_and_ignores_duplicate_starts() {
    let start = ConversationMatch::new(
        event(
            2.0,
            "tool/call",
            json!({
                "callId":"root","name":"task","arguments":"{}","turn":1,"step":1
            }),
        ),
        ConversationMatchRole::Start,
        ConversationLocation::open_step(1, 1),
    );
    let call = root_call(&start).unwrap();
    let mut state = super::tool_definition::ToolState {
        root_id: "root".into(),
        calls: HashMap::from([("root".to_string(), ToolCallBlock::Running(call))]),
        children: HashMap::new(),
        parents: HashMap::new(),
    };
    let location = ConversationLocation::open_step(1, 1);
    for (seq, data) in [
        (
            3.0,
            json!({"rootCallId":"root","parentCallId":"root","subCallId":"child","name":"read","arguments":{"path":"a"}}),
        ),
        (
            4.0,
            json!({"rootCallId":"root","parentCallId":"root","subCallId":"child","name":"read","arguments":{"path":"duplicate"}}),
        ),
    ] {
        state = update_dispatch(
            &state,
            &update_match(
                event(seq, "tool/ptc-dispatch-start", data),
                location.clone(),
            ),
        );
    }
    let Some(ToolCallBlock::Running(child)) = state.calls.get("child") else {
        panic!("expected running child");
    };
    assert_eq!(child.name, "read");
    assert_eq!(child.phase, ToolCallPhase::Start);
    assert_eq!(child.time, 1_700_000_000_003.0);
    assert_eq!(
        state.children.get("root").unwrap(),
        &vec!["child".to_string()]
    );
    assert_eq!(state.parents.get("child").unwrap(), "root");
}

#[test]
fn interrupted_projections_use_reserved_fractional_sequences_and_coded_errors() {
    let mut state = super::tool_definition::ToolState {
        root_id: "root".into(),
        calls: HashMap::new(),
        children: HashMap::from([("root".to_string(), vec!["child".to_string()])]),
        parents: HashMap::from([("child".to_string(), "root".to_string())]),
    };
    let mut child = running("child", "read", 3.0);
    child.parent_call_id = Some("root".into());
    state.calls.insert(
        "root".into(),
        ToolCallBlock::Running(running("root", "task", 2.0)),
    );
    state
        .calls
        .insert("child".into(), ToolCallBlock::Running(child));

    let definition = TrajectoryToolDefinition;
    let mut context = ConversationNodeContext::new(TrajectoryToolDefinition::KIND, "root");
    context.state = Some(state);
    context.start = Some(ConversationMatch::new(
        event(2.0, "tool/call", json!({"callId":"root"})),
        ConversationMatchRole::Start,
        ConversationLocation::closed_step(
            1,
            1,
            LocationBoundary {
                seq: 10.0,
                time: 100.0,
            },
        ),
    ));
    let node = definition.build_view_node(&context).unwrap();
    let TrajectoryContribution::Tool { root } = node.data else {
        panic!("expected tool contribution");
    };
    let ToolCallBlock::Settled(result) = root else {
        panic!("interruption must settle root");
    };
    assert_eq!(result.seq, 9.2);
    assert!(result.is_error);
    assert_eq!(result.error.as_ref().unwrap().code, "interrupted");
    let ToolCallBlock::Settled(child) = &result.sub_calls[0] else {
        panic!("interruption must settle child");
    };
    assert_eq!(child.seq, 9.2);
}

#[test]
fn settled_root_result_preserves_error_details_meta_and_call_facts() {
    let definition = TrajectoryToolDefinition;
    let mut context = ConversationNodeContext::new(TrajectoryToolDefinition::KIND, "c1");
    context.state = Some(super::tool_definition::ToolState {
        root_id: "c1".into(),
        calls: HashMap::from([(
            "c1".into(),
            ToolCallBlock::Running(running("c1", "write", 2.0)),
        )]),
        children: HashMap::new(),
        parents: HashMap::new(),
    });
    let result = update_match(
        event(
            4.0,
            "tool/result",
            json!({
                "message":{
                  "source":{"kind":"tool","callId":"c1"},
                  "content":[{"type":"text","text":"failed"}],
                  "isError":true
                },
                "error":{"code":"DENIED","name":"Denied","reason":"blocked"},
                "meta":{"render":"file"}
            }),
        ),
        ConversationLocation::open_step(1, 1),
    );
    let state = definition.update(&context, &result);
    let Some(ToolCallBlock::Settled(root)) = state.calls.get("c1") else {
        panic!("expected settled root");
    };
    assert_eq!(root.meta, Some(json!({"render":"file"})));
    assert!(root.is_error);
    assert_eq!(root.error.as_ref().unwrap().name, "Denied");
    assert_eq!(
        root.error.as_ref().unwrap().reason.as_deref(),
        Some("blocked")
    );
    assert_eq!(root.call.as_ref().unwrap().name, "write");
    assert_eq!(root.call_time, Some(2.0));
}

#[test]
fn child_result_without_start_preserves_null_time_and_running_parent() {
    let mut state = super::tool_definition::ToolState {
        root_id: "root".into(),
        calls: HashMap::from([(
            "root".into(),
            ToolCallBlock::Running(running("root", "task", 2.0)),
        )]),
        children: HashMap::new(),
        parents: HashMap::new(),
    };
    state = update_dispatch(
        &state,
        &update_match(
            event(
                4.0,
                "tool/ptc-dispatch",
                json!({
                    "rootCallId":"root","parentCallId":"root","subCallId":"child",
                    "name":"read","arguments":{"path":"a"},"content":[]
                }),
            ),
            ConversationLocation::open_step(1, 1),
        ),
    );
    let Some(ToolCallBlock::Settled(child)) = state.calls.get("child") else {
        panic!("expected settled child");
    };
    assert_eq!(child.call_time, None);
    assert!(child.sub_calls.is_empty());
    assert!(matches!(
        state.calls.get("root"),
        Some(ToolCallBlock::Running(_))
    ));
}

#[test]
fn fallback_matches_are_processed_in_event_order() {
    let mut context = ConversationNodeContext::new(TrajectoryToolDefinition::KIND, "root");
    context.matches = vec![
        update_match(
            event(
                3.0,
                "tool/ptc-dispatch",
                json!({"rootCallId":"root","parentCallId":"root","subCallId":"child","name":"read","arguments":{}}),
            ),
            ConversationLocation::open_step(1, 1),
        ),
        update_match(
            event(
                4.0,
                "tool/result",
                json!({"message":{"source":{"kind":"tool","callId":"root"},"content":[]}}),
            ),
            ConversationLocation::open_step(1, 1),
        ),
    ];
    let state = fallback_state(&context).unwrap();
    assert!(matches!(
        state.calls.get("root"),
        Some(ToolCallBlock::Settled(_))
    ));
    assert_eq!(state.children.get("root").unwrap().len(), 1);
}

#[test]
fn builder_reports_running_requests_as_snapshot_requests() {
    let mut builder = super::snapshot_builder::TrajectorySnapshotBuilder::new();
    let snapshot = builder.apply(&[
        crate::units::u132b::contract::TrajectoryConversationViewNode {
            key: "1:1".into(),
            kind: "test".into(),
            id: "1:1".into(),
            target: "trajectory".into(),
            anchor_seq: 2.0,
            location: ConversationLocation::open_step(1, 1),
            data: crate::units::u132b::contract::TrajectoryContribution::Assistant {
                node: None,
                partial: Some(crate::units::u132b::contract::TrajectoryPartialAssistant {
                    turn: 1,
                    step: 1,
                    blocks: Vec::new(),
                    timing: None,
                }),
                request: Some(crate::units::u132b::contract::AssistantRequestView {
                    base: crate::units::u132b::contract::RequestViewBase {
                        start_seq: 2.0,
                        started_at: 20.0,
                        completed_at: None,
                        status: RequestStatus::Running,
                        error: None,
                        error_code: None,
                        provider_metadata: None,
                        request_config: None,
                        usage: None,
                        result_seq: None,
                    },
                    turn: 1,
                    step: 1,
                    prompt: None,
                    prompt_change: None,
                    retry: None,
                    max_retries: None,
                    retry_delay_ms: None,
                }),
            },
        },
    ]);
    assert_eq!(snapshot.requests.len(), 1);
    assert_eq!(snapshot.requests[0].base().status, RequestStatus::Running);
}
