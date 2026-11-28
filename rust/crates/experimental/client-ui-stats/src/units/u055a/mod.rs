//! Session statistics event folding and cumulative metric aggregation.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenTotals {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
}
impl TokenTotals {
    pub fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.reasoning += other.reasoning
    }
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write + self.reasoning
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionStats {
    pub tokens: TokenTotals,
    pub cost: f64,
    pub turns: u64,
    pub tool_calls: u64,
    pub errors: u64,
    pub duration_ms: u64,
    pub models: BTreeMap<String, TokenTotals>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StatsEvent {
    TurnEnd {
        duration_ms: u64,
    },
    ModelUse {
        model: String,
        tokens: TokenTotals,
        cost: f64,
    },
    ToolCall {
        is_error: bool,
    },
    SessionReset,
}

/// Fold session events in exact arrival order. Token/cost usage is additive, reset
/// clears prior totals, and malformed negative values are impossible in typed input.
pub fn fold_stats(events: &[StatsEvent]) -> SessionStats {
    let mut stats = SessionStats::default();
    for event in events {
        match event {
            StatsEvent::TurnEnd { duration_ms } => {
                stats.turns += 1;
                stats.duration_ms += duration_ms
            }
            StatsEvent::ModelUse {
                model,
                tokens,
                cost,
            } => {
                stats.tokens.add(tokens);
                stats.cost += cost;
                stats.models.entry(model.clone()).or_default().add(tokens)
            }
            StatsEvent::ToolCall { is_error } => {
                stats.tool_calls += 1;
                if *is_error {
                    stats.errors += 1
                }
            }
            StatsEvent::SessionReset => stats = SessionStats::default(),
        }
    }
    stats
}

pub fn format_tokens(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}
pub fn format_cost(value: f64) -> String {
    format!("${value:.4}")
}
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
