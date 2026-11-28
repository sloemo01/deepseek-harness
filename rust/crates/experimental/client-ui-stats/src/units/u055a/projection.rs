//! Typed connection to the real `sessionStats` and `tokenUsage` projections.
//!
//! The table rows consume the paged conversation statistics snapshot, but the
//! totals switch must survive paging exactly like the TypeScript view. These
//! adapters read the host projection registry's wire snapshot and deserialize
//! the two owning crates' public projection types; no parallel or invented
//! projection shape is used.

use super::model::StatsTotals;
use dsh_llm_token_meter::units::u090b::TokenUsageProjection;
use dsh_session_session_projection::units::u038a::ProjectionSnapshot;
use dsh_session_session_stats::units::u028c::SessionStatsProjection;

/// The real whole-log projection values consumed by the Statistics view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StatsProjectionValues {
    pub session_stats: Option<SessionStatsProjection>,
    pub token_usage: Option<TokenUsageProjection>,
}

impl StatsProjectionValues {
    /// Read the typed values published in one consistent projection-registry cut.
    ///
    /// A missing or malformed key remains absent, matching the oracle's
    /// `undefined` projection case; `totals_from_projections` then falls back
    /// to the loaded window rather than inventing partial whole-log totals.
    pub fn from_projection_snapshot(snapshot: &ProjectionSnapshot) -> Self {
        Self {
            session_stats: snapshot
                .values
                .get(dsh_session_session_stats::units::u028c::SESSION_STATS_PROJECTION_KEY)
                .and_then(|value| dsh_prelude::serde_json::from_value(value.clone()).ok()),
            token_usage: snapshot
                .values
                .get(dsh_llm_token_meter::units::u090b::TokenUsageProjectionDefinition::KEY)
                .and_then(|value| dsh_prelude::serde_json::from_value(value.clone()).ok()),
        }
    }

    /// Map the whole-session stats and token-usage projections onto the totals row.
    pub fn totals(&self) -> Option<StatsTotals> {
        totals_from_projections(self.session_stats.as_ref(), self.token_usage.as_ref())
    }
}

/// Map the real whole-session projections onto the totals row.
///
/// This is the typed Rust counterpart of `totalsFromProjections`; integer wire
/// counts are widened to the table's floating-point milliseconds/token display
/// domain without changing their values.
pub fn totals_from_projections(
    stats: Option<&SessionStatsProjection>,
    usage: Option<&TokenUsageProjection>,
) -> Option<StatsTotals> {
    let (stats, usage) = (stats?, usage?);
    let context =
        (usage.uncached_input_tokens + usage.cache_read_tokens + usage.cache_write_tokens) as f64;
    let has_steps = stats.steps != 0;
    let active = has_steps.then_some((stats.llm_ms + stats.tool_ms) as f64);
    Some(StatsTotals {
        turn_count: stats.turns,
        step_count: stats.steps,
        context: has_steps.then_some(context),
        output: has_steps.then_some(usage.output_tokens as f64),
        cache_hit: if context > 0.0 {
            Some((usage.cache_read_tokens as f64 / context).min(1.0))
        } else {
            None
        },
        cache_read: has_steps.then_some(usage.cache_read_tokens as f64),
        cache_write: has_steps.then_some(usage.cache_write_tokens as f64),
        cache_context: has_steps.then_some(context),
        ttft: if stats.ttft_steps == 0 {
            None
        } else {
            Some(stats.ttft_ms as f64)
        },
        ttft_pending: 0,
        model: has_steps.then_some(stats.llm_ms as f64),
        model_pending: 0,
        tps: if stats.steps > 0 && stats.decode_ms > 0 {
            Some(stats.decode_tokens as f64 / (stats.decode_ms as f64 / 1_000.0))
        } else {
            None
        },
        tool: has_steps.then_some(stats.tool_ms as f64),
        tool_pending: 0,
        tool_wall: has_steps.then_some(stats.tool_ms as f64),
        // Whole-session wall is not projected yet; model + tool is the documented substitute.
        wall: active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn stats() -> SessionStatsProjection {
        SessionStatsProjection {
            turns: 2,
            steps: 3,
            llm_ms: 1_000,
            tool_ms: 500,
            ttft_ms: 300,
            ttft_steps: 2,
            decode_ms: 4_000,
            decode_tokens: 200,
        }
    }

    fn usage() -> TokenUsageProjection {
        TokenUsageProjection {
            uncached_input_tokens: 100,
            output_tokens: 200,
            cache_read_tokens: 150,
            cache_write_tokens: 50,
        }
    }

    #[test]
    fn totals_map_real_projection_fields() {
        let totals = totals_from_projections(Some(&stats()), Some(&usage())).expect("totals");
        assert_eq!(totals.turn_count, 2);
        assert_eq!(totals.step_count, 3);
        assert_eq!(totals.context, Some(300.0));
        assert_eq!(totals.output, Some(200.0));
        assert_eq!(totals.cache_hit, Some(0.5));
        assert_eq!(totals.ttft, Some(300.0));
        assert_eq!(totals.model, Some(1_000.0));
        assert_eq!(totals.tps, Some(50.0));
        assert_eq!(totals.tool, Some(500.0));
        assert_eq!(totals.wall, Some(1_500.0));
    }

    #[test]
    fn projection_snapshot_deserializes_real_wire_keys() {
        let mut values = BTreeMap::new();
        values.insert(
            "sessionStats".to_string(),
            dsh_prelude::serde_json::to_value(stats()).expect("stats json"),
        );
        values.insert(
            "tokenUsage".to_string(),
            dsh_prelude::serde_json::to_value(usage()).expect("usage json"),
        );
        let snapshot = ProjectionSnapshot {
            as_of_seq: 9,
            values,
        };
        let projections = StatsProjectionValues::from_projection_snapshot(&snapshot);
        assert_eq!(projections.session_stats, Some(stats()));
        assert_eq!(projections.token_usage, Some(usage()));
        assert!(projections.totals().is_some());
    }

    #[test]
    fn missing_projection_yields_no_full_totals() {
        assert_eq!(totals_from_projections(None, Some(&usage())), None);
        assert_eq!(totals_from_projections(Some(&stats()), None), None);
    }
}
