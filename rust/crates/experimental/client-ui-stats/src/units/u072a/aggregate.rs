//! Turn aggregation over the step metrics a window holds.

use std::collections::BTreeMap;

use indexmap::IndexMap;

use super::contract::{
    StatsCall, StatsCompactionMetrics, StatsContribution, StatsEventMetrics, StatsStepMetrics,
    StatsToolCount, StatsTurnMetrics, StatsViewNode,
};
use super::fold::{CALL_LIMIT, is_code_mode, tool_span_union};
use super::usage::is_number;

/// Total ordering wrapper for finite turn numbers in ordered maps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OrderedF64(f64);
impl Eq for OrderedF64 {}
impl PartialOrd for OrderedF64 {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for OrderedF64 {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The trigger that opened one turn, kept from the highest-priority source.
#[derive(Clone, Debug, PartialEq)]
struct TurnTrigger {
    text: String,
    images: Vec<super::contract::ImageAttachmentRef>,
    source: String,
    sender: Option<String>,
}

/// Human prompts outrank automation context; ties keep the first message.
fn trigger_rank(source: &str) -> u32 {
    match source {
        "user" => 4,
        "team-message" => 3,
        "agent-message" | "subagent-settled" => 2,
        "goal" | "schedule" | "webhook" | "tool-jobs" | "cordis-host-runner" => 1,
        _ => 0,
    }
}

/// Context measured last in the turn: steps without usage keep the previous value.
fn last_context(steps: &[StatsStepMetrics]) -> Option<f64> {
    let mut context = None;
    for step in steps {
        if is_number(step.context) {
            context = step.context;
        }
    }
    context
}

/// Token-weighted cache level of the turn.
fn turn_cache(steps: &[StatsStepMetrics]) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let mut read = 0.0;
    let mut write = 0.0;
    let mut context = 0.0;
    let mut measured = false;
    for step in steps {
        if !is_number(step.cache_read) || !is_number(step.context) {
            continue;
        }
        read += step.cache_read.unwrap_or(0.0);
        write += step.cache_write.unwrap_or(0.0);
        context += step.context.unwrap_or(0.0);
        measured = true;
    }
    let rate = if measured && context > 0.0 {
        Some((read / context).min(1.0))
    } else {
        None
    };
    (
        rate,
        measured.then_some(read),
        measured.then_some(write),
        measured.then_some(context),
    )
}

/// Tool tallies by descending count; ties keep call order.
fn tally_calls(calls: &[StatsCall]) -> Vec<StatsToolCount> {
    let mut counts = IndexMap::<String, f64>::new();
    for call in calls {
        if let Some(name) = call.name.as_ref() {
            *counts.entry(name.clone()).or_insert(0.0) += 1.0;
        }
    }
    let mut list: Vec<StatsToolCount> = counts
        .into_iter()
        .map(|(name, count)| StatsToolCount { name, count })
        .collect();
    list.sort_by(|left, right| right.count.total_cmp(&left.count));
    list
}

/// Merge Code-Mode dispatches of one step into its row.
fn merge_inner_calls(
    step: &StatsStepMetrics,
    inner: &[(f64, f64, Vec<StatsCall>)],
) -> StatsStepMetrics {
    if inner.is_empty() {
        return step.clone();
    }
    let inner_calls: Vec<StatsCall> = inner
        .iter()
        .flat_map(|(_, _, calls)| calls.iter().cloned())
        .collect();
    let mut calls: Vec<StatsCall> = step
        .calls
        .iter()
        .filter(|call| !is_code_mode(call.name.as_deref()))
        .cloned()
        .chain(inner_calls.iter().cloned())
        .collect();
    calls.sort_by(|left, right| left.seq.total_cmp(&right.seq));
    calls.truncate(CALL_LIMIT);
    let chars: f64 = calls.iter().filter_map(|call| call.chars).sum();
    let mut merged = step.clone();
    merged.tools = tally_calls(&calls);
    merged.tool_output = Some(chars);
    merged.tool_wall = tool_span_union(&calls);
    merged.tool_errors =
        step.tool_errors + inner_calls.iter().filter(|call| call.error).count() as f64;
    merged.calls = calls;
    merged
}

/// Aggregate one turn's steps into the row values the table shows.
pub fn aggregate_turn(turn: f64, steps: Vec<StatsStepMetrics>) -> StatsTurnMetrics {
    let mut ttft_sum = 0.0;
    let mut ttft_unknown = 0.0;
    let mut model_sum = 0.0;
    let mut model_unknown = 0.0;
    let mut decode_sum = 0.0;
    let mut decode_unknown = 0.0;
    let mut output_sum = 0.0;
    let mut output_unknown = 0.0;
    let mut tool_sum = 0.0;
    let mut tool_pairable = 0.0;
    let mut tool_pending = 0.0;
    let mut tool_wall_sum = 0.0;
    let mut tool_wall_measured = false;
    let mut tools = IndexMap::<String, f64>::new();
    for step in &steps {
        for item in &step.tools {
            *tools.entry(item.name.clone()).or_insert(0.0) += item.count;
        }
        if is_number(step.ttft) {
            ttft_sum += step.ttft.unwrap_or(0.0);
        } else {
            ttft_unknown += 1.0;
        }
        if is_number(step.model) {
            model_sum += step.model.unwrap_or(0.0);
        } else {
            model_unknown += 1.0;
        }
        if is_number(step.decode) {
            decode_sum += step.decode.unwrap_or(0.0);
        } else {
            decode_unknown += 1.0;
        }
        if is_number(step.output) {
            output_sum += step.output.unwrap_or(0.0);
        } else {
            output_unknown += 1.0;
        }
        if is_number(step.tool) {
            tool_sum += step.tool.unwrap_or(0.0);
            tool_pairable += 1.0;
        }
        if is_number(step.tool_wall) {
            tool_wall_sum += step.tool_wall.unwrap_or(0.0);
            tool_wall_measured = true;
        }
        tool_pending += step.tool_pending;
    }
    let first = steps.first();
    let last = steps.last();
    let wall = match (first, last) {
        (Some(first), Some(last))
            if !last.running && is_number(first.start_time) && is_number(last.end_time) =>
        {
            Some((last.end_time.unwrap_or(0.0) - first.start_time.unwrap_or(0.0)).max(0.0))
        }
        _ => None,
    };
    let mut answer = None;
    let mut retries = 0.0;
    let mut tool_errors = 0.0;
    let mut tool_output = 0.0;
    let mut last_step_wall = None;
    for step in &steps {
        if step.answer.is_some() {
            answer = step.answer.clone();
        }
        retries += step.retries;
        tool_errors += step.tool_errors;
        if is_number(step.tool_output) {
            tool_output += step.tool_output.unwrap_or(0.0);
        }
        if is_number(step.wall) {
            last_step_wall = step.wall;
        }
    }
    let (cache_rate, cache_read, cache_write, cache_context) = turn_cache(&steps);
    let all = steps.len() as f64;
    let context = last_context(&steps);
    let start_time = first.and_then(|first| first.start_time.filter(|value| value.is_finite()));
    let running = last.is_some_and(|last| last.running);
    let interrupted = steps.iter().any(|step| step.interrupted);
    let aborted = steps.iter().any(|step| step.aborted);
    let mut tool_counts: Vec<StatsToolCount> = tools
        .into_iter()
        .map(|(name, count)| StatsToolCount { name, count })
        .collect();
    tool_counts.sort_by(|left, right| right.count.total_cmp(&left.count));
    StatsTurnMetrics {
        turn,
        steps,
        start_time,
        context,
        ttft: if ttft_unknown == all {
            None
        } else {
            Some(ttft_sum)
        },
        ttft_pending: if ttft_unknown == all {
            0.0
        } else {
            ttft_unknown
        },
        model: if model_unknown == all {
            None
        } else {
            Some(model_sum)
        },
        model_pending: model_unknown,
        decode: if decode_unknown == all {
            None
        } else {
            Some(decode_sum)
        },
        tps: if decode_sum > 0.0 && output_sum > 0.0 {
            Some(output_sum / (decode_sum / 1000.0))
        } else {
            None
        },
        output: if output_unknown == all {
            None
        } else {
            Some(output_sum)
        },
        tool: if tool_pairable == 0.0 {
            None
        } else {
            Some(tool_sum)
        },
        tool_wall: tool_wall_measured.then_some(tool_wall_sum),
        tool_pending: if tool_pairable == 0.0 {
            0.0
        } else {
            tool_pending
        },
        tools: tool_counts,
        cache_hit: cache_rate,
        cache_read,
        cache_write,
        cache_context,
        retries,
        tool_errors,
        tool_output,
        last_step_wall,
        running,
        interrupted,
        aborted,
        wall,
        compactions: Vec::new(),
        events: Vec::new(),
        prompt: None,
        prompt_images: Vec::new(),
        prompt_source: None,
        prompt_sender: None,
        answer,
    }
}

/// A step with no measurement at all: the empty step an interruption appends.
fn is_empty_step(step: &StatsStepMetrics) -> bool {
    step.context.is_none()
        && step.ttft.is_none()
        && step.model.is_none()
        && step.tool.is_none()
        && step.tool_pending == 0.0
        && step.tools.is_empty()
        && (step.wall.is_none() || step.wall == Some(0.0))
}

/// Group published nodes into ordered turns, closing each turn with its markers.
pub fn build_turns(nodes: impl IntoIterator<Item = StatsViewNode>) -> Vec<StatsTurnMetrics> {
    let mut grouped = BTreeMap::<OrderedF64, Vec<StatsStepMetrics>>::new();
    let mut closed_at = BTreeMap::<OrderedF64, f64>::new();
    let mut closed_kind = BTreeMap::<OrderedF64, String>::new();
    let mut prompts = BTreeMap::<OrderedF64, TurnTrigger>::new();
    let mut inner = BTreeMap::<String, Vec<(f64, f64, Vec<StatsCall>)>>::new();
    let mut compactions = BTreeMap::<OrderedF64, Vec<StatsCompactionMetrics>>::new();
    let mut events = BTreeMap::<OrderedF64, Vec<StatsEventMetrics>>::new();

    for node in nodes {
        match node.data {
            StatsContribution::Prompt {
                turn,
                prompt,
                images,
                source,
                sender,
            } => {
                let rank = trigger_rank(&source);
                let replace = match prompts.get(&OrderedF64(turn)) {
                    None => true,
                    Some(previous) => {
                        let previous_rank = trigger_rank(&previous.source);
                        rank > previous_rank
                            || (rank == previous_rank
                                && previous.text.is_empty()
                                && !prompt.as_deref().unwrap_or("").is_empty())
                    }
                };
                if replace {
                    prompts.insert(
                        OrderedF64(turn),
                        TurnTrigger {
                            text: prompt.unwrap_or_default(),
                            images,
                            source,
                            sender,
                        },
                    );
                }
            }
            StatsContribution::End {
                turn,
                close_kind,
                end_time,
            } => {
                if is_number(end_time) {
                    closed_at.insert(OrderedF64(turn), end_time.unwrap_or(0.0));
                }
                if let Some(kind) = close_kind {
                    closed_kind.insert(OrderedF64(turn), kind);
                }
            }
            StatsContribution::Event { metrics } => {
                if is_number(metrics.turn) {
                    events
                        .entry(OrderedF64(metrics.turn.unwrap_or(0.0)))
                        .or_default()
                        .push(metrics);
                }
            }
            StatsContribution::Compaction { metrics } => {
                if is_number(metrics.turn) {
                    compactions
                        .entry(OrderedF64(metrics.turn.unwrap_or(0.0)))
                        .or_default()
                        .push(metrics);
                }
            }
            StatsContribution::Inner { turn, step, calls } => {
                inner
                    .entry(format!("{turn}:{step}"))
                    .or_default()
                    .push((turn, step, calls));
            }
            StatsContribution::Step { metrics } => {
                if is_number(Some(metrics.turn)) {
                    grouped
                        .entry(OrderedF64(metrics.turn))
                        .or_default()
                        .push(metrics);
                }
            }
        }
    }

    let order: Vec<f64> = grouped.keys().map(|key| key.0).collect();
    let mut turns = Vec::new();
    for (index, turn) in order.iter().copied().enumerate() {
        let Some(bucket) = grouped.get(&OrderedF64(turn)) else {
            continue;
        };
        let mut steps = bucket.clone();
        steps.sort_by(|left, right| left.step.total_cmp(&right.step));
        let boundary = prompts.contains_key(&OrderedF64(turn))
            || closed_at.contains_key(&OrderedF64(turn))
            || steps
                .iter()
                .any(|step| step.start_time.is_some() || step.mark.as_deref() == Some("end"));
        if !boundary {
            continue;
        }
        for at in 0..steps.len().saturating_sub(1) {
            if steps[at].running {
                steps[at].running = false;
            }
        }
        let at_close = closed_at.get(&OrderedF64(turn)).copied();
        if at_close.is_some() && steps.len() > 1 && steps.last().is_some_and(is_empty_step) {
            steps.pop();
        }
        if let (Some(close), Some(last)) = (at_close, steps.last().cloned()) {
            if last.end_time.is_none() {
                let index = steps.len() - 1;
                steps[index].end_time = Some(close);
                steps[index].wall = last.start_time.map(|start| (close - start).max(0.0));
                steps[index].running = false;
                steps[index].aborted = true;
            }
        }
        let merged: Vec<StatsStepMetrics> = steps
            .iter()
            .map(|step| {
                let key = format!("{}:{}", turn, step.step);
                let empty = Vec::new();
                let contributions = inner.get(&key).unwrap_or(&empty);
                merge_inner_calls(step, contributions)
            })
            .collect();
        let mut aggregate = aggregate_turn(turn, merged);
        let mut compaction_rows = compactions
            .get(&OrderedF64(turn))
            .cloned()
            .unwrap_or_default();
        compaction_rows.sort_by(|left, right| left.start_time.total_cmp(&right.start_time));
        let mut event_rows = events.get(&OrderedF64(turn)).cloned().unwrap_or_default();
        event_rows.sort_by(|left, right| left.time.total_cmp(&right.time));
        let prompt = prompts.get(&OrderedF64(turn));
        aggregate.compactions = compaction_rows;
        aggregate.events = event_rows;
        aggregate.running = if index < order.len() - 1 || at_close.is_some() {
            false
        } else {
            aggregate.running
        };
        if closed_kind
            .get(&OrderedF64(turn))
            .is_some_and(|kind| kind == "interrupted")
        {
            aggregate.interrupted = true;
        }
        aggregate.prompt = prompt.and_then(|prompt| {
            if prompt.text.is_empty() {
                None
            } else {
                Some(prompt.text.clone())
            }
        });
        aggregate.prompt_images = prompt
            .map(|prompt| prompt.images.clone())
            .unwrap_or_default();
        aggregate.prompt_source = prompt.map(|prompt| prompt.source.clone());
        aggregate.prompt_sender = prompt.and_then(|prompt| prompt.sender.clone());
        turns.push(aggregate);
    }
    turns
}

/// How a turn or window aggregates prompt sizes: final prompt or cumulative processing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextMode {
    Latest,
    Cumulative,
}

/// Totals over the turns loaded in the current window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatsTotals {
    pub turn_count: f64,
    pub step_count: f64,
    pub context: Option<f64>,
    pub output: Option<f64>,
    pub cache_hit: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_context: Option<f64>,
    pub ttft: Option<f64>,
    pub ttft_pending: f64,
    pub model: Option<f64>,
    pub model_pending: f64,
    pub tps: Option<f64>,
    pub tool: Option<f64>,
    pub tool_pending: f64,
    pub tool_wall: Option<f64>,
    pub wall: Option<f64>,
}

/// Context of one turn under the selected basis.
pub fn turn_context(turn: &StatsTurnMetrics, mode: ContextMode) -> Option<f64> {
    if mode == ContextMode::Latest {
        return turn.context;
    }
    let mut sum = 0.0;
    let mut measured = false;
    for step in &turn.steps {
        if !is_number(step.context) {
            continue;
        }
        sum += step.context.unwrap_or(0.0);
        measured = true;
    }
    measured.then_some(sum)
}

/// Aggregate the loaded turns into one totals row.
pub fn aggregate_totals(turns: &[StatsTurnMetrics]) -> StatsTotals {
    let mut step_count = 0.0;
    let mut output_sum = 0.0;
    let mut output_measured = false;
    let mut read = 0.0;
    let mut write = 0.0;
    let mut context_sum = 0.0;
    let mut cache_measured = false;
    let mut ttft_sum = 0.0;
    let mut ttft_measured = false;
    let mut ttft_pending = 0.0;
    let mut model_sum = 0.0;
    let mut model_measured = false;
    let mut model_pending = 0.0;
    let mut decode_sum = 0.0;
    let mut tool_sum = 0.0;
    let mut tool_measured = false;
    let mut tool_pending = 0.0;
    let mut tool_wall_sum = 0.0;
    let mut tool_wall_measured = false;
    let mut wall_sum = 0.0;
    let mut wall_measured = false;
    for turn in turns {
        step_count += turn.steps.len() as f64;
        if is_number(turn.output) {
            output_sum += turn.output.unwrap_or(0.0);
            output_measured = true;
        }
        if is_number(turn.cache_read) && is_number(turn.cache_context) {
            read += turn.cache_read.unwrap_or(0.0);
            write += turn.cache_write.unwrap_or(0.0);
            context_sum += turn.cache_context.unwrap_or(0.0);
            cache_measured = true;
        }
        if is_number(turn.ttft) {
            ttft_sum += turn.ttft.unwrap_or(0.0);
            ttft_measured = true;
        }
        ttft_pending += turn.ttft_pending;
        if is_number(turn.model) {
            model_sum += turn.model.unwrap_or(0.0);
            model_measured = true;
        }
        model_pending += turn.model_pending;
        if is_number(turn.decode) {
            decode_sum += turn.decode.unwrap_or(0.0);
        }
        if is_number(turn.tool) {
            tool_sum += turn.tool.unwrap_or(0.0);
            tool_measured = true;
        }
        tool_pending += turn.tool_pending;
        if is_number(turn.tool_wall) {
            tool_wall_sum += turn.tool_wall.unwrap_or(0.0);
            tool_wall_measured = true;
        }
        if is_number(turn.wall) {
            wall_sum += turn.wall.unwrap_or(0.0);
            wall_measured = true;
        }
    }
    let mut cumulative = 0.0;
    let mut cumulative_measured = false;
    for turn in turns {
        for step in &turn.steps {
            if !is_number(step.context) {
                continue;
            }
            cumulative += step.context.unwrap_or(0.0);
            cumulative_measured = true;
        }
    }
    StatsTotals {
        turn_count: turns.len() as f64,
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
        ttft_pending: if ttft_measured { ttft_pending } else { 0.0 },
        model: model_measured.then_some(model_sum),
        model_pending,
        tps: if output_measured && decode_sum > 0.0 && output_sum > 0.0 {
            Some(output_sum / (decode_sum / 1000.0))
        } else {
            None
        },
        tool: tool_measured.then_some(tool_sum),
        tool_pending,
        tool_wall: tool_wall_measured.then_some(tool_wall_sum),
        wall: wall_measured.then_some(wall_sum),
    }
}

/// Narrow native facade for the whole-session stats projection owned by the
/// session-stats lane. Field names mirror its published projection exactly.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatsProjectionLike {
    pub turns: f64,
    pub steps: f64,
    pub llm_ms: f64,
    pub tool_ms: f64,
    pub ttft_steps: f64,
    pub ttft_ms: f64,
    pub decode_ms: f64,
    pub decode_tokens: f64,
}

/// Narrow native facade for the whole-session token usage projection owned by
/// the token-meter lane.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageProjectionLike {
    pub uncached_input_tokens: f64,
    pub cache_read_tokens: f64,
    pub cache_write_tokens: f64,
    pub output_tokens: f64,
}

/// Map whole-session stats and token-usage projections onto the totals row.
/// Unlike the paged turn aggregate this survives client paging.
pub fn totals_from_projections(
    stats: Option<&SessionStatsProjectionLike>,
    usage: Option<&TokenUsageProjectionLike>,
) -> Option<StatsTotals> {
    let (stats, usage) = (stats?, usage?);
    let context = usage.uncached_input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    let active = if stats.steps == 0.0 {
        None
    } else {
        Some(stats.llm_ms + stats.tool_ms)
    };
    Some(StatsTotals {
        turn_count: stats.turns,
        step_count: stats.steps,
        context: (stats.steps != 0.0).then_some(context),
        output: (stats.steps != 0.0).then_some(usage.output_tokens),
        cache_hit: (context > 0.0).then_some((usage.cache_read_tokens / context).min(1.0)),
        cache_read: (stats.steps != 0.0).then_some(usage.cache_read_tokens),
        cache_write: (stats.steps != 0.0).then_some(usage.cache_write_tokens),
        cache_context: (stats.steps != 0.0).then_some(context),
        ttft: (stats.ttft_steps != 0.0).then_some(stats.ttft_ms),
        ttft_pending: 0.0,
        model: (stats.steps != 0.0).then_some(stats.llm_ms),
        model_pending: 0.0,
        tps: (stats.steps > 0.0 && stats.decode_ms > 0.0)
            .then_some(stats.decode_tokens / (stats.decode_ms / 1_000.0)),
        tool: (stats.steps != 0.0).then_some(stats.tool_ms),
        tool_pending: 0.0,
        tool_wall: (stats.steps != 0.0).then_some(stats.tool_ms),
        wall: active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u072a::contract::{ConversationLocation, StatsContribution};

    fn metrics(turn: f64, step: f64) -> StatsStepMetrics {
        StatsStepMetrics {
            turn,
            step,
            tool_output: Some(0.0),
            ..Default::default()
        }
    }

    #[test]
    fn empty_turn_invents_no_values() {
        let turn = aggregate_turn(9.0, Vec::new());
        assert_eq!(turn.turn, 9.0);
        assert_eq!(turn.context, None);
        assert_eq!(turn.ttft, None);
        assert_eq!(turn.tool_pending, 0.0);
        assert!(!turn.running);
    }

    #[test]
    fn partial_coverage_is_lower_bound() {
        let mut measured = metrics(1.0, 1.0);
        measured.start_time = Some(1000.0);
        measured.ttft = Some(100.0);
        measured.model = Some(400.0);
        measured.decode = Some(300.0);
        measured.output = Some(40.0);
        measured.tool = Some(200.0);
        let mut unknown = metrics(1.0, 2.0);
        unknown.tool_pending = 2.0;
        let turn = aggregate_turn(3.0, vec![measured, unknown]);
        assert_eq!(turn.ttft, Some(100.0));
        assert_eq!(turn.ttft_pending, 1.0);
        assert_eq!(turn.model_pending, 1.0);
        assert_eq!(turn.tool, Some(200.0));
        assert_eq!(turn.tool_pending, 2.0);
    }

    #[test]
    fn cache_is_token_weighted() {
        let mut first = metrics(1.0, 1.0);
        first.context = Some(100.0);
        first.cache_read = Some(20.0);
        first.cache_write = Some(5.0);
        let mut second = metrics(1.0, 2.0);
        second.context = Some(200.0);
        second.cache_read = Some(100.0);
        second.cache_write = Some(6.0);
        let turn = aggregate_turn(4.0, vec![first, second]);
        assert_eq!(turn.cache_read, Some(120.0));
        assert_eq!(turn.cache_write, Some(11.0));
        assert!((turn.cache_hit.unwrap() - 120.0 / 300.0).abs() < 1e-12);
    }

    #[test]
    fn build_turns_merges_prompt_end_events_and_inner_calls() {
        let mut step = metrics(2.0, 1.0);
        step.start_time = Some(10.0);
        step.running = true;
        let root = StatsCall {
            call_id: "root".into(),
            seq: 1.0,
            name: Some("run_code".into()),
            ..Default::default()
        };
        step.calls = vec![root];
        let inner = StatsCall {
            call_id: "sub".into(),
            seq: 2.0,
            name: Some("read".into()),
            chars: Some(4.0),
            error: true,
            ..Default::default()
        };
        let nodes = vec![
            StatsViewNode {
                key: "s".into(),
                kind: "stats-step".into(),
                id: "2:1".into(),
                target: "stats".into(),
                anchor_seq: 1.0,
                location: ConversationLocation::Unresolved,
                data: StatsContribution::Step { metrics: step },
            },
            StatsViewNode {
                key: "i".into(),
                kind: "stats-code-mode".into(),
                id: "code".into(),
                target: "stats".into(),
                anchor_seq: 2.0,
                location: ConversationLocation::Unresolved,
                data: StatsContribution::Inner {
                    turn: 2.0,
                    step: 1.0,
                    calls: vec![inner],
                },
            },
            StatsViewNode {
                key: "p".into(),
                kind: "stats-prompt".into(),
                id: "p".into(),
                target: "stats".into(),
                anchor_seq: 0.0,
                location: ConversationLocation::Unresolved,
                data: StatsContribution::Prompt {
                    turn: 2.0,
                    prompt: Some("question".into()),
                    images: vec![],
                    source: "user".into(),
                    sender: None,
                },
            },
            StatsViewNode {
                key: "e".into(),
                kind: "stats-turn-end".into(),
                id: "e".into(),
                target: "stats".into(),
                anchor_seq: 3.0,
                location: ConversationLocation::Unresolved,
                data: StatsContribution::End {
                    turn: 2.0,
                    close_kind: Some("interrupted".into()),
                    end_time: Some(50.0),
                },
            },
        ];
        let turns = build_turns(nodes);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].prompt.as_deref(), Some("question"));
        assert!(!turns[0].running);
        assert!(turns[0].interrupted);
        assert_eq!(turns[0].steps[0].calls.len(), 1);
        assert_eq!(turns[0].steps[0].calls[0].name.as_deref(), Some("read"));
        assert_eq!(turns[0].steps[0].tool_output, Some(4.0));
    }

    #[test]
    fn whole_session_projection_totals_use_complete_log() {
        let stats = SessionStatsProjectionLike {
            turns: 4.0,
            steps: 8.0,
            llm_ms: 1_000.0,
            tool_ms: 250.0,
            ttft_steps: 5.0,
            ttft_ms: 300.0,
            decode_ms: 2_000.0,
            decode_tokens: 100.0,
        };
        let usage = TokenUsageProjectionLike {
            uncached_input_tokens: 100.0,
            cache_read_tokens: 60.0,
            cache_write_tokens: 40.0,
            output_tokens: 20.0,
        };
        let totals = totals_from_projections(Some(&stats), Some(&usage)).unwrap();
        assert_eq!(totals.turn_count, 4.0);
        assert_eq!(totals.context, Some(200.0));
        assert_eq!(totals.cache_hit, Some(0.3));
        assert_eq!(totals.tps, Some(50.0));
        assert_eq!(totals.wall, Some(1_250.0));
        assert!(totals_from_projections(Some(&stats), None).is_none());
    }
}
