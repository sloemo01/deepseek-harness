//! Behavior tests mirroring the TypeScript trajectory suite's pinned contracts.

use super::event_projection::{
    AssistantBlock, ContentBlock, ContextProducerRole, StreamChunk, context_form, context_producer,
    display_failure, is_token_delta, to_assistant_block,
};
use super::facade::*;
use super::layout::{append_trajectory_partial_layout, derive_trajectory_layout};
use super::*;
use dsh_prelude::serde_json::{Value as JsonValue, json};

fn en() -> Translator {
    Translator::new(TrajectoryLocale::En)
}

fn cell(index: u32, kind: TrajectoryCellKind) -> TrajectoryCellProps {
    TrajectoryCellProps::new(index, kind, String::new())
}

#[test]
fn record_id_prefers_record_id_then_call_then_seq_then_index() {
    let mut c = cell(7, TrajectoryCellKind::Tool);
    assert_eq!(trajectory_record_id(&c), "tool\u{0}index\u{0}7");
    c.source_seq = Some(42);
    assert_eq!(trajectory_record_id(&c), "tool\u{0}seq\u{0}42");
    c.call_id = Some("call-1".to_string());
    assert_eq!(trajectory_record_id(&c), "tool\u{0}call\u{0}call-1");
    c.record_id = Some("stable".to_string());
    assert_eq!(trajectory_record_id(&c), "stable");
}

#[test]
fn duration_formatting_uses_thousands_separators_and_dash() {
    let t = en();
    assert_eq!(format_duration_millis(None, &t), "—");
    assert_eq!(format_duration_millis(Some(f64::NAN), &t), "—");
    let formatted = format_duration_millis(Some(1234567.0), &t);
    assert!(formatted.contains("1,234,567"), "got {formatted}");
    assert_eq!(
        format_elapsed_seconds(Some(1.5), &t),
        format_duration_millis(Some(1500.0), &t)
    );
}

#[test]
fn locales_cover_all_199_keys_in_eight_languages() {
    for locale in [
        TrajectoryLocale::Zh,
        TrajectoryLocale::En,
        TrajectoryLocale::Ja,
        TrajectoryLocale::Es,
        TrajectoryLocale::Fr,
        TrajectoryLocale::De,
        TrajectoryLocale::Ru,
        TrajectoryLocale::Pt,
    ] {
        assert_eq!(locale.table().len(), 199, "{locale:?}");
    }
    let zh = Translator::new(TrajectoryLocale::Zh);
    assert_eq!(zh.t("group.step", &[("step", "2")]), "第 2 步");
    let en = en();
    assert!(
        en.t("layout.toolAdded", &[("name", "bash")])
            .contains("bash")
    );
}

#[test]
fn preview_strips_markup_and_bounds_output() {
    assert_eq!(
        trajectory_preview_text("**bold** _text_\n\nsecond"),
        "bold text second"
    );
    assert_eq!(trajectory_preview_text("# Heading\n`code`"), "Heading code");
    let long = "word ".repeat(300);
    let preview = trajectory_preview_text(&long);
    assert!(preview.ends_with('…'));
    assert!(preview.chars().count() <= 512 + 1);
    // Images keep alt text, links keep labels, html stays literal.
    assert_eq!(
        extract_markdown_plain_text("![alt text](img.png)", MarkdownPlainTextMode::All),
        "alt text"
    );
    assert_eq!(
        extract_markdown_plain_text("[label](https://x)", MarkdownPlainTextMode::All),
        "label"
    );
}

#[test]
fn code_program_requires_run_code_and_proves_language() {
    let mut c = cell(1, TrajectoryCellKind::Tool);
    c.tool_name = Some("run_code".to_string());
    c.input_detail = Some(r#"{"code":"print(1)","description":"adds one"}"#.to_string());
    c.schema_detail = Some(r#"{"description":"Execute a program in `python`","parameters":{"properties":{"code":{"description":"The Python code"}}}}"#.to_string());
    let program = code_program(&c).expect("program");
    assert_eq!(program.source, "print(1)");
    assert_eq!(program.description, "adds one");
    assert_eq!(program.language, Some(ProgramLanguage::Python));
    // Conflicting hints leave the language unproven.
    c.schema_detail = Some(r#"{"description":"Execute a program in `python`","parameters":{"properties":{"code":{"description":"The TypeScript code"}}}}"#.to_string());
    assert_eq!(code_program(&c).expect("program").language, None);
    // A non-program tool yields nothing.
    c.tool_name = Some("bash".to_string());
    assert!(code_program(&c).is_none());
}

#[test]
fn virtual_rows_attach_separators_to_the_next_content_row() {
    let records = vec![
        VirtualizableTrajectoryRecord {
            cell: {
                let mut c = cell(1, TrajectoryCellKind::Message);
                c.request_only = true;
                c
            },
            collapsed_summary_kind: None,
        },
        VirtualizableTrajectoryRecord {
            cell: cell(2, TrajectoryCellKind::User),
            collapsed_summary_kind: None,
        },
    ];
    let rows = group_trajectory_virtual_rows(records);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entries.len(), 2);
    assert!((rows[0].height - 30.0).abs() < 1e-9);
    // A terminal separator becomes its own 9px row.
    let trailing = vec![
        VirtualizableTrajectoryRecord {
            cell: cell(1, TrajectoryCellKind::User),
            collapsed_summary_kind: None,
        },
        VirtualizableTrajectoryRecord {
            cell: {
                let mut c = cell(2, TrajectoryCellKind::Message);
                c.request_only = true;
                c
            },
            collapsed_summary_kind: None,
        },
    ];
    let rows = group_trajectory_virtual_rows(trailing);
    assert_eq!(rows.len(), 2);
    assert!((rows[1].height - 9.0).abs() < 1e-9);
}

#[test]
fn search_index_matches_all_terms_case_insensitively() {
    let mut index = TrajectorySearchIndex::default();
    let mut user = cell(1, TrajectoryCellKind::User);
    user.text = "hello world".to_string();
    let turns = vec![TrajectoryTurnModel {
        turn: Some(1),
        groups: vec![TrajectoryGroupModel {
            title: "Message".to_string(),
            description: None,
            cells: vec![user],
        }],
    }];
    assert!(index.update(&[turns.clone()]));
    // Same layout value: no re-index.
    assert!(!index.update(&[turns.clone()]));
    let found = index.search("HELLO").expect("terms");
    assert_eq!(found.len(), 1);
    assert!(index.search("world hello").is_some());
    assert!(index.search("").is_none());
    assert!(index.search("missing").expect("terms").is_empty());
}

#[test]
fn timeline_sequence_gives_equal_slots_in_ledger_order() {
    let mut a = cell(1, TrajectoryCellKind::User);
    a.text = "a".to_string();
    let mut b = cell(2, TrajectoryCellKind::Tool);
    b.text = "b".to_string();
    let turns = vec![TrajectoryTurnModel {
        turn: Some(1),
        groups: vec![TrajectoryGroupModel {
            title: "Message".to_string(),
            description: None,
            cells: vec![a, b],
        }],
    }];
    let model =
        derive_trajectory_timeline(&turns, TrajectoryTimelineMode::Sequence).expect("model");
    assert_eq!(model.spans.len(), 2);
    assert!((model.spans[0].start - 0.0).abs() < 1e-9);
    assert!((model.spans[1].start - 1.0).abs() < 1e-9);
    assert_eq!(model.spans[1].lane, 2);
    assert_eq!(model.turn_boundaries.len(), 1);
    let focus = trajectory_timeline_focus_indexes(
        &turns,
        &TrajectoryTimeRange {
            start: 0.5,
            end: 1.5,
        },
        TrajectoryTimelineMode::Sequence,
    );
    assert!(focus.contains(&1) && focus.contains(&2));
}

#[test]
fn timeline_time_projection_compresses_idle() {
    let mut a = cell(1, TrajectoryCellKind::Message);
    a.started_at = Some(1000.0);
    a.time_seconds = Some(1.0);
    let mut b = cell(2, TrajectoryCellKind::Message);
    b.started_at = Some(10000.0);
    b.time_seconds = Some(1.0);
    let turns = vec![TrajectoryTurnModel {
        turn: Some(1),
        groups: vec![TrajectoryGroupModel {
            title: "Message".to_string(),
            description: None,
            cells: vec![a, b],
        }],
    }];
    let compressed =
        derive_trajectory_timeline(&turns, TrajectoryTimelineMode::Duration).expect("model");
    // The 7-second idle gap is removed in the compressed projection.
    assert!((compressed.spans[1].start - compressed.spans[0].end).abs() < 1.0 + 1e-9);
    let actual = derive_trajectory_timeline(&turns, TrajectoryTimelineMode::Actual).expect("model");
    assert!((actual.spans[1].start - 10000.0).abs() < 1e-9);
}

#[test]
fn event_projection_classifies_blocks_and_sanitizes_auth() {
    let block = to_assistant_block(&ContentBlock::ToolCall {
        id: json!("c1"),
        name: "bash".to_string(),
        arguments: "{}".to_string(),
    });
    assert!(matches!(block, AssistantBlock::ToolCall { .. }));
    let failure = display_failure(&json!({ "code": "AUTH", "message": "sk-secret" }));
    assert_eq!(failure.message, "");
    let failure = display_failure(&json!({ "code": "E1", "message": "boom" }));
    assert_eq!(failure.message, "boom");
    assert!(is_token_delta(&StreamChunk::TextDelta {
        text: "x".to_string()
    }));
    assert!(!is_token_delta(&StreamChunk::TextDelta {
        text: String::new()
    }));
    assert!(is_token_delta(&StreamChunk::ToolCallDelta {
        arguments_delta: String::new(),
        name: Some("bash".to_string()),
    }));
    assert_eq!(
        context_form(&json!({ "form": "snapshot" })).as_deref(),
        Some("snapshot")
    );
    assert_eq!(context_form(&json!({ "form": "unknown-form" })), None);
    let producer = context_producer(&json!({ "kind": "skill-invocation", "name": "review" }));
    assert_eq!(producer.role, ContextProducerRole::Inject);
    assert_eq!(producer.label.as_deref(), Some("review"));
}

fn assistant_node(turn: u32, step: u32, seq: u64, text: &str) -> ConversationNode {
    ConversationNode::Assistant(AssistantMessageNode {
        seq,
        time: 2000.0,
        turn,
        step,
        blocks: vec![AssistantBlock::Text {
            text: text.to_string(),
        }],
        usage: None,
        timing: None,
        interrupted: false,
    })
}

fn user_node(seq: u64, text: &str) -> ConversationNode {
    ConversationNode::Input(InputNode {
        seq,
        time: 1000.0,
        kind: InputNodeKind::User,
        content: vec![json!({ "type": "text", "text": text })],
        source: None,
    })
}

fn empty_input(nodes: Vec<ConversationNode>) -> TrajectoryLayoutInput {
    TrajectoryLayoutInput {
        system_prompts: Vec::new(),
        nodes,
        event_locations: std::collections::HashMap::new(),
        partial: None,
        running_calls: Vec::new(),
        requests: Vec::new(),
        call_schemas: std::collections::HashMap::new(),
    }
}

#[test]
fn fold_places_user_input_in_the_following_assistants_turn() {
    let input = empty_input(vec![
        user_node(1, "hello"),
        assistant_node(1, 1, 2, "hi there"),
    ]);
    let turns = derive_trajectory_layout(&input, &en());
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].turn, Some(1));
    let user_cell = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::User)
        .expect("user cell");
    assert!(user_cell.opens_turn);
    assert_eq!(user_cell.preview_markdown.as_deref(), Some("hello"));
    let message_cell = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::Message)
        .expect("message cell");
    assert_eq!(message_cell.preview_markdown.as_deref(), Some("hi there"));
}

#[test]
fn fold_tool_results_pair_with_calls_inside_assistant_steps() {
    let assistant = ConversationNode::Assistant(AssistantMessageNode {
        seq: 2,
        time: 3000.0,
        turn: 1,
        step: 1,
        blocks: vec![AssistantBlock::ToolCall {
            call_id: "c1".to_string(),
            name: "bash".to_string(),
            args_raw: "{\"command\":\"ls\"}".to_string(),
        }],
        usage: Some(json!({ "inputTokens": 10, "outputTokens": 5 })),
        timing: None,
        interrupted: false,
    });
    let result = ConversationNode::ToolResult(ToolResultNode {
        seq: 3,
        call_id: "c1".to_string(),
        call: Some(ToolCallRef {
            name: "bash".to_string(),
            args_raw: "{\"command\":\"ls\"}".to_string(),
        }),
        content: vec![json!({ "type": "text", "text": "file.txt" })],
        call_time: Some(2500.0),
        time: 2800.0,
        is_error: false,
        error: None,
        sub_calls: Vec::new(),
    });
    let input = empty_input(vec![assistant, result]);
    let turns = derive_trajectory_layout(&input, &en());
    let tool_cell = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::Tool)
        .expect("tool cell");
    assert_eq!(tool_cell.tool_name.as_deref(), Some("bash"));
    assert!((tool_cell.time_seconds.unwrap() - 0.3).abs() < 1e-9);
    assert_eq!(
        tool_cell.result_preview_markdown.as_deref(),
        Some("file.txt")
    );
    let message_cell = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::Message)
        .expect("message");
    assert_eq!(message_cell.input, Some(10.0));
    assert_eq!(message_cell.output, Some(5.0));
}

#[test]
fn append_partial_offsets_indexes_and_merges_same_turn() {
    let input = empty_input(vec![
        user_node(1, "hello"),
        assistant_node(1, 1, 2, "final"),
    ]);
    let turns = derive_trajectory_layout(&input, &en());
    let last_index = turns
        .iter()
        .flat_map(|turn| &turn.groups)
        .flat_map(|group| &group.cells)
        .map(|cell| cell.index)
        .max()
        .unwrap();
    let partial = PartialAssistant {
        turn: 1,
        step: 2,
        blocks: vec![AssistantBlock::Text {
            text: "streaming".to_string(),
        }],
        timing: None,
    };
    let appended = append_trajectory_partial_layout(&turns, Some(&partial), last_index, &en());
    let streamed = appended
        .iter()
        .flat_map(|turn| &turn.groups)
        .flat_map(|group| &group.cells)
        .find(|cell| cell.preview_markdown.as_deref() == Some("streaming"))
        .expect("streamed cell");
    assert!(streamed.index > last_index);
    // Without a partial, the layout passes through unchanged.
    assert_eq!(
        append_trajectory_partial_layout(&turns, None, last_index, &en()),
        turns
    );
}

#[test]
fn spring_preference_stores_publish_only_on_change() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let store = stores::create_trajectory_duration_store();
    assert!(!store.get());
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    store.subscribe(Arc::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    store.set(false);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    store.set(true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.key(), "dsh.trajectory.duration");
}

fn text_block(text: &str) -> JsonValue {
    json!({ "type": "text", "text": text })
}

#[test]
fn fold_orphan_tool_results_fold_into_turn_one() {
    // A tool result whose call no assistant emitted is an orphan: the fold
    // seats it in turn 0 step 1, then folds turn 0 into turn 1.
    let orphan = ConversationNode::ToolResult(ToolResultNode {
        seq: 5,
        call_id: "orphan-call".to_string(),
        call: Some(ToolCallRef {
            name: "bash".to_string(),
            args_raw: "{}".to_string(),
        }),
        content: vec![text_block("done")],
        call_time: Some(1000.0),
        time: 1500.0,
        is_error: false,
        error: None,
        sub_calls: Vec::new(),
    });
    let input = empty_input(vec![orphan]);
    let turns = derive_trajectory_layout(&input, &en());
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].turn, Some(1));
    let tool = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::Tool)
        .expect("orphan tool cell");
    assert_eq!(tool.call_id.as_deref(), Some("orphan-call"));
    assert!((tool.time_seconds.unwrap() - 0.5).abs() < 1e-9);
}

#[test]
fn fold_compaction_requests_render_error_and_summary_states() {
    let mut input = empty_input(Vec::new());
    input.requests.push(RequestView {
        purpose: RequestPurpose::Compaction,
        start_seq: 10,
        started_at: 1000.0,
        completed_at: Some(2000.0),
        status: RequestStatus::Complete,
        error: None,
        usage: None,
        turn: None,
        step: 0,
        prompt: None,
        prompt_change: None,
        summary: Some(vec![text_block("compacted summary")]),
        raw_output: None,
    });
    input.requests.push(RequestView {
        purpose: RequestPurpose::Compaction,
        start_seq: 20,
        started_at: 3000.0,
        completed_at: Some(4000.0),
        status: RequestStatus::Error,
        error: Some(COMPACTION_INTERRUPTED_ERROR.to_string()),
        usage: None,
        turn: None,
        step: 0,
        prompt: None,
        prompt_change: None,
        summary: None,
        raw_output: None,
    });
    let turns = derive_trajectory_layout(&input, &en());
    assert_eq!(turns.len(), 2);
    // Standalone compactions have no turn number.
    assert!(turns.iter().all(|turn| turn.turn.is_none()));
    let complete = &turns[0].groups[0].cells[0];
    assert_eq!(complete.kind, TrajectoryCellKind::Compacted);
    assert_eq!(
        complete.preview_markdown.as_deref(),
        Some("compacted summary")
    );
    assert_eq!(complete.output_detail.as_deref(), Some("compacted summary"));
    assert!((complete.time_seconds.unwrap() - 1.0).abs() < 1e-9);
    let interrupted = &turns[1].groups[0].cells[0];
    assert!(interrupted.is_error);
    assert_eq!(
        interrupted.text,
        en().t("layout.compactionInterrupted", &[])
    );
}

#[test]
fn fold_system_prompt_entries_sort_before_everything() {
    let mut input = empty_input(vec![user_node(5, "hi"), assistant_node(1, 1, 6, "hello")]);
    input.system_prompts.push(SystemPromptNode {
        seq: 1,
        time: 100.0,
        text: "you are a helper".to_string(),
        update: false,
    });
    let turns = derive_trajectory_layout(&input, &en());
    let first = turns
        .iter()
        .flat_map(|turn| &turn.groups)
        .flat_map(|group| &group.cells)
        .min_by_key(|cell| cell.index)
        .expect("a cell");
    assert_eq!(first.kind, TrajectoryCellKind::System);
    assert_eq!(
        first.system_prompt_detail.as_deref(),
        Some("you are a helper")
    );
    assert_eq!(first.text, en().t("layout.initialSystemPrompt", &[]));
}

#[test]
fn fold_running_calls_emit_incomplete_tool_cells() {
    let mut input = empty_input(vec![user_node(1, "go"), assistant_node(1, 1, 2, "working")]);
    input.running_calls.push(RunningToolCall {
        call_id: "run-1".to_string(),
        name: "bash".to_string(),
        args_raw: "{\"command\":\"sleep\"}".to_string(),
        time: 2500.0,
        turn: 1,
        step: 1,
        phase: RunningToolCallPhase::Running,
        sub_calls: Vec::new(),
    });
    let turns = derive_trajectory_layout(&input, &en());
    let tool = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.call_id.as_deref() == Some("run-1"))
        .expect("running tool cell");
    assert_eq!(tool.kind, TrajectoryCellKind::Tool);
    assert_eq!(tool.time_seconds, None);
    assert_eq!(tool.tool_name.as_deref(), Some("bash"));
    // Preparing calls are invisible.
    let mut input = empty_input(vec![assistant_node(1, 1, 2, "working")]);
    input.running_calls.push(RunningToolCall {
        call_id: "prep-1".to_string(),
        name: "bash".to_string(),
        args_raw: String::new(),
        time: 2500.0,
        turn: 1,
        step: 1,
        phase: RunningToolCallPhase::Preparing,
        sub_calls: Vec::new(),
    });
    let turns = derive_trajectory_layout(&input, &en());
    assert!(
        turns
            .iter()
            .flat_map(|turn| &turn.groups)
            .flat_map(|group| &group.cells)
            .all(|cell| cell.call_id.as_deref() != Some("prep-1"))
    );
}

#[test]
fn fold_subtool_calls_nest_under_the_parent_tool() {
    let assistant = ConversationNode::Assistant(AssistantMessageNode {
        seq: 2,
        time: 3000.0,
        turn: 1,
        step: 1,
        blocks: vec![AssistantBlock::ToolCall {
            call_id: "parent".to_string(),
            name: "run_code".to_string(),
            args_raw: "{}".to_string(),
        }],
        usage: None,
        timing: None,
        interrupted: false,
    });
    let child_result = ToolResultNode {
        seq: 4,
        call_id: "child".to_string(),
        call: Some(ToolCallRef {
            name: "bash".to_string(),
            args_raw: "{}".to_string(),
        }),
        content: vec![text_block("child output")],
        call_time: Some(2100.0),
        time: 2400.0,
        is_error: false,
        error: None,
        sub_calls: Vec::new(),
    };
    let result = ConversationNode::ToolResult(ToolResultNode {
        seq: 3,
        call_id: "parent".to_string(),
        call: Some(ToolCallRef {
            name: "run_code".to_string(),
            args_raw: "{}".to_string(),
        }),
        content: vec![text_block("parent output")],
        call_time: Some(2000.0),
        time: 2500.0,
        is_error: false,
        error: None,
        sub_calls: vec![SubCall::Settled(Box::new(child_result))],
    });
    let input = empty_input(vec![assistant, result]);
    let turns = derive_trajectory_layout(&input, &en());
    let cells: Vec<&TrajectoryCellProps> = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .collect();
    let parent_pos = cells
        .iter()
        .position(|cell| cell.call_id.as_deref() == Some("parent"))
        .expect("parent");
    let sub_pos = cells
        .iter()
        .position(|cell| cell.kind == TrajectoryCellKind::Subtool)
        .expect("subtool");
    // The subtool renders immediately after its parent.
    assert_eq!(sub_pos, parent_pos + 1);
    let sub = cells[sub_pos];
    assert_eq!(sub.call_id.as_deref(), Some("child"));
    assert_eq!(sub.result_preview_markdown.as_deref(), Some("child output"));
    assert!((sub.time_seconds.unwrap() - 0.3).abs() < 1e-9);
}

#[test]
fn fold_group_description_spans_wall_time_and_counts_tools() {
    let assistant = ConversationNode::Assistant(AssistantMessageNode {
        seq: 2,
        time: 5000.0,
        turn: 1,
        step: 1,
        blocks: vec![
            AssistantBlock::ToolCall {
                call_id: "c1".to_string(),
                name: "bash".to_string(),
                args_raw: "{}".to_string(),
            },
            AssistantBlock::ToolCall {
                call_id: "c2".to_string(),
                name: "bash".to_string(),
                args_raw: "{}".to_string(),
            },
        ],
        usage: None,
        timing: None,
        interrupted: false,
    });
    let input = empty_input(vec![assistant]);
    let turns = derive_trajectory_layout(&input, &en());
    let step_group = turns[0]
        .groups
        .iter()
        .find(|group| group.title.contains("1"))
        .expect("step group");
    let description = step_group.description.as_deref().unwrap_or_default();
    assert!(description.contains("bash×2"), "got {description:?}");
}

#[test]
fn fold_assistant_only_activity_summarizes_tool_only_messages() {
    let assistant = ConversationNode::Assistant(AssistantMessageNode {
        seq: 2,
        time: 2000.0,
        turn: 1,
        step: 1,
        blocks: vec![AssistantBlock::ToolCall {
            call_id: "c1".to_string(),
            name: "bash".to_string(),
            args_raw: "{}".to_string(),
        }],
        usage: None,
        timing: None,
        interrupted: false,
    });
    let input = empty_input(vec![assistant]);
    let turns = derive_trajectory_layout(&input, &en());
    let message = turns[0]
        .groups
        .iter()
        .flat_map(|group| &group.cells)
        .find(|cell| cell.kind == TrajectoryCellKind::Message)
        .expect("message");
    assert_eq!(message.text, en().t("layout.toolCallOnly", &[]));
    assert_eq!(message.record_id.as_deref(), Some("assistant\u{0}1\u{0}1"));
}
