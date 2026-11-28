//! Whole-session totals from the host projections that survive client paging.
//! Mirrors `stats-totals.ts`.

use crate::units::u072b::contract::{SessionStatsProjection, StatsTotals, TokenUsageProjection};

/// Map the whole-session stats and token-usage projections onto the totals row.
/// Returns totals over the complete session, or null while either projection is absent.
pub fn totals_from_projections(
    stats: Option<&SessionStatsProjection>,
    usage: Option<&TokenUsageProjection>,
) -> Option<StatsTotals> {
    let (stats, usage) = (stats?, usage?);
    let context = usage.uncached_input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    let active = if stats.steps == 0 {
        None
    } else {
        Some(stats.llm_ms + stats.tool_ms)
    };
    let has_steps = stats.steps != 0;
    Some(StatsTotals {
        turn_count: stats.turns,
        step_count: stats.steps,
        context: if has_steps { Some(context) } else { None },
        output: if has_steps {
            Some(usage.output_tokens)
        } else {
            None
        },
        cache_hit: if context > 0.0 {
            Some((usage.cache_read_tokens / context).min(1.0))
        } else {
            None
        },
        cache_read: if has_steps {
            Some(usage.cache_read_tokens)
        } else {
            None
        },
        cache_write: if has_steps {
            Some(usage.cache_write_tokens)
        } else {
            None
        },
        cache_context: if has_steps { Some(context) } else { None },
        ttft: if stats.ttft_steps == 0 {
            None
        } else {
            Some(stats.ttft_ms)
        },
        ttft_pending: 0,
        model: if has_steps { Some(stats.llm_ms) } else { None },
        model_pending: 0,
        tps: if stats.steps > 0 && stats.decode_ms > 0.0 {
            Some(stats.decode_tokens / (stats.decode_ms / 1_000.0))
        } else {
            None
        },
        tool: if has_steps { Some(stats.tool_ms) } else { None },
        tool_pending: 0,
        tool_wall: if has_steps { Some(stats.tool_ms) } else { None },
        // Whole-session wall is not projected yet; model + tool is the documented substitute.
        wall: active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats() -> SessionStatsProjection {
        SessionStatsProjection {
            turns: 2,
            steps: 3,
            llm_ms: 1_000.0,
            tool_ms: 500.0,
            ttft_ms: 300.0,
            ttft_steps: 2,
            decode_ms: 4_000.0,
            decode_tokens: 200.0,
        }
    }

    fn usage() -> TokenUsageProjection {
        TokenUsageProjection {
            uncached_input_tokens: 100.0,
            output_tokens: 200.0,
            cache_read_tokens: 150.0,
            cache_write_tokens: 50.0,
        }
    }

    #[test]
    fn absent_projections_yield_no_totals() {
        assert_eq!(totals_from_projections(None, Some(&usage())), None);
        assert_eq!(totals_from_projections(Some(&stats()), None), None);
        assert_eq!(totals_from_projections(None, None), None);
    }

    #[test]
    fn totals_map_projection_fields() {
        let totals = totals_from_projections(Some(&stats()), Some(&usage()))
            .expect("both projections present");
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
    fn zero_steps_null_measured_fields() {
        let mut empty = stats();
        empty.steps = 0;
        empty.ttft_steps = 0;
        let totals = totals_from_projections(Some(&empty), Some(&usage()))
            .expect("both projections present");
        assert_eq!(totals.step_count, 0);
        assert_eq!(totals.context, None);
        assert_eq!(totals.output, None);
        assert_eq!(totals.ttft, None);
        assert_eq!(totals.model, None);
        assert_eq!(totals.tool, None);
        assert_eq!(totals.wall, None);
        assert_eq!(totals.tps, None);
        // cacheHit depends only on the token projection, not the step count.
        assert_eq!(totals.cache_hit, Some(0.5));
    }
}
