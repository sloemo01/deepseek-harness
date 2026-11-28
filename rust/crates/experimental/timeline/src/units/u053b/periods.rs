//! Report periods and retained activity intervals.

use super::policy::{HISTORY_MS, MINUTE_MS};
use super::records::{Activity, IntervalReport, TimeRange};

/// Union recorded intervals without inventing activity across gaps.
pub fn merge_ranges(ranges: &[TimeRange]) -> Vec<TimeRange> {
    let mut sorted = ranges.to_vec();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut result: Vec<TimeRange> = vec![];
    for (start, end) in sorted {
        if end <= start {
            continue;
        }
        if let Some(last) = result.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        result.push((start, end));
    }
    result
}

/// Public turn brackets are the timing authority; an open turn is clipped at `end`.
pub fn active_ranges(activity: &Activity, start: f64, end: f64) -> Vec<TimeRange> {
    let mut ranges = activity.ranges.clone();
    if let Some(open) = activity.open {
        ranges.push((open, end));
    }
    merge_ranges(
        &ranges
            .into_iter()
            .map(|(a, b)| (a.max(start), b.min(end)))
            .filter(|(a, b)| *b > *a)
            .collect::<Vec<_>>(),
    )
}

/// Captured report timing is immutable; old reports can use retained Session evidence.
pub fn report_ranges(
    report: &IntervalReport,
    activity: Option<&Activity>,
) -> Option<Vec<TimeRange>> {
    report.ranges.clone().or_else(|| {
        activity
            .filter(|activity| report.start >= activity.start)
            .map(|activity| active_ranges(activity, report.start, report.end))
    })
}

/// A saved report keeps its original nominal period when live settings change.
pub fn saved_period(report: &IntervalReport) -> Option<f64> {
    let values: Vec<f64> = serde_json::from_str(&report.policy).ok()?;
    if values.is_empty()
        || values.len() > 5
        || values.iter().any(|v| *v <= 0.0 || *v > 86_400_000.0)
    {
        return None;
    }
    if report.level as usize >= values.len() {
        return None;
    }
    Some(
        values
            .iter()
            .take(report.level as usize + 1)
            .fold(1.0, |period, factor| (period * factor).round()),
    )
}

/// Minimum elapsed-time thresholds; actual work remains separate from report coverage.
pub fn report_periods(policy: &super::policy::ReportCadence) -> Vec<f64> {
    let mut periods = vec![policy.interval_ms];
    let mut period = policy.interval_ms;
    for factor in policy.rollup_factors {
        period = (period * f64::from(factor)).round();
        periods.push(period);
    }
    periods
}

/// Check that each report level is reachable before its child reports expire.
pub fn valid_report_periods(periods: &[f64]) -> bool {
    let Some(&base) = periods.first() else {
        return false;
    };
    base <= 86_400_000.0
        && periods.len() <= 5
        && periods.iter().enumerate().all(|(index, period)| {
            period.fract() == 0.0
                && *period >= MINUTE_MS
                && *period <= HISTORY_MS
                && *period > if index == 0 { 0.0 } else { periods[index - 1] }
        })
}

/// Format a configured report period for display.
pub fn format_period(ms: f64) -> String {
    let (unit, size) = if ms >= 86_400_000.0 {
        ("d", 86_400_000.0)
    } else if ms >= 3_600_000.0 {
        ("h", 3_600_000.0)
    } else if ms >= 60_000.0 {
        ("m", 60_000.0)
    } else {
        ("s", 1_000.0)
    };
    let rounded = (ms / size * 100.0).round() / 100.0;
    let text = if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    format!("{text}{unit}")
}

/// Stable human-readable elapsed time without rapidly changing decimal minutes.
pub fn format_duration(ms: f64) -> String {
    let seconds = (ms / 1000.0).floor().max(0.0) as u64;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}
