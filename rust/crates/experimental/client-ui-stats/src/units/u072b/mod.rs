//! Statistics table client logic: event folding, formatting, token usage
//! accounting, whole-session totals, and the conversation-view snapshot
//! builder. Ports `stats-fold.ts`, `stats-format.ts`, `stats-usage.ts`,
//! `stats-totals.ts`, and `stats-snapshot-builder.ts` from
//! `packages/experimental/client-ui-stats`.

pub mod aggregate;
pub mod contract;
pub mod event;
pub mod fold;
pub mod format;
pub mod snapshot;
pub mod totals;
pub mod usage;

#[cfg(test)]
mod tests {
    use super::contract::{AssistantStreamRecord, ContentBlock, StatsUsage, StepMark, StreamChunk};
    use super::event::{SessionEvent, user_message};
    use super::fold::{
        fallback_state, fold_event, is_code_mode, new_state, prompt_of, step_metrics,
        tool_span_union, trigger_sender_of,
    };
    use dsh_prelude::serde_json::json;

    fn text(text: &str) -> ContentBlock {
        ContentBlock::Text {
            text: text.to_string(),
        }
    }

    fn step_start(turn: i64, step: i64, time: f64, seq: i64) -> SessionEvent {
        SessionEvent::StepStart {
            seq,
            time,
            turn,
            step,
        }
    }

    fn tool_call(
        seq: i64,
        time: f64,
        call_id: &str,
        name: &str,
        args: dsh_prelude::serde_json::Value,
    ) -> SessionEvent {
        SessionEvent::ToolCall {
            seq,
            time,
            turn: 1,
            step: 1,
            call_id: call_id.to_string(),
            name: name.to_string(),
            arguments: args,
        }
    }

    fn tool_result(
        seq: i64,
        time: f64,
        call_id: &str,
        content: Vec<ContentBlock>,
        is_error: bool,
    ) -> SessionEvent {
        SessionEvent::ToolResult {
            seq,
            time,
            turn: 1,
            step: 1,
            message: super::contract::ToolResultMessage {
                content,
                source: super::contract::MessageSource {
                    kind: "tool".to_string(),
                    call_id: Some(call_id.to_string()),
                },
                is_error: Some(is_error),
            },
        }
    }

    #[test]
    fn step_start_initializes_boundaries() {
        let state = fold_event(None, &step_start(1, 2, 100.0, 7)).expect("state");
        assert_eq!(state.turn, 1);
        assert_eq!(state.step, 2);
        assert_eq!(state.start_seq, Some(7));
        assert_eq!(state.start_time, Some(100.0));
        assert!(!state.ended);
    }

    #[test]
    fn usage_chunks_record_usage_and_first_token() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            SessionEvent::AssistantLiveChunk {
                seq: 2,
                time: 50.0,
                turn: 1,
                step: 1,
                chunk: StreamChunk::Usage {
                    usage: StatsUsage {
                        input_tokens: Some(100.0),
                        output_tokens: Some(10.0),
                        cache_read_tokens: Some(50.0),
                        cache_write_tokens: None,
                    },
                },
            },
            SessionEvent::AssistantLiveChunk {
                seq: 3,
                time: 80.0,
                turn: 1,
                step: 1,
                chunk: StreamChunk::TextDelta {
                    index: 0,
                    text: "hello".to_string(),
                },
            },
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.first_token_time, Some(80.0));
        let usage = state.usage.clone().expect("usage");
        assert_eq!(usage.input_tokens, Some(100.0));
        let metrics = step_metrics(&state);
        assert_eq!(metrics.context, Some(150.0));
        assert_eq!(metrics.output, Some(10.0));
        assert_eq!(metrics.cache_hit, Some(50.0 / 150.0));
    }

    #[test]
    fn empty_text_deltas_do_not_start_ttft() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            SessionEvent::AssistantLiveChunk {
                seq: 2,
                time: 30.0,
                turn: 1,
                step: 1,
                chunk: StreamChunk::TextDelta {
                    index: 0,
                    text: String::new(),
                },
            },
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.first_token_time, None);
    }

    #[test]
    fn tool_pairs_measure_dispatch_span() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            tool_call(
                2,
                10.0,
                "call-1",
                "read",
                json!({"file_path": "/a/b/c.txt"}),
            ),
            tool_result(3, 40.0, "call-1", vec![text("line one\nline two")], false),
            SessionEvent::StepEnd {
                seq: 4,
                time: 90.0,
                turn: 1,
                step: 1,
            },
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.tool_pairs, 1);
        assert_eq!(state.tool_ms, 30.0);
        assert_eq!(state.tool_open, 0);
        let metrics = step_metrics(&state);
        assert_eq!(metrics.tool, Some(30.0));
        assert_eq!(metrics.tool_wall, Some(30.0));
        assert_eq!(metrics.wall, Some(90.0));
        assert!(!metrics.running);
        assert!(metrics.aborted); // ended without a settled assistant message
        assert_eq!(metrics.calls.len(), 1);
        let call = &metrics.calls[0];
        assert_eq!(call.hint.as_deref(), Some("b/c.txt"));
        assert_eq!(call.chars, Some(17.0));
        assert_eq!(call.lines, Some(2.0));
        assert_eq!(metrics.tool_output, Some(17.0));
    }

    #[test]
    fn missing_results_count_tool_missing() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            tool_result(2, 40.0, "unknown", vec![text("orphan")], false),
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.tool_missing, 1);
        assert_eq!(state.tool_pairs, 0);
    }

    #[test]
    fn errored_results_count_once() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            tool_call(2, 10.0, "call-1", "shell", json!({"command": "false"})),
            tool_result(3, 40.0, "call-1", vec![text("boom")], true),
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.tool_errors, 1);
        let metrics = step_metrics(&state);
        assert!(metrics.calls[0].error);
    }

    #[test]
    fn retries_accumulate() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            SessionEvent::LlmRetry {
                seq: 2,
                time: 5.0,
                turn: 1,
                step: 1,
            },
            SessionEvent::LlmRetry {
                seq: 3,
                time: 8.0,
                turn: 1,
                step: 1,
            },
        ];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.retries, 2);
    }

    #[test]
    fn ptc_dispatches_measure_their_own_span() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            SessionEvent::ToolPtcDispatchStart {
                seq: 2,
                time: 10.0,
                sub_call_id: "sub-1".to_string(),
            },
            SessionEvent::ToolPtcDispatch {
                seq: 3,
                time: 25.0,
                sub_call_id: "sub-1".to_string(),
                name: "read".to_string(),
                arguments: json!({"file_path": "x/y.txt"}),
                content: vec![text("data")],
                is_error: false,
            },
        ];
        let state = fold_event(None, &events[0])
            .and_then(|state| fold_event(Some(state), &events[1]))
            .and_then(|state| fold_event(Some(state), &events[2]))
            .expect("state");
        let metrics = step_metrics(&state);
        assert_eq!(metrics.calls.len(), 1);
        assert!(metrics.calls[0].inner);
        assert_eq!(metrics.calls[0].ms, Some(15.0));
    }

    #[test]
    fn assistant_stream_first_token_drives_ttft() {
        let stream = vec![AssistantStreamRecord::TextChunks {
            time0: 42.0,
            index: 0,
            dt: vec![5.0],
            texts: vec![String::new(), "hi".to_string()],
        }];
        let event = SessionEvent::AssistantAttempt {
            seq: 2,
            time: 60.0,
            turn: 1,
            step: 1,
            stream,
        };
        let state = fold_event(fold_event(None, &step_start(1, 1, 0.0, 1)), &event).expect("state");
        // First empty member at time0 is skipped; the first non-empty fragment lands at time0 + dt.
        assert_eq!(state.first_token_time, Some(47.0));
        let metrics = step_metrics(&state);
        assert_eq!(metrics.ttft, Some(47.0));
    }

    #[test]
    fn code_mode_names_are_case_insensitive() {
        assert!(is_code_mode(Some("run_code")));
        assert!(is_code_mode(Some("RunCode")));
        assert!(is_code_mode(Some("runcode")));
        assert!(!is_code_mode(Some("shell")));
        assert!(!is_code_mode(None));
    }

    #[test]
    fn edit_deltas_count_lines() {
        let events = vec![
            step_start(1, 1, 0.0, 1),
            tool_call(
                2,
                10.0,
                "call-1",
                "edit",
                json!({"file_path": "a.txt", "old_string": "one\ntwo", "new_string": "one\nthree\nfour"}),
            ),
        ];
        let state = fallback_state(&events).expect("state");
        let metrics = step_metrics(&state);
        assert_eq!(metrics.calls[0].added, Some(2.0));
        assert_eq!(metrics.calls[0].removed, Some(1.0));
    }

    #[test]
    fn tool_span_union_merges_overlaps() {
        let call = |start: f64, end: f64| super::contract::StatsCall {
            call_id: "c".to_string(),
            seq: 0,
            name: None,
            hint: None,
            chars: None,
            lines: None,
            error: false,
            added: None,
            removed: None,
            before: None,
            after: None,
            args: None,
            inner: false,
            text: None,
            truncated: false,
            ms: None,
            started_at: Some(start),
            ended_at: Some(end),
        };
        assert_eq!(
            tool_span_union(&[call(0.0, 10.0), call(5.0, 20.0)]),
            Some(20.0)
        );
        assert_eq!(
            tool_span_union(&[call(0.0, 10.0), call(15.0, 20.0)]),
            Some(15.0)
        );
        assert_eq!(tool_span_union(&[]), None);
    }

    #[test]
    fn prompt_text_clips_to_one_line() {
        let message = user_message(vec![text("  hello\n   world  ")], "user");
        let (prompt_text, images) = prompt_of(&message);
        assert_eq!(prompt_text.as_deref(), Some("hello world"));
        assert!(images.is_empty());
    }

    #[test]
    fn trigger_senders_parse_team_and_agent_frames() {
        let team = user_message(
            vec![text("Team message from Researcher: done")],
            "team-message",
        );
        assert_eq!(trigger_sender_of(&team).as_deref(), Some("Researcher"));
        let agent = user_message(
            vec![text("Agent helper-1 sent a message: hi")],
            "agent-message",
        );
        assert_eq!(trigger_sender_of(&agent).as_deref(), Some("helper-1"));
        let opaque = user_message(
            vec![text(
                "Agent 123e4567-e89b-42d3-a456-426614174000 sent a message: hi",
            )],
            "agent-message",
        );
        assert_eq!(trigger_sender_of(&opaque), None);
        let human = user_message(vec![text("hello")], "user");
        assert_eq!(trigger_sender_of(&human), None);
    }

    #[test]
    fn events_before_start_still_fold() {
        // A window that opens mid-step has no step/start; the state still exists.
        let events = vec![tool_call(1, 10.0, "c", "shell", json!({"command": "ls"}))];
        let state = fallback_state(&events).expect("state");
        assert_eq!(state.start_time, None);
        let metrics = step_metrics(&state);
        assert_eq!(metrics.ttft, None);
        assert_eq!(metrics.tools.len(), 1);
    }

    #[test]
    fn new_state_marks_marker_rows() {
        let state = new_state(1, 0, Some(StepMark::Prompt));
        assert_eq!(state.mark, Some(StepMark::Prompt));
        assert!(!state.ended);
    }
}
