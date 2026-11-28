//! Operation-sequence and recorded-time projections for the trajectory
//! overview, ported from `timeline.ts`.

use std::collections::HashSet;

use super::locales::Translator;
use super::model::TrajectoryTurnModel;
use super::types::{TrajectoryCellKind, TrajectoryCellProps, format_duration_millis};

/// Horizontal projection used by the trajectory timeline.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TrajectoryTimelineMode {
    /// One equal-width slot per record.
    #[default]
    Sequence,
    /// Recorded durations against a compressed idle-free clock.
    Duration,
    /// Recorded start instants against a compressed idle-free clock.
    Time,
    /// Recorded durations against the complete clock.
    Actual,
}

/// Inclusive selection in the active timeline projection's domain.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TrajectoryTimeRange {
    /// Interval start.
    pub start: f64,
    /// Interval end.
    pub end: f64,
}

/// One ledger record projected into the active timeline domain.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryTimelineSpan {
    /// Span start in the active domain.
    pub start: f64,
    /// Span end in the active domain.
    pub end: f64,
    /// The record's 1-based ledger index.
    pub index: u32,
    /// Whether the record is an error.
    pub is_error: bool,
    /// The record kind.
    pub kind: TrajectoryCellKind,
    /// The record's summary text.
    pub label: String,
    /// The lane: 0 inputs, 1 messages, 2 tools.
    pub lane: u32,
}

/// One turn boundary in the active timeline domain.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryTimelineTurnBoundary {
    /// The 1-based turn number.
    pub turn: u32,
    /// The boundary position in the active domain.
    pub time: f64,
}

/// Full-domain model used by the overview.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryTimelineModel {
    /// Domain start.
    pub start: f64,
    /// Domain end.
    pub end: f64,
    /// Every visible record's span.
    pub spans: Vec<TrajectoryTimelineSpan>,
    /// Turn boundaries.
    pub turn_boundaries: Vec<TrajectoryTimelineTurnBoundary>,
}

/// Format a timeline duration as an integer-millisecond label with thousands
/// separators.
pub fn format_timeline_offset(milliseconds: f64, t: &Translator) -> String {
    format_duration_millis(Some(milliseconds), t)
}

fn lane_for(kind: TrajectoryCellKind) -> u32 {
    if kind == TrajectoryCellKind::Tool || kind == TrajectoryCellKind::Subtool {
        2
    } else if kind == TrajectoryCellKind::Message || kind == TrajectoryCellKind::Compacted {
        1
    } else {
        0
    }
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

fn cell_range(cell: &TrajectoryCellProps) -> Option<TrajectoryTimeRange> {
    let started_at = finite(cell.started_at)?;
    let duration_ms = finite(cell.time_seconds).map_or(0.0, |seconds| seconds.max(0.0) * 1_000.0);
    Some(TrajectoryTimeRange {
        start: started_at,
        end: started_at + duration_ms,
    })
}

/// Project every visible record into a stable three-lane timeline. `None`
/// when no record is visible.
pub fn derive_trajectory_timeline(
    turns: &[TrajectoryTurnModel],
    mode: TrajectoryTimelineMode,
) -> Option<TrajectoryTimelineModel> {
    if mode != TrajectoryTimelineMode::Sequence {
        return derive_timed_timeline(
            turns,
            mode == TrajectoryTimelineMode::Duration || mode == TrajectoryTimelineMode::Actual,
            mode == TrajectoryTimelineMode::Duration,
        );
    }
    let mut spans: Vec<TrajectoryTimelineSpan> = Vec::new();
    let mut turn_boundaries: Vec<TrajectoryTimelineTurnBoundary> = Vec::new();

    for turn in turns {
        let cells: Vec<&TrajectoryCellProps> = turn
            .groups
            .iter()
            .flat_map(|group| group.cells.iter().filter(|cell| !cell.request_only))
            .collect();
        if cells.is_empty() {
            continue;
        }
        if let Some(turn_number) = turn.turn {
            turn_boundaries.push(TrajectoryTimelineTurnBoundary {
                turn: turn_number,
                time: spans.len() as f64,
            });
        }
        for cell in cells {
            let start = spans.len() as f64;
            spans.push(TrajectoryTimelineSpan {
                start,
                end: start + 1.0,
                index: cell.index,
                is_error: cell.is_error,
                kind: cell.kind,
                label: cell.text.clone(),
                lane: lane_for(cell.kind),
            });
        }
    }

    if spans.is_empty() {
        return None;
    }
    Some(TrajectoryTimelineModel {
        start: 0.0,
        end: spans.len() as f64,
        spans,
        turn_boundaries,
    })
}

fn derive_timed_timeline(
    turns: &[TrajectoryTurnModel],
    actual_duration: bool,
    compress_idle: bool,
) -> Option<TrajectoryTimelineModel> {
    struct TimedTurn {
        turn: Option<u32>,
        raw_spans: Vec<TrajectoryTimelineSpan>,
    }

    let mut timed_turns: Vec<TimedTurn> = Vec::new();
    for turn in turns {
        let raw_spans: Vec<TrajectoryTimelineSpan> = turn
            .groups
            .iter()
            .flat_map(|group| group.cells.iter())
            .filter(|cell| !cell.request_only)
            .filter_map(|cell| {
                cell_range(cell).map(|range| TrajectoryTimelineSpan {
                    start: range.start,
                    end: range.end,
                    index: cell.index,
                    is_error: cell.is_error,
                    kind: cell.kind,
                    label: cell.text.clone(),
                    lane: lane_for(cell.kind),
                })
            })
            .collect();
        if !raw_spans.is_empty() {
            timed_turns.push(TimedTurn {
                turn: turn.turn,
                raw_spans,
            });
        }
    }
    let mut raw_spans: Vec<TrajectoryTimelineSpan> = timed_turns
        .iter()
        .flat_map(|turn| turn.raw_spans.clone())
        .collect();
    if raw_spans.is_empty() {
        return None;
    }

    // Idle compression, keyed by span position in the sorted order: spans are
    // value types here, so the projection indexes them.
    raw_spans.sort_by(|left, right| {
        left.start
            .partial_cmp(&right.start)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left.end
                    .partial_cmp(&right.end)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let mut removed_idle_by_span: std::collections::HashMap<usize, f64> =
        std::collections::HashMap::new();
    let mut removed_idle = 0.0;
    let mut covered_until: Option<f64> = None;
    for (position, span) in raw_spans.iter().enumerate() {
        if compress_idle {
            if let Some(covered) = covered_until {
                if span.start > covered {
                    removed_idle += span.start - covered;
                }
            }
        }
        removed_idle_by_span.insert(position, removed_idle);
        covered_until = Some(match covered_until {
            None => span.end,
            Some(covered) => covered.max(span.end),
        });
    }

    // The sorted order keyed the removal; project each turn's own spans by
    // matching on the exact (start, end, index) triple, which is unique per
    // record.
    let removal_for = |span: &TrajectoryTimelineSpan| -> f64 {
        raw_spans
            .iter()
            .enumerate()
            .find(|(_, candidate)| {
                candidate.index == span.index
                    && candidate.start == span.start
                    && candidate.end == span.end
            })
            .and_then(|(position, _)| removed_idle_by_span.get(&position).copied())
            .unwrap_or(0.0)
    };

    let mut spans: Vec<TrajectoryTimelineSpan> = Vec::new();
    let mut turn_boundaries: Vec<TrajectoryTimelineTurnBoundary> = Vec::new();
    for turn in &timed_turns {
        let projected: Vec<TrajectoryTimelineSpan> = turn
            .raw_spans
            .iter()
            .map(|span| {
                let offset = removal_for(span);
                TrajectoryTimelineSpan {
                    start: span.start - offset,
                    end: (if actual_duration {
                        span.end
                    } else {
                        span.start
                    }) - offset,
                    ..span.clone()
                }
            })
            .collect();
        spans.extend(projected.iter().cloned());
        if let Some(turn_number) = turn.turn {
            let time = projected
                .iter()
                .map(|span| span.start)
                .fold(f64::INFINITY, f64::min);
            turn_boundaries.push(TrajectoryTimelineTurnBoundary {
                turn: turn_number,
                time,
            });
        }
    }

    let start = spans
        .iter()
        .map(|span| span.start)
        .fold(f64::INFINITY, f64::min);
    let end = spans
        .iter()
        .map(|span| span.end)
        .fold(f64::NEG_INFINITY, f64::max);
    Some(TrajectoryTimelineModel {
        start,
        end,
        spans,
        turn_boundaries,
    })
}

/// Identify records active at any point inside an inclusive selected
/// interval.
pub fn trajectory_timeline_focus_indexes(
    turns: &[TrajectoryTurnModel],
    range: &TrajectoryTimeRange,
    mode: TrajectoryTimelineMode,
) -> HashSet<u32> {
    derive_trajectory_timeline(turns, mode)
        .map(|model| {
            model
                .spans
                .iter()
                .filter(|span| span.start <= range.end && span.end >= range.start)
                .map(|span| span.index)
                .collect()
        })
        .unwrap_or_default()
}
