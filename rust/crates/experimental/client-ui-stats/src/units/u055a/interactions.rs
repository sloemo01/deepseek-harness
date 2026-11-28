//! Platform-neutral interaction reduction and row-tree assembly for the
//! statistics table.
//!
//! `StatsTable.tsx` keeps these transitions in React state handlers. Keeping
//! the same reduction outside the GPUI adapter lets tests snapshot interaction
//! behavior without a windowing runtime while production rendering uses the
//! exact same transition and row-selection logic.

use super::logic::{StatsTranslate, default_turn_open, total_span};
use super::model::{
    StatsTotals, StatsTurnMetrics, StepViewState, TimeState, ViewMode, ViewState, turn_context,
};
use super::rows::{TurnRowsOptions, totals_row, turn_rows};
use super::tree::{UiAction, UiNode};
use std::collections::BTreeMap;

/// Reduce one interaction that only changes [`ViewState`]. Clipboard, image,
/// history, and activation actions intentionally return `false` because they
/// have side effects owned by the render adapter or host.
pub fn reduce_view_action(
    state: &mut ViewState,
    action: &UiAction,
    latest_turn: Option<u64>,
    all_turns_open: bool,
) -> bool {
    match action {
        UiAction::ToggleTurn { turn } => {
            let open = state
                .open_turns
                .get(turn)
                .copied()
                .unwrap_or_else(|| default_turn_open(state.mode, *turn, latest_turn));
            state.open_turns.insert(*turn, !open);
        }
        UiAction::ToggleStepDetail { turn, step } => {
            let step_state = state.step_views.entry(*turn).or_default();
            let open = step_state.open.get(step).copied().unwrap_or(false);
            step_state.open.insert(*step, !open);
        }
        UiAction::StepControl { turn, patch } => {
            let step_state = state.step_views.entry(*turn).or_default();
            *step_state = step_state.patched(patch);
        }
        UiAction::ToggleRaw { turn, call_id, .. } => {
            let step_state = state.step_views.entry(*turn).or_default();
            let raw = step_state.raw.get(call_id).copied().unwrap_or(false);
            step_state.raw.insert(call_id.clone(), !raw);
        }
        UiAction::ToggleAllTurns => {
            state.mode = if all_turns_open {
                ViewMode::None
            } else {
                ViewMode::All
            };
            state.open_turns.clear();
        }
        UiAction::SetShowTotals(value) => state.show_totals = *value,
        UiAction::SetShowEvents(value) => state.show_events = *value,
        UiAction::SetShowContextDelta(value) => state.show_context_delta = *value,
        UiAction::SetContextMode(mode) => state.context_mode = *mode,
        UiAction::Copy { .. }
        | UiAction::OpenImage { .. }
        | UiAction::RetryImage { .. }
        | UiAction::CloseLightbox
        | UiAction::LoadOlder
        | UiAction::Activate => return false,
    }
    true
}

/// Assemble the semantic body rows with exactly the state transitions and row
/// predicates the oracle's `tbody`/`tfoot` use. `scale_turns` is the visible
/// comparison window; callers pass every turn when no visibility measurement is
/// available, matching the oracle's pre-observer fallback.
pub fn semantic_rows(
    turns: &[StatsTurnMetrics],
    scale_turns: &[&StatsTurnMetrics],
    state: &ViewState,
    translator: &StatsTranslate,
    now: f64,
    totals: Option<(&StatsTotals, bool)>,
) -> Vec<UiNode> {
    let latest = turns.last().map(|turn| turn.turn);
    let turn_scale = scale_turns.iter().fold(0.0, |max, turn| {
        total_span(&TimeState::from(*turn), now)
            .filter(|span| *span > max)
            .unwrap_or(max)
    });
    let mut turn_deltas = BTreeMap::new();
    if state.show_context_delta {
        let mut previous = None;
        for turn in turns {
            let value = turn_context(turn, state.context_mode);
            if let (Some(previous), Some(value)) = (previous, value)
                && value != previous
            {
                turn_deltas.insert(turn.turn, value - previous);
            }
            if value.is_some() {
                previous = value;
            }
        }
    }

    let mut rows = Vec::new();
    for turn in turns {
        let open = state
            .open_turns
            .get(&turn.turn)
            .copied()
            .unwrap_or_else(|| default_turn_open(state.mode, turn.turn, latest));
        let empty_state;
        let step_state = if let Some(step_state) = state.step_views.get(&turn.turn) {
            step_state
        } else {
            empty_state = StepViewState::default();
            &empty_state
        };
        rows.extend(turn_rows(&TurnRowsOptions {
            turn,
            t: translator,
            now,
            open,
            state: step_state,
            turn_scale,
            context_mode: state.context_mode,
            show_events: state.show_events,
            show_context_delta: state.show_context_delta,
            context_delta: turn_deltas.get(&turn.turn).copied(),
        }));
    }
    if let Some((totals, full)) = totals {
        rows.push(totals_row(totals, full, translator, now));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u055a::model::{
        ContextMode, StatsCall, StatsStepMetrics, StatsToolCount, StepListMode, StepViewPatch,
    };
    use std::sync::Arc;

    fn translator() -> StatsTranslate {
        Arc::new(|key, params| {
            let mut out = key.to_owned();
            for (name, value) in params {
                out.push_str(&format!(" {name}={value}"));
            }
            out
        })
    }

    fn turn(number: u64) -> StatsTurnMetrics {
        StatsTurnMetrics {
            turn: number,
            start_time: Some(1_000.0 + number as f64 * 10_000.0),
            context: Some(1_000.0),
            ttft: Some(100.0),
            model: Some(400.0),
            decode: Some(300.0),
            tps: Some(10.0),
            output: Some(300.0),
            tool: Some(200.0),
            tool_wall: Some(200.0),
            wall: Some(1_000.0),
            prompt: Some(format!("question {number}")),
            answer: Some(format!("answer {number}")),
            cache_hit: Some(0.5),
            cache_read: Some(300.0),
            cache_write: Some(100.0),
            cache_context: Some(1_000.0),
            steps: vec![StatsStepMetrics {
                turn: number,
                step: 1,
                start_time: Some(1_000.0 + number as f64 * 10_000.0),
                end_time: Some(2_000.0 + number as f64 * 10_000.0),
                context: Some(1_000.0),
                ttft: Some(100.0),
                model: Some(400.0),
                decode: Some(300.0),
                tps: Some(10.0),
                output: Some(300.0),
                tool: Some(200.0),
                tool_wall: Some(200.0),
                wall: Some(1_000.0),
                answer_body: Some(format!("step answer {number}")),
                tools: vec![StatsToolCount {
                    name: "read".into(),
                    count: 1,
                }],
                calls: vec![StatsCall {
                    call_id: format!("call-{number}"),
                    seq: 1,
                    name: Some("read".into()),
                    args: Some("{\"path\":\"README.md\"}".into()),
                    text: Some(format!("body {number}")),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn render(turns: &[StatsTurnMetrics], state: &ViewState) -> String {
        let t = translator();
        let scale_turns = turns.iter().collect::<Vec<_>>();
        semantic_tree_snapshot(&semantic_rows(
            turns,
            &scale_turns,
            state,
            &t,
            20_000.0,
            None,
        ))
    }

    fn semantic_tree_snapshot(nodes: &[UiNode]) -> String {
        fn write_node(node: &UiNode, depth: usize, out: &mut String) {
            let indent = "  ".repeat(depth);
            match node {
                UiNode::Text(text) => {
                    if !text.trim().is_empty() {
                        out.push_str(&format!("{indent}text:{}\n", text.trim()));
                    }
                }
                UiNode::Fragment(children) => {
                    for child in children {
                        write_node(child, depth, out);
                    }
                }
                UiNode::Element(element) => {
                    let action = element
                        .action
                        .as_ref()
                        .map(|action| format!(" action:{action:?}"))
                        .unwrap_or_default();
                    let expanded = element
                        .aria_expanded
                        .map(|value| format!(" expanded:{value}"))
                        .unwrap_or_default();
                    out.push_str(&format!(
                        "{indent}{:?}{}{}{}\n",
                        element.tag,
                        element.classes.join("."),
                        expanded,
                        action
                    ));
                    for child in &element.children {
                        write_node(child, depth + 1, out);
                    }
                }
            }
        }
        let mut out = String::new();
        for node in nodes {
            write_node(node, 0, &mut out);
        }
        out
    }

    #[test]
    fn newest_default_and_turn_toggle_interaction_snapshot() {
        let turns = vec![turn(1), turn(2)];
        let mut state = ViewState::default();
        let initial = render(&turns, &state);
        assert!(initial.contains("expanded:true action:ToggleTurn { turn: 2 }"));
        assert!(initial.contains("ToggleStepDetail { turn: 2, step: 1 }"));
        assert!(!initial.contains("ToggleStepDetail { turn: 1, step: 1 }"));

        assert!(reduce_view_action(
            &mut state,
            &UiAction::ToggleTurn { turn: 1 },
            Some(2),
            false
        ));
        let opened = render(&turns, &state);
        assert!(opened.contains("expanded:true action:ToggleTurn { turn: 1 }"));
        assert!(opened.contains("ToggleStepDetail { turn: 1, step: 1 }"));

        assert!(reduce_view_action(
            &mut state,
            &UiAction::ToggleAllTurns,
            Some(2),
            false
        ));
        assert_eq!(state.mode, ViewMode::All);
        assert!(state.open_turns.is_empty());
        let all_open = render(&turns, &state);
        assert!(all_open.contains("question 1"));
        assert!(all_open.contains("question 2"));
    }

    #[test]
    fn step_detail_raw_filter_and_wrap_interaction_snapshot() {
        let turns = vec![turn(1)];
        let mut state = ViewState::default();
        assert!(reduce_view_action(
            &mut state,
            &UiAction::ToggleStepDetail { turn: 1, step: 1 },
            Some(1),
            true
        ));
        let detail = render(&turns, &state);
        assert!(detail.contains("detail.answer"));
        assert!(detail.contains("body 1"));
        assert!(detail.contains("action:ToggleRaw { turn: 1, step: 1, call_id: \"call-1\" }"));

        assert!(reduce_view_action(
            &mut state,
            &UiAction::ToggleRaw {
                turn: 1,
                step: 1,
                call_id: "call-1".into(),
            },
            Some(1),
            true
        ));
        assert_eq!(
            state.step_views[&1].raw.get("call-1"),
            Some(&true),
            "raw mode is retained on the per-turn step view"
        );

        assert!(reduce_view_action(
            &mut state,
            &UiAction::StepControl {
                turn: 1,
                patch: StepViewPatch {
                    wrap: Some(true),
                    ..Default::default()
                },
            },
            Some(1),
            true
        ));
        assert_eq!(state.step_views[&1].wrap, Some(true));

        assert!(reduce_view_action(
            &mut state,
            &UiAction::StepControl {
                turn: 1,
                patch: StepViewPatch {
                    filter: Some(Some("missing".into())),
                    ..Default::default()
                },
            },
            Some(1),
            true
        ));
        let filtered = render(&turns, &state);
        assert!(!filtered.contains("ToggleStepDetail { turn: 1, step: 1 }"));
        assert!(reduce_view_action(
            &mut state,
            &UiAction::StepControl {
                turn: 1,
                patch: StepViewPatch {
                    filter: Some(None),
                    mode: Some(Some(StepListMode::All)),
                    ..Default::default()
                },
            },
            Some(1),
            true
        ));
        assert_eq!(state.step_views[&1].filter, None);
        assert_eq!(state.step_views[&1].mode, Some(StepListMode::All));
    }

    #[test]
    fn table_switch_context_mode_and_totals_snapshot() {
        let mut turns = vec![turn(1), turn(2)];
        let mut second_step = turns[1].steps[0].clone();
        second_step.step = 2;
        second_step.context = Some(2_000.0);
        turns[1].steps.push(second_step);
        let mut state = ViewState::default();
        for action in [
            UiAction::SetShowTotals(true),
            UiAction::SetShowEvents(true),
            UiAction::SetShowContextDelta(true),
            UiAction::SetContextMode(ContextMode::Cumulative),
        ] {
            assert!(reduce_view_action(&mut state, &action, Some(2), false));
        }
        assert!(state.show_totals);
        assert!(state.show_events);
        assert!(state.show_context_delta);
        assert_eq!(state.context_mode, ContextMode::Cumulative);

        let totals = StatsTotals {
            turn_count: 4,
            step_count: 7,
            context: Some(9_000.0),
            output: Some(700.0),
            cache_hit: Some(0.5),
            cache_read: Some(3_000.0),
            cache_write: Some(1_500.0),
            cache_context: Some(9_000.0),
            ttft: Some(210.0),
            model: Some(840.0),
            tps: Some(35.0),
            tool: Some(420.0),
            tool_wall: Some(420.0),
            wall: Some(1_680.0),
            ..Default::default()
        };
        let t = translator();
        let scale_turns = turns.iter().collect::<Vec<_>>();
        let snapshot = semantic_tree_snapshot(&semantic_rows(
            &turns,
            &scale_turns,
            &state,
            &t,
            20_000.0,
            Some((&totals, true)),
        ));
        assert!(snapshot.contains("text:totals.full"));
        assert!(snapshot.contains("summary steps=7 turns=4"));
        assert!(snapshot.contains("+2.0K"));
        assert!(
            snapshot
                .lines()
                .filter(|line| line.starts_with("Tr"))
                .count()
                >= 2,
            "turn rows and totals rows remain in table order"
        );
    }
}
