//! Behavior tests for the platform-neutral TrajectoryTable contract.

use std::collections::BTreeSet;

use dsh_prelude::serde_json::json;

use crate::units::u132a::{
    AssistantMetricDetail, CollapsedSummaryKind, TrajectoryCellKind, TrajectoryCellProps,
    TrajectoryGroupModel, TrajectoryLocale, TrajectoryTurnModel, Translator, trajectory_record_id,
};

use super::model::*;

fn cell(index: u32, kind: TrajectoryCellKind, text: &str) -> TrajectoryCellProps {
    TrajectoryCellProps::new(index, kind, text.to_string())
}

fn turns() -> Vec<TrajectoryTurnModel> {
    vec![
        TrajectoryTurnModel {
            turn: None,
            groups: vec![TrajectoryGroupModel {
                title: "Compaction 1".into(),
                description: None,
                cells: vec![cell(1, TrajectoryCellKind::System, "System")],
            }],
        },
        TrajectoryTurnModel {
            turn: Some(1),
            groups: vec![
                TrajectoryGroupModel {
                    title: "Step 1".into(),
                    description: None,
                    cells: vec![
                        cell(2, TrajectoryCellKind::User, "Question"),
                        cell(3, TrajectoryCellKind::Message, "Answer"),
                    ],
                },
                TrajectoryGroupModel {
                    title: "Step 2".into(),
                    description: None,
                    cells: vec![cell(4, TrajectoryCellKind::Tool, "bash · {}")],
                },
            ],
        },
    ]
}

fn en() -> Translator {
    Translator::new(TrajectoryLocale::En)
}

#[test]
fn flattening_marks_first_content_row_and_section_end_like_the_oracle() {
    let flat = flatten_records(&turns());
    assert_eq!(flat.len(), 4);
    assert!(!flat[0].turn_start);
    assert!(flat[0].turn_end);
    assert!(flat[1].turn_start);
    assert!(flat[1].group_start);
    assert!(!flat[2].group_start);
    assert!(flat[3].group_start);
    assert!(flat[3].turn_end);
}

#[test]
fn search_filter_recomputes_group_turn_and_end_decorations() {
    let flat = flatten_records(&turns());
    let matches = BTreeSet::from([2, 4]);
    let filtered = filter_records(&flat, &matches);
    assert_eq!(
        filtered.iter().map(|r| r.cell.index).collect::<Vec<_>>(),
        vec![2, 4]
    );
    assert!(filtered[0].turn_start);
    assert!(filtered[0].group_start);
    assert!(filtered[1].group_start);
    assert!(!filtered[0].turn_end);
    assert!(filtered[1].turn_end);
}

#[test]
fn collapse_projection_preserves_outer_summaries_until_inner_parents_expand() {
    let mut message = cell(1, TrajectoryCellKind::Message, "Plan");
    message.record_id = Some("assistant".into());
    let mut root = cell(2, TrajectoryCellKind::Tool, "run_code · root");
    root.record_id = Some("root".into());
    let first = cell(3, TrajectoryCellKind::Subtool, "bash · ls");
    let second = cell(4, TrajectoryCellKind::Subtool, "read · a");
    let sibling = cell(5, TrajectoryCellKind::Tool, "write · b");
    let input = vec![TrajectoryTurnModel {
        turn: Some(1),
        groups: vec![TrajectoryGroupModel {
            title: "Step 1".into(),
            description: None,
            cells: vec![message.clone(), root.clone(), first, second, sibling],
        }],
    }];
    let all = flatten_records(&input);
    let assistant_id = trajectory_record_id(&message);
    let tool_id = trajectory_record_id(&root);
    let groups = BTreeSet::new();

    let tool_folded = project_records(
        &all,
        None,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &BTreeSet::from([tool_id.clone()]),
        &groups,
        en(),
    );
    assert_eq!(tool_folded.len(), 4);
    assert_eq!(
        tool_folded[2].collapsed_summary_kind,
        Some(CollapsedSummaryKind::Tool)
    );
    assert_eq!(
        tool_folded[2].collapsed_summary.as_deref(),
        Some("2 tool calls · bash, read")
    );
    assert_eq!(tool_folded[3].cell.kind, TrajectoryCellKind::Tool);

    let turn_folded = project_records(
        &all,
        None,
        &BTreeSet::from([1]),
        &BTreeSet::from([assistant_id]),
        &BTreeSet::from([tool_id]),
        &groups,
        en(),
    );
    assert!(
        turn_folded
            .iter()
            .any(|record| record.collapsed_summary_kind == Some(CollapsedSummaryKind::Turn))
    );
    assert!(
        !turn_folded
            .iter()
            .any(|record| record.collapsed_summary_kind == Some(CollapsedSummaryKind::Assistant))
    );
    assert!(
        !turn_folded
            .iter()
            .any(|record| record.collapsed_summary_kind == Some(CollapsedSummaryKind::Tool))
    );
}

#[test]
fn assistant_metrics_match_the_oracle_edge_order() {
    let metrics = AssistantMetricDetail {
        timing_recorded: true,
        step_start_time: Some(1_000.0),
        first_token_time: Some(1_500.0),
        completed_time: Some(2_500.0),
        usage_provided: true,
        output_tokens: Some(20.0),
    };
    assert_eq!(ttft(&metrics, en()), "500 ms");
    assert_eq!(total_time(&metrics, en()), "1.50 s");
    assert_eq!(generation_time(&metrics, en()), "1.00 s");
    assert_eq!(throughput(&metrics, en()), "20.0 tok/s");

    let running = AssistantMetricDetail {
        completed_time: None,
        ..metrics.clone()
    };
    assert_eq!(total_time(&running, en()), "Pending");
    assert_eq!(generation_time(&running, en()), "Pending");
}

#[test]
fn record_state_distinguishes_roles_errors_and_running_outputs() {
    let mut record = TableRecord {
        turn: Some(1),
        section: 0,
        group: "Step 1".into(),
        group_start: true,
        turn_start: true,
        cell: cell(1, TrajectoryCellKind::Tool, "bash"),
        turn_end: true,
        collapsed_summary: None,
        collapsed_summary_kind: None,
    };
    assert_eq!(state_of(&record), RecordState::Running);
    record.cell.output_detail = Some("done".into());
    assert_eq!(state_of(&record), RecordState::Complete);
    record.cell.is_error = true;
    assert_eq!(state_of(&record), RecordState::Error);
}

#[test]
fn display_text_uses_program_description_preview_and_tool_call_parts() {
    let mut program = cell(1, TrajectoryCellKind::Tool, "ignored");
    program.tool_name = Some("run_code".into());
    program.input_detail = Some(r#"{"code":"print(1)","description":"line one\nline two"}"#.into());
    assert_eq!(
        record_display_text(&program, en()),
        "run_code · line one line two"
    );
    let presentation = record_presentation(&program, en());
    assert!(
        presentation
            .tool_call_text
            .is_some_and(|parts| parts.program)
    );

    let mut markdown = cell(2, TrajectoryCellKind::Message, "");
    markdown.preview_markdown = Some("# Title\n\nbody".into());
    assert_eq!(record_display_text(&markdown, en()), "Title body");
}

#[test]
fn json_and_schema_parsing_follow_container_rules() {
    assert!(parse_json_container(r#"{"a":1}"#).is_some());
    assert!(parse_json_container("[1]").is_some());
    assert!(parse_json_container("1").is_none());
    let schema = parse_tool_schema(
        r#"{"name":"read","description":"Read files","parameters":{"type":"object"}}"#,
    )
    .unwrap();
    assert_eq!(schema.name, "read");
    assert!(parse_tool_schema(r#"{"name":"read","description":"x","parameters":[]}"#).is_none());
}

#[test]
fn prompt_diff_marks_unified_hunk_kinds() {
    let lines = prompt_diff_lines("one\ntwo\nthree", "one\nTWO\nthree");
    assert!(
        lines
            .iter()
            .any(|line| line.kind == PromptDiffLineKind::Meta
                && line.text.starts_with("@@ -1,3 +1,3 @@"))
    );
    assert!(
        lines
            .iter()
            .any(|line| line.kind == PromptDiffLineKind::Removed && line.text == "-two")
    );
    assert!(
        lines
            .iter()
            .any(|line| line.kind == PromptDiffLineKind::Added && line.text == "+TWO")
    );
    assert!(
        lines
            .iter()
            .any(|line| line.kind == PromptDiffLineKind::Context && line.text == " one")
    );
}

#[test]
fn attachments_use_oracle_names_and_metadata() {
    let block = crate::units::u132a::TrajectorySourceBlock {
        block_type: "image".into(),
        content: String::new(),
        attachment: Some(json!({"mediaType":"image/png","bytes":1536,"width":20,"height":10})),
        file: None,
        call_id: None,
        tool_name: None,
    };
    let blocks = [block];
    let attachments = record_attachments(Some(&blocks), en());
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].name, "Image 1");
    assert_eq!(attachments[0].metadata, "image/png · 1.5KB · 20 × 10");
}

#[test]
fn sizing_helpers_match_css_clamps() {
    assert_eq!(clamp_details_width(100.0, 1_000.0), 320.0);
    assert_eq!(clamp_details_width(800.0, 900.0), 620.0);
    assert_eq!(default_tool_request_width(1_000.0), 304.0);
    assert_eq!(default_tool_request_width(400.0), 180.0);
}
