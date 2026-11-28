//! Statistics conversation target: event folding, aggregation, definitions,
//! compaction rows, non-step event rows, and the native view adapter surface.

pub mod aggregate;
pub mod compaction;
pub mod contract;
pub mod controller;
pub mod definition;
pub mod event;
pub mod fold;
pub mod format;
pub mod locale;
pub mod plugin;
pub mod snapshot_builder;
pub mod table;
pub mod text;
pub mod usage;
pub mod view;

pub use aggregate::{
    ContextMode, SessionStatsProjectionLike, StatsTotals, TokenUsageProjectionLike,
    aggregate_totals, aggregate_turn, build_turns, totals_from_projections, turn_context,
};
pub use compaction::{
    compaction_event_id, compaction_metrics, fold_compaction, new_compaction_state,
};
pub use contract::*;
pub use controller::ControllerStatsSession;
pub use definition::{
    END_KIND, EVENT_KIND, PROMPT_KIND, STAT_DEFINITIONS, STEP_KIND, StatsDefinitionRegistry,
    TARGET, register_stats_definitions,
};
pub use event::{event_metrics, location_turn_step};
pub use fold::{
    CALL_LIMIT, fallback_state, fold_event, is_code_mode, new_state, prompt_of, step_metrics,
    tool_span_union, trigger_sender_of,
};
pub use format::*;
pub use plugin::*;
pub use snapshot_builder::*;
pub use table::*;
pub use usage::{
    cache_hit_rate, cache_read_tokens, cache_write_tokens, context_tokens, is_number, output_tokens,
};
pub use view::*;
