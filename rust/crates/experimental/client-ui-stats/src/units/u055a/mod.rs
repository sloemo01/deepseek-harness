//! Native Rust/GPUI migration of `packages/experimental/client-ui-stats/src/client/StatsTable.tsx`.
//!
//! The module is split into a platform-neutral statistics/row behavior core and
//! a GPUI render adapter. The legacy aggregate helpers at the bottom predate the
//! deepen pass and are retained because the neighboring `u055b` unit imports
//! them while its own locale/table migration is independently owned.

pub mod format;
pub mod interactions;
pub mod logic;
pub mod model;
pub mod projection;
pub mod rows;
pub mod totals;
pub mod tree;
pub mod view;

pub use format::*;
pub use interactions::*;
pub use logic::*;
pub use model::*;
pub use projection::*;
pub use rows::*;
pub use totals::*;
pub use tree::*;
pub use view::*;

use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap as LegacyMap;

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
    pub models: LegacyMap<String, TokenTotals>,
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

/// Fold legacy session events in exact arrival order. This compatibility API is
/// not part of the StatsTable oracle but is preserved for the existing sibling
/// migration unit.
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

/// Legacy compact integer token formatter retained for `u055b`.
pub fn format_tokens_legacy(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

/// Compatibility alias used by the existing sibling table unit.
pub fn format_token_count(value: u64) -> String {
    format_tokens_legacy(value)
}

pub fn format_cost(value: f64) -> String {
    format!("${value:.4}")
}

pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
