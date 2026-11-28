//! Focused behavioral checks for the conversation-node state machines.

use dsh_prelude::serde_json::json;

use super::events::{ConversationLocation, ConversationMatch, ConversationMatchRole};
use super::*;

fn conversation_match(event: ConversationEvent) -> ConversationMatch {
    ConversationMatch {
        role: ConversationMatchRole::Update,
        event,
        location: ConversationLocation::Unresolved,
    }
}

#[test]
fn assistant_whitespace_stays_hidden_but_still_records_first_token() {
    let state = assistant::initial_state(1, 1);
    let whitespace = StreamChunk::TextDelta {
        index: 0,
        text: "  ".into(),
    };
    let state = assistant::update_chunk(&state, &whitespace, 10.0, 100.0);
    assert_eq!(state.visible_blocks, 0);
    assert_eq!(state.first_visible_seq, None);
    assert_eq!(state.first_token_time, Some(100.0));

    let visible = StreamChunk::TextDelta {
        index: 0,
        text: "answer".into(),
    };
    let state = assistant::update_chunk(&state, &visible, 11.0, 101.0);
    assert_eq!(state.visible_blocks, 1);
    assert_eq!(state.first_visible_seq, Some(11.0));
    assert_eq!(assistant::compact_blocks(&state.blocks).len(), 1);
}

#[test]
fn assistant_sparse_indexes_compact_like_javascript_holes() {
    let state = assistant::initial_state(1, 1);
    let chunk = StreamChunk::TextDelta {
        index: 2,
        text: "x".into(),
    };
    let state = assistant::update_chunk(&state, &chunk, 3.0, 30.0);
    assert_eq!(state.blocks.len(), 3);
    assert!(state.blocks[0].is_none());
    assert_eq!(assistant::compact_blocks(&state.blocks).len(), 1);
}

#[test]
fn assistant_retry_clears_blocks_but_preserves_first_token_time() {
    let state = assistant::initial_state(1, 1);
    let chunk = StreamChunk::TextDelta {
        index: 0,
        text: "x".into(),
    };
    let state = assistant::update_chunk(&state, &chunk, 3.0, 30.0);
    let reset = assistant::reset_for_retry(&state);
    assert!(reset.blocks.is_empty());
    assert_eq!(reset.visible_blocks, 0);
    assert_eq!(reset.first_token_time, Some(30.0));
}

#[test]
fn tool_named_delta_opens_preparing_root_and_unnamed_prefix_is_ignored() {
    let state = ToolState::default();
    let unnamed = ConversationEvent::new(
        "assistant/live-chunk",
        1.0,
        10.0,
        json!({
            "turn": 1,
            "step": 1,
            "chunk": {"type":"tool-call-delta","index":0,"id":"c1","argumentsDelta":"{\"a\":"}
        }),
    );
    let state = tool::apply_delta(&state, &conversation_match(unnamed));
    assert!(state.root.is_none());

    let named = ConversationEvent::new(
        "assistant/live-chunk",
        2.0,
        20.0,
        json!({
            "turn": 1,
            "step": 1,
            "chunk": {"type":"tool-call-delta","index":0,"id":"c1","name":"read","argumentsDelta":"{\"path\":\"src"}
        }),
    );
    let state = tool::apply_delta(&state, &conversation_match(named));
    let Some(ToolCallBlock::Preparing(call)) = state.root.as_ref() else {
        panic!("named delta must open a preparing root")
    };
    assert_eq!(call.head.call_id, "c1");
    assert_eq!(call.head.name, "read");
    assert_eq!(call.head.turn, 1);
}

#[test]
fn tool_edge_validation_rejects_existing_cycles_and_deep_overflow() {
    let mut state = ToolState::default();
    state.parents.insert("child".into(), "parent".into());
    assert!(!tool::accepts_edge(&state, "parent", "child"));

    state.parents.clear();
    state.parents.insert("parent".into(), "grandparent".into());
    state.children.insert(
        "child".into(),
        vec![ToolCallBlock::Start(tool::StartedToolCall {
            head: tool::ToolCallHead {
                call_id: "nested".into(),
                parent_call_id: Some("child".into()),
                name: "nested".into(),
                turn: 0,
                step: 0,
                time: 0.0,
                sub_calls: vec![],
                args: dsh_util_values::units::u079c::PartialArguments::empty(),
            },
            args_raw: "{}".into(),
        })],
    );
    assert!(tool::accepts_edge(&state, "parent", "child"));
    assert!(!tool::accepts_edge(&state, "parent", "parent"));
}

#[test]
fn turn_process_counts_tools_separately_from_subagents() {
    let mut state = turn_process::initial_turn_process_state(1);
    let call = ConversationEvent::new(
        "tool/call",
        5.0,
        50.0,
        json!({"turn":1,"step":1,"callId":"c1","name":"read","arguments":"{}"}),
    );
    state = turn_process::update_process_state(&state, &call);
    let subagent = ConversationEvent::new(
        "tool/call",
        6.0,
        60.0,
        json!({"turn":1,"step":1,"callId":"c2","name":"subagent_explore","arguments":"{}"}),
    );
    state = turn_process::update_process_state(&state, &subagent);
    assert_eq!(state.tool_call_count, 1);
    assert_eq!(state.subagent_count, 1);
    assert_eq!(state.other_start_seq, Some(5.0));
    assert_eq!(state.control_anchor_seq, Some(5.0));
}

#[test]
fn turn_process_visibility_matches_stream_and_final_content_rules() {
    assert!(!turn_process::visible_chunk(&StreamChunk::TextDelta {
        index: 0,
        text: " \n".into(),
    }));
    assert!(turn_process::visible_chunk(&StreamChunk::BlockStart {
        index: 0,
        block_type: "image".into(),
    }));
    assert!(!turn_process::visible_chunk(&StreamChunk::BlockStart {
        index: 0,
        block_type: "tool-call".into(),
    }));
}
