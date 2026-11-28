//! Behavior tests for the u132b definition state machines.

use dsh_prelude::serde_json::json;

use super::assistant_definition::{
    TrajectoryAssistantDefinition, fallback_state, initial_state, update_chunk,
};
use super::contract::{
    AssistantRequestView, ContextMessageNode, ConversationLocation, ConversationMatch,
    ConversationMatchRole, ConversationNode, ConversationNodeContext, ConversationPublication,
    LocationBoundary, RequestStatus, RequestView, RequestViewBase, SessionEvent,
    TrajectoryContribution, UserMessageNode,
};
use super::event_stream::{assistant_stream_first_token_time, stream_chunk_from_json};
use super::message_definitions::{
    InboxIdentity, InboxSplice, InboxState, MessageNode, PendingState, TrajectoryMessageDefinition,
    apply_splice, materialize_pending,
};

fn event(seq: f64, event_type: &str, data: dsh_prelude::serde_json::Value) -> SessionEvent {
    SessionEvent::new(seq, 1_700_000_000_000.0 + seq, event_type, data)
}

fn start_match(event: SessionEvent) -> ConversationMatch {
    ConversationMatch::new(
        event,
        ConversationMatchRole::Start,
        ConversationLocation::open_step(1, 1),
    )
}

fn update_match(event: SessionEvent) -> ConversationMatch {
    ConversationMatch::new(
        event,
        ConversationMatchRole::Update,
        ConversationLocation::open_step(1, 1),
    )
}

#[test]
fn assistant_chunks_accumulate_sparse_blocks_usage_and_first_token() {
    let mut state = initial_state(1, 1, 2.0, 20.0, true);
    for (seq, chunk) in [
        (
            3.0,
            json!({"type":"block-start","index":0,"blockType":"text"}),
        ),
        (4.0, json!({"type":"text-delta","index":0,"text":"  "})),
        (5.0, json!({"type":"text-delta","index":0,"text":"answer"})),
        (
            6.0,
            json!({"type":"tool-call-delta","index":2,"id":"call-1","name":"read","argumentsDelta":"{\"x\":"}),
        ),
        (
            7.0,
            json!({"type":"tool-call-delta","index":2,"id":"call-1","argumentsDelta":"1}"}),
        ),
        (
            8.0,
            json!({"type":"usage","usage":{"inputTokens":10,"outputTokens":3,"cacheReadTokens":2}}),
        ),
    ] {
        let parsed = stream_chunk_from_json(&chunk);
        state = update_chunk(&state, &parsed, seq, 1_700_000_000_000.0 + seq);
    }

    assert_eq!(state.first_token_time, Some(1_700_000_000_004.0));
    assert_eq!(state.visible_blocks, 1);
    let blocks = super::assistant_definition::compact_blocks(&state.blocks);
    assert_eq!(blocks.len(), 2);
    assert_eq!(state.usage.as_ref().unwrap().input_tokens, 10.0);
    assert_eq!(state.usage.as_ref().unwrap().cache_read_tokens, Some(2.0));

    let definition = TrajectoryAssistantDefinition;
    let mut context = ConversationNodeContext::new(TrajectoryAssistantDefinition::KIND, "1:1");
    context.start = Some(start_match(event(
        2.0,
        "step/start",
        json!({"turn":1,"step":1}),
    )));
    context.state = Some(state);
    let node = definition.build_view_node(&context).unwrap();
    let TrajectoryContribution::Assistant {
        partial,
        request,
        node: None,
    } = node.data
    else {
        panic!("expected streaming assistant contribution");
    };
    let partial = partial.unwrap();
    assert_eq!(partial.blocks.len(), 2);
    assert_eq!(partial.timing.unwrap().step_start_time, Some(20.0));
    assert_eq!(request.unwrap().base.status, RequestStatus::Running);
}

#[test]
fn retry_resets_attempt_but_preserves_usage_token_and_error_facts() {
    let definition = TrajectoryAssistantDefinition;
    let mut state = initial_state(1, 1, 2.0, 20.0, true);
    let chunk = stream_chunk_from_json(&json!({"type":"text-delta","index":0,"text":"first"}));
    state = update_chunk(&state, &chunk, 3.0, 30.0);
    let usage = stream_chunk_from_json(
        &json!({"type":"usage","usage":{"inputTokens":10,"outputTokens":3}}),
    );
    state = update_chunk(&state, &usage, 4.0, 40.0);
    let mut context = ConversationNodeContext::new(TrajectoryAssistantDefinition::KIND, "1:1");
    context.state = Some(state);
    let retry = update_match(event(
        5.0,
        "llm/retry",
        json!({
            "turn":1,"step":1,"retry":1,"maxRetries":2,"delayMs":25,"mode":"normal",
            "failure":{"code":"TRANSPORT","message":"temporary failure"}
        }),
    ));
    let retried = definition.update(&context, &retry);
    assert!(super::assistant_definition::compact_blocks(&retried.blocks).is_empty());
    assert_eq!(retried.first_token_time, Some(30.0));
    assert_eq!(retried.usage.as_ref().unwrap().output_tokens, 3.0);
    let retry_value = retried.retry.unwrap();
    assert_eq!(retry_value.message, "temporary failure");
    assert_eq!(retry_value.code.as_deref(), Some("TRANSPORT"));
    assert_eq!(retry_value.max_retries, Some(2));
}

#[test]
fn interruption_materializes_only_visible_prefix_with_fractional_sequence() {
    let definition = TrajectoryAssistantDefinition;
    let mut state = initial_state(1, 1, 2.0, 20.0, true);
    let chunk = stream_chunk_from_json(&json!({"type":"text-delta","index":0,"text":"cut short"}));
    state = update_chunk(&state, &chunk, 3.0, 30.0);
    let boundary = LocationBoundary {
        seq: 7.0,
        time: 70.0,
    };
    let closed = ConversationLocation::closed_step(1, 1, boundary);
    let start = ConversationMatch::new(
        event(2.0, "step/start", json!({"turn":1,"step":1})),
        ConversationMatchRole::Start,
        closed,
    );
    let mut context = ConversationNodeContext::new(TrajectoryAssistantDefinition::KIND, "1:1");
    context.start = Some(start);
    context.state = Some(state);
    let view = definition.build_view_node(&context).unwrap();
    let TrajectoryContribution::Assistant { node, request, .. } = view.data else {
        panic!("expected assistant contribution");
    };
    let node = node.unwrap();
    assert_eq!(node.seq, 6.1);
    assert!(node.interrupted);
    assert_eq!(request.unwrap().base.status, RequestStatus::Error);
}

#[test]
fn compact_stream_first_token_reads_packed_runs_without_expansion() {
    let stream = json!([
        {"type":"text-chunks","time0":100.0,"index":0,"dt":[5.0,5.0],"texts":["","","first"]},
        {"type":"tool-call-chunks","time0":200.0,"index":1,"dt":[2.0],"id":"c","name":"read","args":["","{}"]},
    ]);
    assert_eq!(assistant_stream_first_token_time(&stream), Some(110.0));
    let named = json!([
        {"type":"tool-call-chunks","time0":200.0,"index":1,"dt":[],"id":"c","name":"read","args":[""]}
    ]);
    assert_eq!(assistant_stream_first_token_time(&named), Some(200.0));
}

#[test]
fn inbox_splices_materialize_only_when_claimed() {
    let first = apply_splice(
        None,
        &InboxSplice {
            start: 0.0,
            removed_count: None,
            inserted: vec![InboxIdentity { id: "m1".into() }],
            outcome: None,
        },
    );
    let second = apply_splice(
        Some(&first),
        &InboxSplice {
            start: 1.0,
            removed_count: None,
            inserted: vec![InboxIdentity { id: "m2".into() }],
            outcome: None,
        },
    );
    assert!(matches!(second.pending, PendingState::Splice { .. }));
    assert_eq!(materialize_pending(&second.pending), vec!["m1", "m2"]);
    let claimed = apply_splice(
        Some(&second),
        &InboxSplice {
            start: 0.0,
            removed_count: Some(1.0),
            inserted: vec![],
            outcome: None,
        },
    );
    assert!(claimed.current_claimed.contains("m1"));
    assert_eq!(materialize_pending(&claimed.pending), vec!["m2"]);
    let canceled = apply_splice(
        Some(&claimed),
        &InboxSplice {
            start: 0.0,
            removed_count: Some(1.0),
            inserted: vec![],
            outcome: Some("canceled".into()),
        },
    );
    assert!(matches!(canceled.pending, PendingState::Splice { .. }));
    assert!(canceled.current_claimed.contains("m1"));
}

#[test]
fn user_message_is_steering_only_when_current_claim_contains_id() {
    let mut inbox = InboxState::default();
    inbox.current_claimed.insert("m1".to_string());
    let definition = TrajectoryMessageDefinition;
    let context = ConversationNodeContext::new(TrajectoryMessageDefinition::KIND, "10");
    let make = || {
        start_match(event(
            10.0,
            "user/message",
            json!({
                "id":"m1","role":"user","content":[{"type":"text","text":"steer"}],"source":{"kind":"user"}
            }),
        ))
    };
    let node = definition.start(&context, &make(), Some(&inbox)).unwrap();
    assert!(matches!(node, MessageNode::Steering(_)));
    let node = definition.start(&context, &make(), None).unwrap();
    assert!(matches!(node, MessageNode::User(_)));
}

#[test]
fn assistant_fallback_replays_windowed_chunks_and_embedded_attempt_timing() {
    let chunk_event = event(
        3.0,
        "assistant/live-chunk",
        json!({
            "turn":1,"step":1,"chunk":{"type":"text-delta","index":0,"text":"answer"}
        }),
    );
    let attempt_event = event(
        4.0,
        "assistant/attempt",
        json!({
            "turn":1,"step":1,"stream":[{"type":"text-chunks","time0":30.0,"index":0,"dt":[],"texts":["answer"]}]
        }),
    );
    let mut context = ConversationNodeContext::new(TrajectoryAssistantDefinition::KIND, "1:1");
    context.matches = vec![update_match(chunk_event), update_match(attempt_event)];
    let state = fallback_state(&context).unwrap();
    assert_eq!(state.first_token_time, Some(1_700_000_000_003.0));
    assert!(!state.started);
}

#[test]
fn publication_matches_stream_cadence_contract() {
    let chunk_event = event(
        3.0,
        "assistant/live-chunk",
        json!({
            "turn":1,"step":1,"chunk":{"type":"usage","usage":{"inputTokens":1,"outputTokens":0}}
        }),
    );
    assert_eq!(
        TrajectoryAssistantDefinition::publication_impl(&update_match(chunk_event)),
        ConversationPublication::None
    );
}

#[test]
fn layout_keeps_step_inputs_before_their_waiting_request_cell() {
    let location = ConversationLocation::open_step(1, 1);
    let input = super::layout::TrajectoryLayoutInput {
        system_prompts: None,
        nodes: vec![
            ConversationNode::User(UserMessageNode {
                message_id: None,
                seq: 10.0,
                time: 100.0,
                content: vec![json!({"type":"text","text":"first input"})],
                source: json!({"kind":"user"}),
            }),
            ConversationNode::Context(ContextMessageNode {
                seq: 11.0,
                time: 101.0,
                content: vec![json!({"type":"text","text":"workspace context"})],
                source: json!({"kind":"plugin","plugin":"test-context"}),
                producer: super::contract::ContextProducerView {
                    role: crate::units::u132a::event_projection::ContextProducerRole::Inject,
                    label: Some("plugin".into()),
                },
                form: None,
            }),
        ],
        event_locations: Some(std::collections::HashMap::from([
            (10, location.clone()),
            (11, location),
        ])),
        partial: None,
        running_calls: Vec::new(),
        requests: Some(vec![RequestView::Assistant(AssistantRequestView {
            base: RequestViewBase {
                start_seq: 9.0,
                started_at: 99.0,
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
        })]),
        call_schemas: None,
    };
    let translator = crate::units::u132a::locales::Translator::new(
        crate::units::u132a::locales::TrajectoryLocale::En,
    );
    let turns = super::layout::derive_trajectory_layout(&input, &translator);
    let cells = &turns[0].groups[0].cells;
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[0].preview_markdown.as_deref(), Some("first input"));
    assert_eq!(
        cells[1].preview_markdown.as_deref(),
        Some("workspace context")
    );
    assert!(cells[2].request_only);
}

#[test]
fn interrupted_synthetic_assistant_does_not_publish_a_result_sequence() {
    let definition = TrajectoryAssistantDefinition;
    let mut state = initial_state(1, 1, 2.0, 20.0, true);
    let chunk = stream_chunk_from_json(&json!({"type":"text-delta","index":0,"text":"cut short"}));
    state = update_chunk(&state, &chunk, 3.0, 30.0);
    let closed = ConversationLocation::closed_step(
        1,
        1,
        LocationBoundary {
            seq: 7.0,
            time: 70.0,
        },
    );
    let mut context = ConversationNodeContext::new(TrajectoryAssistantDefinition::KIND, "1:1");
    context.start = Some(ConversationMatch::new(
        event(2.0, "step/start", json!({"turn":1,"step":1})),
        ConversationMatchRole::Start,
        closed,
    ));
    context.state = Some(state);
    let view = definition.build_view_node(&context).unwrap();
    let TrajectoryContribution::Assistant { request, .. } = view.data else {
        panic!("expected assistant contribution");
    };
    let request = request.unwrap();
    assert_eq!(request.base.status, RequestStatus::Error);
    assert_eq!(request.base.result_seq, None);
}
