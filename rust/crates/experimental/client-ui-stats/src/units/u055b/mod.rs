//! Statistics table rows, sorting, filtering, and native view state.

pub mod locales;

use crate::units::u055a::{SessionStats, format_cost, format_duration, format_tokens};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsSortKey {
    Model,
    Input,
    Output,
    Cache,
    Total,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsRow {
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache: u64,
    pub total: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsTableState {
    pub rows: Vec<StatsRow>,
    pub sort_key: StatsSortKey,
    pub direction: SortDirection,
    pub filter: String,
}

pub fn rows_from_stats(stats: &SessionStats) -> Vec<StatsRow> {
    stats
        .models
        .iter()
        .map(|(model, t)| StatsRow {
            model: model.clone(),
            input: t.input,
            output: t.output,
            cache: t.cache_read + t.cache_write,
            total: t.total(),
        })
        .collect()
}
pub fn sort_rows(rows: &mut [StatsRow], key: StatsSortKey, direction: SortDirection) {
    rows.sort_by(|a, b| {
        let ordering = match key {
            StatsSortKey::Model => a.model.cmp(&b.model),
            StatsSortKey::Input => a.input.cmp(&b.input),
            StatsSortKey::Output => a.output.cmp(&b.output),
            StatsSortKey::Cache => a.cache.cmp(&b.cache),
            StatsSortKey::Total => a.total.cmp(&b.total),
        };
        if direction == SortDirection::Ascending {
            ordering
        } else {
            ordering.reverse()
        }
    })
}
pub fn filter_rows(rows: &[StatsRow], filter: &str) -> Vec<StatsRow> {
    let needle = filter.to_ascii_lowercase();
    rows.iter()
        .filter(|r| needle.is_empty() || r.model.to_ascii_lowercase().contains(&needle))
        .cloned()
        .collect()
}
pub fn table_state(
    stats: &SessionStats,
    key: StatsSortKey,
    direction: SortDirection,
    filter: &str,
) -> StatsTableState {
    let mut rows = filter_rows(&rows_from_stats(stats), filter);
    sort_rows(&mut rows, key, direction);
    StatsTableState {
        rows,
        sort_key: key,
        direction,
        filter: filter.into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsCell {
    pub text: String,
    pub numeric: bool,
}
pub fn render_row(row: &StatsRow) -> [StatsCell; 5] {
    [
        StatsCell {
            text: row.model.clone(),
            numeric: false,
        },
        StatsCell {
            text: format_tokens(row.input),
            numeric: true,
        },
        StatsCell {
            text: format_tokens(row.output),
            numeric: true,
        },
        StatsCell {
            text: format_tokens(row.cache),
            numeric: true,
        },
        StatsCell {
            text: format_tokens(row.total),
            numeric: true,
        },
    ]
}
pub fn render_summary(stats: &SessionStats) -> BTreeMap<String, String> {
    [
        ("tokens".into(), format_tokens(stats.tokens.total())),
        ("cost".into(), format_cost(stats.cost)),
        ("turns".into(), stats.turns.to_string()),
        ("duration".into(), format_duration(stats.duration_ms)),
        ("toolCalls".into(), stats.tool_calls.to_string()),
    ]
    .into_iter()
    .collect()
}
