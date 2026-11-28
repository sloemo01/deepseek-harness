//! Window totals for the statistics table, ported from `stats-aggregate.ts`.

use super::model::{StatsTotals, StatsTurnMetrics, finite};

/// Aggregate the loaded turns into one totals row.
///
/// The context column is always the cumulative step context of the loaded
/// window; cache fields are token-weighted across turns that measured them.
pub fn aggregate_totals(turns: &[StatsTurnMetrics]) -> StatsTotals {
    let mut step_count = 0_u64;
    let mut output_sum = 0.0;
    let mut output_measured = false;
    let mut read = 0.0;
    let mut write = 0.0;
    let mut context_sum = 0.0;
    let mut cache_measured = false;
    let mut ttft_sum = 0.0;
    let mut ttft_measured = false;
    let mut ttft_pending = 0_u64;
    let mut model_sum = 0.0;
    let mut model_measured = false;
    let mut model_pending = 0_u64;
    let mut decode_sum = 0.0;
    let mut tool_sum = 0.0;
    let mut tool_measured = false;
    let mut tool_pending = 0_u64;
    let mut tool_wall_sum = 0.0;
    let mut tool_wall_measured = false;
    let mut wall_sum = 0.0;
    let mut wall_measured = false;

    for turn in turns {
        step_count += turn.steps.len() as u64;
        if let Some(output) = finite(turn.output) {
            output_sum += output;
            output_measured = true;
        }
        if let (Some(cache_read), Some(cache_context)) =
            (finite(turn.cache_read), finite(turn.cache_context))
        {
            read += cache_read;
            write += finite(turn.cache_write).unwrap_or(0.0);
            context_sum += cache_context;
            cache_measured = true;
        }
        if let Some(ttft) = finite(turn.ttft) {
            ttft_sum += ttft;
            ttft_measured = true;
        }
        ttft_pending += turn.ttft_pending;
        if let Some(model) = finite(turn.model) {
            model_sum += model;
            model_measured = true;
        }
        model_pending += turn.model_pending;
        if let Some(decode) = finite(turn.decode) {
            decode_sum += decode;
        }
        if let Some(tool) = finite(turn.tool) {
            tool_sum += tool;
            tool_measured = true;
        }
        tool_pending += turn.tool_pending;
        if let Some(tool_wall) = finite(turn.tool_wall) {
            tool_wall_sum += tool_wall;
            tool_wall_measured = true;
        }
        if let Some(wall) = finite(turn.wall) {
            wall_sum += wall;
            wall_measured = true;
        }
    }

    let mut cumulative = 0.0;
    let mut cumulative_measured = false;
    for turn in turns {
        for step in &turn.steps {
            if let Some(context) = finite(step.context) {
                cumulative += context;
                cumulative_measured = true;
            }
        }
    }

    StatsTotals {
        turn_count: turns.len() as u64,
        step_count,
        context: cumulative_measured.then_some(cumulative),
        output: output_measured.then_some(output_sum),
        cache_hit: if cache_measured && context_sum > 0.0 {
            Some((read / context_sum).min(1.0))
        } else {
            None
        },
        cache_read: cache_measured.then_some(read),
        cache_write: cache_measured.then_some(write),
        cache_context: cache_measured.then_some(context_sum),
        ttft: ttft_measured.then_some(ttft_sum),
        ttft_pending: if ttft_measured { ttft_pending } else { 0 },
        model: model_measured.then_some(model_sum),
        model_pending,
        tps: if output_measured && decode_sum > 0.0 && output_sum > 0.0 {
            Some(output_sum / (decode_sum / 1_000.0))
        } else {
            None
        },
        tool: tool_measured.then_some(tool_sum),
        tool_pending,
        tool_wall: tool_wall_measured.then_some(tool_wall_sum),
        wall: wall_measured.then_some(wall_sum),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u055a::model::StatsStepMetrics;

    #[test]
    fn totals_follow_the_window_and_weight_cache_by_prompt_tokens() {
        let turn = StatsTurnMetrics {
            turn: 1,
            steps: vec![
                StatsStepMetrics {
                    turn: 1,
                    step: 1,
                    context: Some(100.0),
                    ..Default::default()
                },
                StatsStepMetrics {
                    turn: 1,
                    step: 2,
                    context: Some(200.0),
                    ..Default::default()
                },
            ],
            output: Some(40.0),
            cache_read: Some(150.0),
            cache_write: Some(25.0),
            cache_context: Some(300.0),
            ttft: Some(20.0),
            ttft_pending: 1,
            model: Some(80.0),
            decode: Some(40.0),
            tool: Some(10.0),
            tool_wall: Some(8.0),
            wall: Some(120.0),
            ..Default::default()
        };
        let totals = aggregate_totals(&[turn]);
        assert_eq!(totals.turn_count, 1);
        assert_eq!(totals.step_count, 2);
        assert_eq!(totals.context, Some(300.0));
        assert_eq!(totals.output, Some(40.0));
        assert_eq!(totals.cache_hit, Some(0.5));
        assert_eq!(totals.cache_read, Some(150.0));
        assert_eq!(totals.ttft, Some(20.0));
        assert_eq!(totals.ttft_pending, 1);
        assert_eq!(totals.model, Some(80.0));
        assert_eq!(totals.tps, Some(1_000.0));
        assert_eq!(totals.tool, Some(10.0));
        assert_eq!(totals.tool_wall, Some(8.0));
        assert_eq!(totals.wall, Some(120.0));
    }
}
