//! Behavior tests for the presentation-free trajectory table oracle logic.

use std::collections::HashSet;

use dsh_prelude::serde_json::json;

use crate::units::u132a::locales::{TrajectoryLocale, Translator};
use crate::units::u132a::model::{TrajectoryGroupModel, TrajectoryTurnModel};
use crate::units::u132a::types::{TrajectoryCellKind, TrajectoryCellProps, trajectory_record_id};

use super::model::{
    CallCollapseKind, DetailTab, RecordState, collapse_call_records, collapse_turn_records,
    detail_tabs, filter_records, flatten_records, parse_json_container, parse_tool_schema,
    prompt_diff_lines, request_key, state_of,
};
use super::state::TrajectoryTableState;

fn tr() -> Translator {
    Translator::new(TrajectoryLocale::En)
}

fn cell(index: u32, kind: TrajectoryCellKind, text: &str) -> TrajectoryCellProps {
    TrajectoryCellProps::new(index, kind, text.into())
}

fn turn(turn: Option<u32>, cells: Vec<TrajectoryCellProps>) -> TrajectoryTurnModel {
    TrajectoryTurnModel {
        turn,
        groups: vec![TrajectoryGroupModel {
            title: "Step 1".into(),
            description: None,
            cells,
        }],
    }
}

#[test]
fn flatten_records_marks_the_first_content_row_and_turn_end() {
    let rows = flatten_records(&[turn(
        Some(1),
        vec![
            cell(1, TrajectoryCellKind::System, "system"),
            cell(2, TrajectoryCellKind::User, "question"),
            cell(3, TrajectoryCellKind::Message, "answer"),
        ],
    )]);
    assert!(!rows[0].turn_start);
    assert!(rows[1].turn_start);
    assert!(!rows[1].turn_end);
    assert!(rows[2].turn_end);
    assert!(rows.iter().all(|row| row.group_start));
}

#[test]
fn compacted_between_turns_can_start_its_section() {
    let rows = flatten_records(&[turn(
        None,
        vec![cell(1, TrajectoryCellKind::Compacted, "summary")],
    )]);
    assert!(rows[0].turn_start);
    assert!(rows[0].turn_end);
}

#[test]
fn filtering_removes_request_only_rows_and_recomputes_boundaries() {
    let rows = flatten_records(&[turn(
        Some(1),
        vec![
            cell(1, TrajectoryCellKind::User, "question"),
            cell(2, TrajectoryCellKind::Tool, "read · file"),
            cell(3, TrajectoryCellKind::Message, "answer"),
        ],
    )]);
    let mut hidden = rows.clone();
    hidden[1].cell.request_only = true;
    let filtered = filter_records(&hidden, &HashSet::from([1, 2, 3]));
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].cell.index, 1);
    assert!(filtered[0].turn_start);
    assert!(!filtered[0].turn_end);
    assert!(filtered[1].turn_end);
}

#[test]
fn collapsed_turn_preserves_the_first_content_row_and_adds_summary() {
    let rows = flatten_records(&[turn(
        Some(1),
        vec![
            cell(1, TrajectoryCellKind::System, "system"),
            cell(2, TrajectoryCellKind::User, "question"),
            cell(3, TrajectoryCellKind::Tool, "read · file"),
            cell(4, TrajectoryCellKind::Message, "answer"),
        ],
    )]);
    let folded = collapse_turn_records(
        &rows,
        &HashSet::from([1]),
        &HashSet::from([request_key(Some(1), "Step 1")]),
        &tr(),
    );
    assert_eq!(
        folded.iter().filter(|row| !row.cell.request_only).count(),
        3
    );
    assert_eq!(folded[1].cell.index, 2);
    assert!(folded[2].collapsed_summary_kind.is_some());
    assert!(
        folded[2]
            .collapsed_summary
            .as_ref()
            .unwrap()
            .contains("1 step")
    );
    assert!(
        folded[2]
            .collapsed_summary
            .as_ref()
            .unwrap()
            .contains("2 tool calls")
    );
}

#[test]
fn collapsed_assistant_folds_contiguous_tool_rows() {
    let rows = flatten_records(&[turn(
        Some(1),
        vec![
            cell(1, TrajectoryCellKind::Message, "assistant"),
            cell(2, TrajectoryCellKind::Tool, "read · file"),
            cell(3, TrajectoryCellKind::Tool, "write · file"),
            cell(4, TrajectoryCellKind::Message, "next"),
        ],
    )]);
    let parent = trajectory_record_id(&rows[0].cell);
    let folded = collapse_call_records(
        &rows,
        &HashSet::from([parent]),
        CallCollapseKind::Assistant,
        &tr(),
    );
    assert_eq!(folded.len(), 3);
    assert!(
        folded[1]
            .collapsed_summary
            .as_ref()
            .unwrap()
            .contains("2 tool calls")
    );
    assert!(
        folded[1]
            .collapsed_summary
            .as_ref()
            .unwrap()
            .contains("read, write")
    );
    assert_eq!(folded[2].cell.index, 4);
}

#[test]
fn state_distinguishes_error_running_and_complete_rows() {
    let mut failed = cell(1, TrajectoryCellKind::Tool, "read");
    failed.is_error = true;
    let failed_row = flatten_records(&[turn(Some(1), vec![failed])]).remove(0);
    assert_eq!(state_of(&failed_row), RecordState::Error);

    let mut running = cell(2, TrajectoryCellKind::Tool, "read");
    running.time_seconds = None;
    let running_row = flatten_records(&[turn(Some(1), vec![running])]).remove(0);
    assert_eq!(state_of(&running_row), RecordState::Running);

    let mut complete = cell(3, TrajectoryCellKind::Tool, "read");
    complete.output_detail = Some("done".into());
    let complete_row = flatten_records(&[turn(Some(1), vec![complete])]).remove(0);
    assert_eq!(state_of(&complete_row), RecordState::Complete);
}

#[test]
fn markdown_rows_have_overview_rendered_raw_and_optional_source_tabs() {
    let mut markdown = cell(1, TrajectoryCellKind::User, "question");
    markdown.input_detail = Some("**hello**".into());
    markdown.message_source = Some(json!({"role":"user"}));
    let row = flatten_records(&[turn(Some(1), vec![markdown])]).remove(0);
    let tabs = detail_tabs(&row)
        .into_iter()
        .map(|tab| tab.id)
        .collect::<Vec<_>>();
    assert_eq!(
        tabs,
        vec![
            DetailTab::Overview,
            DetailTab::Rendered,
            DetailTab::Raw,
            DetailTab::Source
        ]
    );
}

#[test]
fn system_prompt_without_snapshot_has_only_the_prompt_tab() {
    let mut system = cell(1, TrajectoryCellKind::System, "system");
    system.system_prompt_detail = Some("instructions".into());
    let row = flatten_records(&[turn(None, vec![system])]).remove(0);
    let tabs = detail_tabs(&row)
        .into_iter()
        .map(|tab| tab.id)
        .collect::<Vec<_>>();
    assert_eq!(tabs, vec![DetailTab::SystemPrompt]);
}

#[test]
fn schema_parser_requires_a_named_description_and_object_parameters() {
    let parsed = parse_tool_schema(
        r#"{"name":"read","description":"Read a file","parameters":{"type":"object"}}"#,
    )
    .unwrap();
    assert_eq!(parsed.name, "read");
    assert_eq!(parsed.description, "Read a file");
    assert!(parse_tool_schema(r#"{"name":"read","description":"x","parameters":[]}"#).is_none());
    assert!(parse_json_container("[]").is_some());
    assert!(parse_json_container("42").is_none());
}

#[test]
fn prompt_diff_uses_exact_context_and_prefixes() {
    let lines = prompt_diff_lines("same\nold\nend", "same\nnew\nend");
    let texts = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>();
    assert!(texts.contains(&" same"));
    assert!(texts.contains(&"-old"));
    assert!(texts.contains(&"+new"));
    assert!(texts.contains(&" end"));
}

#[test]
fn selection_is_stable_when_older_rows_are_prepended() {
    let mut answer = cell(2, TrajectoryCellKind::Message, "answer");
    answer.record_id = Some("stable-answer".into());
    let mut state = TrajectoryTableState::new(
        tr(),
        vec![turn(
            Some(1),
            vec![cell(1, TrajectoryCellKind::User, "question"), answer],
        )],
    );
    assert!(state.select_record(2));
    assert_eq!(state.selected_index(), Some(2));

    state.turns.insert(
        0,
        turn(None, vec![cell(0, TrajectoryCellKind::Compacted, "older")]),
    );
    assert_eq!(state.selected_index(), Some(2));
    assert_eq!(state.selected().unwrap().cell.text, "answer");
}

#[test]
fn tab_activation_is_remembered_for_compatible_records() {
    let mut first = cell(1, TrajectoryCellKind::Tool, "read");
    first.output_detail = Some("one".into());
    let mut second = cell(2, TrajectoryCellKind::Tool, "write");
    second.output_detail = Some("two".into());
    let mut state = TrajectoryTableState::new(tr(), vec![turn(Some(1), vec![first, second])]);
    assert!(state.select_record(1));
    state.activate_tab(DetailTab::Output);
    assert!(state.select_record(2));
    assert_eq!(state.active_tab, DetailTab::Output);
}
