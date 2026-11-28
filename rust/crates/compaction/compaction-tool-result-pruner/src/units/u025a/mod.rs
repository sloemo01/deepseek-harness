//! Migration unit `u025a`: replay-safe, model-free tool-result pruning.
//!
//! Ports `@deepseek-ai/dsh-compaction-tool-result-pruner` (see
//! `packages/compaction/compaction-tool-result-pruner` in the TypeScript
//! oracle): character-budget configuration resolution, deterministic
//! head/middle/tail content pruning measured in Unicode code points, and the
//! stable-surface pruning pass with its shadow-price metering protocol.

pub mod config;
pub mod facade;
pub mod pruner;
pub mod types;

pub use config::{DEFAULTS, PRUNE_MARKER, code_point_length, resolve_config, resolve_config_json};
pub use facade::{ShadowPriceData, ShadowedRange, ToolResultPruneSession, ToolResultSurfaceEvent};
pub use pruner::ToolResultPruner;
pub use types::{PruneResult, PrunedEntry, ResolvedConfig, ToolResultPruneConfig};

#[cfg(test)]
mod tests;
