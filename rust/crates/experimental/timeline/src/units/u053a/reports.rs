//! Interval-report eligibility, draft construction, and hierarchical rollup batching.
//!
//! LLM transport and Cordis timer wiring belong to the integration layer; the policy
//! decisions are pure and live here so scheduler behavior is replayable and testable.

use serde::{Deserialize, Serialize};

use super::super::u053b::*;

#[derive(Debug, Clone, PartialEq)]
pub struct ReportSnapshot {
    pub request: serde_json::Value,
    pub tool_count: u64,
    pub seq: u64,
    pub time: f64,
    pub prefix_length: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReportWorkState {
    pub covered: u64,
    pub last_end: f64,
    pub snapshot: Option<ReportSnapshot>,
    pub snapshot_current: bool,
    pub rollup_snapshot: Option<ReportSnapshot>,
}

impl ReportWorkState {
    pub fn from_projection(state: &TimelineState) -> Self {
        Self {
            covered: state.covered,
            last_end: state.last_report_end,
            snapshot: None,
            snapshot_current: false,
            rollup_snapshot: None,
        }
    }
}

/// Combine unconsumed children once the level's elapsed-time threshold is reached.
pub fn rollup_batch(
    reports: &[IntervalReport],
    level: u32,
    period: f64,
    policy: &str,
    now: f64,
) -> Vec<IntervalReport> {
    if level == 0 {
        return vec![];
    }
    let parents: Vec<&IntervalReport> = reports
        .iter()
        .filter(|item| item.level == level && item.policy == policy)
        .collect();
    let used: std::collections::HashSet<&str> = parents
        .iter()
        .flat_map(|item| item.children.iter().map(String::as_str))
        .collect();
    let mut available: Vec<IntervalReport> = reports
        .iter()
        .filter(|item| {
            item.level == level - 1
                && item.policy == policy
                && item.end.max(item.created_at.unwrap_or(item.end)) <= now
                && !used.contains(item.id.as_str())
        })
        .cloned()
        .collect();
    available.sort_by(|a, b| {
        a.end
            .partial_cmp(&b.end)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let start = if parents.is_empty() {
        available.first().map_or(now, |item| item.start)
    } else {
        parents.iter().fold(0.0_f64, |end, item| {
            end.max(item.end).max(item.created_at.unwrap_or(item.end))
        })
    };
    if now - start >= period {
        available
    } else {
        vec![]
    }
}

pub fn base_start(
    work: &ReportWorkState,
    state: &TimelineState,
    session_created_at: f64,
    now: f64,
) -> f64 {
    if state.tool_count == 0 && state.last_report_end == session_created_at {
        state.activity.open.unwrap_or(now)
    } else {
        work.last_end
    }
}

/// Elapsed threshold plus evidence of new work. Idle Sessions catch up on their next turn.
pub fn base_due(
    work: &ReportWorkState,
    state: &TimelineState,
    session_created_at: f64,
    now: f64,
    period: f64,
) -> bool {
    let start = base_start(work, state, session_created_at, now);
    let last = state.view.reports.iter().fold(start, |end, report| {
        if report.level == 0 {
            end.max(report.created_at.unwrap_or(report.end))
        } else {
            end
        }
    });
    if now - last < period {
        return false;
    }
    state.tool_count > work.covered
        || state.activity.older_work_ms > 0.0
        || !active_ranges(&state.activity, start, now).is_empty()
        || state.activity.open == Some(now)
}

/// Cover only complete model requests; a live batch keeps its own watermark.
pub fn base_end(work: &ReportWorkState, state: &TimelineState, now: f64) -> Option<f64> {
    let count = state.tool_count;
    if count == work.covered {
        return Some(now);
    }
    let snapshot = work.snapshot.as_ref()?;
    if snapshot.tool_count <= work.covered {
        return None;
    }
    if snapshot.tool_count == count {
        return work.snapshot_current.then_some(now);
    }
    (snapshot.time > work.last_end && snapshot.time <= now).then_some(snapshot.time)
}

/// Construct the exact base draft the scheduler summarizes or stores as no-activity.
pub fn base_report_draft(
    id: String,
    work: &ReportWorkState,
    state: &TimelineState,
    session_created_at: f64,
    now: f64,
    end: Option<f64>,
    policy: &str,
    no_activity_text: impl Into<String>,
) -> IntervalReport {
    let count = work
        .snapshot
        .as_ref()
        .map_or(state.tool_count, |snapshot| snapshot.tool_count);
    let start = base_start(work, state, session_created_at, now);
    let ranges = active_ranges(&state.activity, start, end.unwrap_or(now));
    let mut work_ms: f64 = ranges.iter().map(|(from, to)| to - from).sum();
    if (start - work.last_end).abs() < f64::EPSILON {
        work_ms += state.activity.older_work_ms;
    }
    IntervalReport {
        id,
        level: 0,
        start,
        end: end.unwrap_or(now),
        created_at: None,
        policy: policy.into(),
        children: vec![],
        source: if count == work.covered {
            ReportSource::NoActivity
        } else {
            ReportSource::Model
        },
        tool_count: count.saturating_sub(work.covered),
        covered: count,
        context_seq: work.snapshot.as_ref().map_or(0, |snapshot| snapshot.seq),
        work_ms: Some(work_ms),
        ranges: Some(ranges),
        summary: Summary {
            progress: vec![no_activity_text.into()],
            uncertainties: vec![],
            user_actions: vec![],
        },
    }
}

/// Build a rollup draft from admitted children, preserving their immutable timing evidence.
pub fn rollup_report_draft(
    id: String,
    level: u32,
    children: &[IntervalReport],
    activity: &Activity,
    policy: &str,
    child_period: f64,
    no_activity_text: impl Into<String>,
) -> Option<IntervalReport> {
    let first = children.first()?;
    let last = children.last()?;
    let child_ranges: Vec<Option<Vec<TimeRange>>> = children
        .iter()
        .map(|child| report_ranges(child, Some(activity)))
        .collect();
    let combined = if child_ranges.iter().all(Option::is_some) {
        Some(merge_ranges(
            &child_ranges
                .into_iter()
                .flatten()
                .flatten()
                .collect::<Vec<_>>(),
        ))
    } else {
        None
    };
    Some(IntervalReport {
        id,
        level,
        start: first.start,
        end: last.end,
        created_at: None,
        policy: policy.into(),
        children: children.iter().map(|item| item.id.clone()).collect(),
        source: if children
            .iter()
            .all(|item| item.source == ReportSource::NoActivity)
        {
            ReportSource::NoActivity
        } else {
            ReportSource::Model
        },
        tool_count: children.iter().map(|item| item.tool_count).sum(),
        covered: last.covered,
        context_seq: last.context_seq,
        work_ms: Some(
            children
                .iter()
                .map(|item| item.work_ms.unwrap_or(child_period))
                .sum(),
        ),
        ranges: combined,
        summary: Summary {
            progress: vec![no_activity_text.into()],
            uncertainties: vec![],
            user_actions: vec![],
        },
    })
}

/// Runtime-independent report scheduler decisions for one Session.
#[derive(Debug, Clone)]
pub struct ReportSchedule {
    pub work: ReportWorkState,
    pub retry_at: std::collections::HashMap<i32, f64>,
}

impl ReportSchedule {
    pub fn new(state: &TimelineState) -> Self {
        Self {
            work: ReportWorkState::from_projection(state),
            retry_at: std::collections::HashMap::new(),
        }
    }

    pub fn ready(&self, level: i32, now: f64) -> bool {
        now >= self.retry_at.get(&level).copied().unwrap_or(0.0)
    }

    pub fn mark_failure(&mut self, level: i32, now: f64) {
        self.retry_at.insert(level, now + MINUTE_MS);
    }

    /// Whether a level-zero or rollup report should enter an operation now.
    pub fn due(
        &self,
        state: &TimelineState,
        session_created_at: f64,
        config: &Config,
        now: f64,
    ) -> bool {
        if !self.ready(-1, now) {
            return false;
        }
        let policy = serde_json::to_string(&config.cadence()).unwrap_or_else(|_| "[]".into());
        let base_ready = self.ready(0, now)
            && base_due(
                &self.work,
                state,
                session_created_at,
                now,
                config.interval_ms,
            )
            && base_end(&self.work, state, now).is_some();
        if base_ready {
            return true;
        }
        let periods = report_periods_vec(config);
        periods.iter().enumerate().any(|(level, period)| {
            if level == 0 || !self.ready(level as i32, now) {
                return false;
            }
            let children = rollup_batch(&state.view.reports, level as u32, *period, &policy, now);
            !children.is_empty()
                && (self.work.rollup_snapshot.is_some()
                    || children
                        .iter()
                        .all(|item| item.source == ReportSource::NoActivity))
        })
    }
}

pub fn report_periods_vec(config: &Config) -> Vec<f64> {
    let mut result = vec![config.interval_ms];
    let mut period = config.interval_ms;
    for factor in &config.rollup_factors {
        period = (period * factor).round();
        result.push(period);
    }
    result
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportGenerationSettings {
    pub interval_ms: f64,
    pub rollup_factors: Vec<f64>,
    pub language: Language,
    pub ui_language: OutputLanguage,
    pub level_prompts: Vec<String>,
    pub report_max_tokens: u32,
    pub report_reasoning_effort: Option<String>,
    pub summary_prompt: String,
    pub max_response_bytes: usize,
}

impl ReportGenerationSettings {
    pub fn from_config(config: &Config) -> Self {
        Self {
            interval_ms: config.interval_ms,
            rollup_factors: config.rollup_factors.clone(),
            language: config.language,
            ui_language: config.ui_language,
            level_prompts: config.level_prompts.clone(),
            report_max_tokens: config.report_max_tokens,
            report_reasoning_effort: config.report_reasoning_effort.clone(),
            summary_prompt: config.summary_prompt.clone(),
            max_response_bytes: config.max_response_bytes,
        }
    }

    pub fn policy_json(&self) -> String {
        let mut values = vec![self.interval_ms];
        values.extend(self.rollup_factors.iter().copied());
        serde_json::to_string(&values).unwrap_or_else(|_| "[]".into())
    }
}
