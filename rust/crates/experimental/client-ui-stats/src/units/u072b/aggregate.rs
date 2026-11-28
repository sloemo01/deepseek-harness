//! Turn aggregation over the step metrics a window holds.
//!
//! Ports the `aggregateTurn`/`buildTurns` half of `stats-aggregate.ts` that
//! `stats-snapshot-builder.ts` consumes. This is a transitional in-unit copy:
//! the canonical home of the aggregation is the sibling unit owning
//! `stats-aggregate.ts`, and integration should reconcile the two.

use std::collections::BTreeMap;

use crate::units::u072b::contract::{
    StatsCall, StatsContribution, StatsStepMetrics, StatsToolCount, StatsTurnMetrics, StatsViewNode,
};
use crate::units::u072b::fold::{CALL_LIMIT, is_code_mode, tool_span_union};
use crate::units::u072b::usage::is_number;

/// Human prompts outrank automation context; ties keep the first message.
fn trigger_rank(source: &str) -> i64 {
    match source {
        "user" => 4,
        "team-message" => 3,
        "agent-message" => 2,
        "subagent-settled" => 2,
        "goal" => 1,
        "schedule" | "webhook" | "tool-jobs" | "cordis-host-runner" => 1,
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

struct TurnCache {
    rate: Option<f64>,
    read: Option<f64>,
    write: Option<f64>,
    context: Option<f64>,
}

/// Token-weighted cache level of the turn, over the steps that reported both read and prompt tokens.
fn turn_cache(steps: &[StatsStepMetrics]) -> TurnCache {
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
    let level = if measured && context > 0.0 {
        Some((read / context).min(1.0))
    } else {
        None
    };
    TurnCache {
        rate: level,
        read: if measured { Some(read) } else { None },
        write: if measured { Some(write) } else { None },
        context: if measured { Some(context) } else { None },
    }
}

/// Tool tallies by descending count; ties keep call order.
fn tally_calls(calls: &[StatsCall]) -> Vec<StatsToolCount> {
    let mut counts: Vec<(String, f64)> = vec![];
    for call in calls {
        let Some(name) = call.name.as_ref() else {
            continue;
        };
        if let Some(entry) = counts.iter_mut().find(|(key, _)| key == name) {
            entry.1 += 1.0;
        } else {
            counts.push((name.clone(), 1.0));
        }
    }
    let mut list: Vec<StatsToolCount> = counts
        .into_iter()
        .map(|(name, count)| StatsToolCount { name, count })
        .collect();
    list.sort_by(|left, right| {
        right
            .count
            .partial_cmp(&left.count)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    list
}

/**
 * Merge the Code-Mode dispatches of one step into its row. The runner call
 * disappears in favor of the real tools, so the row shows what the code called
 * and the characters those results pushed into the next prompt.
 */
fn merge_inner_calls(
    step: &StatsStepMetrics,
    inner: &[&(i64, i64, Vec<StatsCall>)],
) -> StatsStepMetrics {
    if inner.is_empty() {
        return step.clone();
    }
    let inner_calls: Vec<StatsCall> = inner
        .iter()
        .flat_map(|(_, _, calls)| calls.clone())
        .collect();
    let mut calls: Vec<StatsCall> = step
        .calls
        .iter()
        .filter(|call| !is_code_mode(call.name.as_deref()))
        .cloned()
        .chain(inner_calls.iter().cloned())
        .collect();
    calls.sort_by(|left, right| left.seq.cmp(&right.seq));
    calls.truncate(CALL_LIMIT);
    let chars: f64 = calls.iter().filter_map(|call| call.chars).sum();
    let extra_errors = inner_calls.iter().filter(|call| call.error).count() as i64;
    StatsStepMetrics {
        tools: tally_calls(&calls),
        tool_output: Some(chars),
        tool_wall: tool_span_union(&calls),
        tool_errors: step.tool_errors + extra_errors,
        calls,
        ..step.clone()
    }
}

/// Aggregate one turn's steps into the row values the table shows.
pub fn aggregate_turn(turn: i64, steps: &[StatsStepMetrics]) -> StatsTurnMetrics {
    let mut ttft_sum = 0.0;
    let mut ttft_unknown = 0i64;
    let mut model_sum = 0.0;
    let mut model_unknown = 0i64;
    let mut decode_sum = 0.0;
    let mut decode_unknown = 0i64;
    let mut output_sum = 0.0;
    let mut output_unknown = 0i64;
    let mut tool_sum = 0.0;
    let mut tool_pairable = 0i64;
    let mut tool_pending = 0i64;
    let mut tool_wall_sum = 0.0;
    let mut tool_wall_measured = false;
    let mut tools: Vec<(String, f64)> = vec![];
    for step in steps {
        for item in &step.tools {
            if let Some(entry) = tools.iter_mut().find(|(key, _)| key == &item.name) {
                entry.1 += item.count;
            } else {
                tools.push((item.name.clone(), item.count));
            }
        }
        // First-token waits accumulate too: the turn total is the sum of its steps.
        if is_number(step.ttft) {
            ttft_sum += step.ttft.unwrap_or(0.0);
        } else {
            ttft_unknown += 1;
        }
        if is_number(step.model) {
            model_sum += step.model.unwrap_or(0.0);
        } else {
            model_unknown += 1;
        }
        if is_number(step.decode) {
            decode_sum += step.decode.unwrap_or(0.0);
        } else {
            decode_unknown += 1;
        }
        if is_number(step.output) {
            output_sum += step.output.unwrap_or(0.0);
        } else {
            output_unknown += 1;
        }
        if is_number(step.tool) {
            tool_sum += step.tool.unwrap_or(0.0);
            tool_pairable += 1;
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
    let mut answer: Option<String> = None;
    let mut retries = 0i64;
    let mut tool_errors = 0i64;
    let mut tool_output = 0.0;
    let mut last_step_wall: Option<f64> = None;
    for step in steps {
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
    let cache = turn_cache(steps);
    let all = steps.len() as i64;
    let mut tool_counts: Vec<StatsToolCount> = tools
        .into_iter()
        .map(|(name, count)| StatsToolCount { name, count })
        .collect();
    tool_counts.sort_by(|left, right| {
        right
            .count
            .partial_cmp(&left.count)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    StatsTurnMetrics {
        turn,
        steps: steps.to_vec(),
        start_time: first.and_then(|first| first.start_time),
        context: last_context(steps),
        // Only "nothing measured" counts as unrecorded; partial coverage is a lower bound.
        ttft: if ttft_unknown == all {
            None
        } else {
            Some(ttft_sum)
        },
        ttft_pending: if ttft_unknown == all { 0 } else { ttft_unknown },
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
        tool: if tool_pairable == 0 {
            None
        } else {
            Some(tool_sum)
        },
        tool_wall: if tool_wall_measured {
            Some(tool_wall_sum)
        } else {
            None
        },
        tool_pending: if tool_pairable == 0 { 0 } else { tool_pending },
        tools: tool_counts,
        cache_hit: cache.rate,
        cache_read: cache.read,
        cache_write: cache.write,
        cache_context: cache.context,
        retries,
        tool_errors,
        tool_output,
        last_step_wall,
        running: last.is_some_and(|last| last.running),
        interrupted: steps.iter().any(|step| step.interrupted),
        aborted: steps.iter().any(|step| step.aborted),
        wall,
        compactions: vec![],
        events: vec![],
        prompt: None,
        prompt_images: vec![],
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
        && step.tool_pending == 0
        && step.tools.is_empty()
        && (step.wall.is_none() || step.wall == Some(0.0))
}

struct TurnTrigger {
    text: String,
    images: Vec<crate::units::u072b::contract::ImageAttachmentRef>,
    source: String,
    sender: Option<String>,
}

/**
 * Group published nodes into ordered turns, closing each turn with its markers.
 * Code-Mode contributions merge into the step that dispatched them, identified
 * by the root call id the node carries.
 */
pub fn build_turns<'a>(
    nodes: impl IntoIterator<Item = &'a StatsViewNode>,
) -> Vec<StatsTurnMetrics> {
    let mut grouped: BTreeMap<i64, Vec<StatsStepMetrics>> = BTreeMap::new();
    // turn/end marker: turn → end time and reason, so an interrupted tail closes.
    let mut closed_at: BTreeMap<i64, f64> = BTreeMap::new();
    let mut closed_kind: BTreeMap<i64, String> = BTreeMap::new();
    // User question per turn; the first typed question wins over later retries.
    let mut prompts: BTreeMap<i64, TurnTrigger> = BTreeMap::new();
    // Code-Mode dispatches per step, merged after the steps are ordered.
    let mut inner: BTreeMap<String, Vec<(i64, i64, Vec<StatsCall>)>> = BTreeMap::new();
    // Compaction transactions per turn, ordered by start time after grouping.
    let mut compactions: BTreeMap<i64, Vec<crate::units::u072b::contract::StatsCompactionMetrics>> =
        BTreeMap::new();
    // Non-step event rows per turn, ordered by event time after grouping.
    let mut events: BTreeMap<i64, Vec<crate::units::u072b::contract::StatsEventMetrics>> =
        BTreeMap::new();
    for node in nodes {
        match &node.data {
            StatsContribution::Prompt {
                turn,
                prompt,
                images,
                source,
                sender,
            } => {
                let rank = trigger_rank(source);
                let replace = match prompts.get(turn) {
                    None => true,
                    Some(previous) => {
                        let previous_rank = trigger_rank(&previous.source);
                        rank > previous_rank
                            || (rank == previous_rank
                                && previous.text.is_empty()
                                && !prompt.clone().unwrap_or_default().is_empty())
                    }
                };
                if replace {
                    prompts.insert(
                        *turn,
                        TurnTrigger {
                            text: prompt.clone().unwrap_or_default(),
                            images: images.clone(),
                            source: source.clone(),
                            sender: sender.clone(),
                        },
                    );
                }
            }
            StatsContribution::End {
                turn,
                close_kind,
                end_time,
            } => {
                if is_number(*end_time) {
                    closed_at.insert(*turn, end_time.unwrap_or(0.0));
                }
                if let Some(kind) = close_kind {
                    closed_kind.insert(*turn, kind.clone());
                }
            }
            StatsContribution::Event { metrics } => {
                if let Some(turn) = metrics.turn {
                    events.entry(turn).or_default().push(metrics.clone());
                }
            }
            StatsContribution::Compaction { metrics } => {
                if let Some(turn) = metrics.turn {
                    compactions.entry(turn).or_default().push(metrics.clone());
                }
            }
            StatsContribution::Inner { turn, step, calls } => {
                let key = format!("{turn}:{step}");
                inner
                    .entry(key)
                    .or_default()
                    .push((*turn, *step, calls.clone()));
            }
            StatsContribution::Step { metrics } => {
                grouped
                    .entry(metrics.turn)
                    .or_default()
                    .push(metrics.clone());
            }
        }
    }
    let mut turns: Vec<StatsTurnMetrics> = vec![];
    let order: Vec<i64> = grouped.keys().copied().collect();
    for (index, turn) in order.iter().enumerate() {
        let Some(bucket) = grouped.get(turn) else {
            continue;
        };
        let mut steps = bucket.clone();
        steps.sort_by_key(|step| step.step);
        // A late re-delivery of a pruned tool result names an old turn and has no
        // start, prompt, or end in this window: it is context, not a turn row.
        let boundary = prompts.contains_key(turn)
            || closed_at.contains_key(turn)
            || steps.iter().any(|step| {
                step.start_time.is_some()
                    || step.mark == Some(crate::units::u072b::contract::StepMark::End)
            });
        if !boundary {
            continue;
        }
        // A step followed by another step cannot still be running: a trimmed window
        // can lose its step/end, and the row would otherwise stay "running" forever.
        for at in 0..steps.len().saturating_sub(1) {
            if steps[at].running {
                steps[at].running = false;
            }
        }
        let at = closed_at.get(turn).copied();
        // An interruption appends an empty final step that only marks the break.
        if at.is_some() && steps.len() > 1 && steps.last().is_some_and(is_empty_step) {
            steps.pop();
        }
        // Interrupted tail: close the last step at the turn/end time so it shows
        // "unsettled" with a measured duration instead of "running" with no total.
        if let (Some(at), Some(last)) = (at, steps.last().cloned()) {
            if last.end_time.is_none() {
                let index_of_last = steps.len() - 1;
                steps[index_of_last] = StatsStepMetrics {
                    end_time: Some(at),
                    wall: last.start_time.map(|start| (at - start).max(0.0)),
                    running: false,
                    aborted: true,
                    ..last
                };
            }
        }
        let merged: Vec<StatsStepMetrics> = steps
            .iter()
            .map(|step| {
                let key = format!("{turn}:{}", step.step);
                let contributions: Vec<&(i64, i64, Vec<StatsCall>)> = inner
                    .get(&key)
                    .map(|list| list.iter().collect())
                    .unwrap_or_default();
                merge_inner_calls(step, &contributions)
            })
            .collect();
        let mut aggregate = aggregate_turn(*turn, &merged);
        let prompt = prompts.get(turn);
        let mut compaction_list = compactions.get(turn).cloned().unwrap_or_default();
        compaction_list.sort_by(|left, right| {
            left.start_time
                .partial_cmp(&right.start_time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut event_list = events.get(turn).cloned().unwrap_or_default();
        event_list.sort_by(|left, right| {
            left.time
                .partial_cmp(&right.time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        aggregate.compactions = compaction_list;
        aggregate.events = event_list;
        // A turn followed by another turn cannot still be running.
        if index < order.len() - 1 || at.is_some() {
            aggregate.running = false;
        }
        if closed_kind
            .get(turn)
            .is_some_and(|kind| kind == "interrupted")
        {
            aggregate.interrupted = true;
        }
        aggregate.prompt = match prompt {
            Some(prompt) if !prompt.text.is_empty() => Some(prompt.text.clone()),
            _ => None,
        };
        aggregate.prompt_images = prompt.map_or(vec![], |prompt| prompt.images.clone());
        aggregate.prompt_source = prompt.map(|prompt| prompt.source.clone());
        aggregate.prompt_sender = prompt.and_then(|prompt| prompt.sender.clone());
        turns.push(aggregate);
    }
    turns
}
