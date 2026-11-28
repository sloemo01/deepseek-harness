//! Compaction transaction state and its presentation as a synthetic step row.

use dsh_prelude::serde_json::Value;

use super::contract::{SessionEventLike, StatsCompactionMetrics, StatsCompactionState};
use super::text::js_len_f64;
use super::usage::{
    cache_hit_rate, cache_read_tokens, cache_write_tokens, context_tokens, is_number, output_tokens,
};

/// Compaction id an event names.
pub fn compaction_event_id(event: &SessionEventLike) -> Option<String> {
    if !matches!(
        event.event_type(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) {
        return None;
    }
    event
        .data
        .get("compactionId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Text characters of a content-block list, for the summary size note.
fn text_chars(blocks: &[Value]) -> f64 {
    let mut chars = 0.0;
    for block in blocks {
        if block.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                chars += js_len_f64(text);
            }
        }
    }
    chars
}

fn content_array(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Start state for one `compaction/start`.
pub fn new_compaction_state(event: &SessionEventLike) -> StatsCompactionState {
    assert_eq!(
        event.event_type(),
        "compaction/start",
        "stats-compaction start requires compaction/start"
    );
    StatsCompactionState {
        compaction_id: event
            .data
            .get("compactionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        turn: event.data.get("turn").and_then(Value::as_f64),
        start_seq: event.seq,
        start_time: event.time,
        summary_seq: None,
        end_seq: None,
        end_time: None,
        error: None,
        provider: None,
        model: None,
        usage: None,
        shadowed_tokens: None,
        summary_chars: None,
        checkpoint_seq: None,
    }
}

/// Fold the summary or end of a compaction into its state.
pub fn fold_compaction(
    mut state: StatsCompactionState,
    event: &SessionEventLike,
) -> StatsCompactionState {
    if event.event_type() == "compaction/summary" {
        state.summary_seq = Some(event.seq);
        state.provider = event
            .data
            .get("provider")
            .and_then(Value::as_str)
            .map(str::to_owned);
        state.model = event
            .data
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned);
        state.usage = event
            .data
            .get("usage")
            .filter(|usage| !usage.is_null())
            .and_then(|usage| dsh_prelude::serde_json::from_value(usage.clone()).ok());
        state.shadowed_tokens = event.data.get("shadowedTokenCount").and_then(Value::as_f64);
        state.summary_chars = Some(text_chars(&content_array(event.data.get("summary"))));
        return state;
    }
    if event.event_type() == "compaction/end" {
        if state.turn.is_none() {
            state.turn = event.data.get("turn").and_then(Value::as_f64);
        }
        state.end_seq = Some(event.seq);
        state.end_time = Some(event.time);
        state.error = event
            .data
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    state
}

/// View metrics of one compaction transaction.
pub fn compaction_metrics(state: &StatsCompactionState) -> StatsCompactionMetrics {
    let usage = state.usage.as_ref();
    StatsCompactionMetrics {
        compaction_id: state.compaction_id.clone(),
        turn: state.turn,
        start_time: state.start_time,
        end_time: state.end_time,
        wall: if is_number(state.end_time) {
            Some((state.end_time.unwrap_or(0.0) - state.start_time).max(0.0))
        } else {
            None
        },
        running: state.end_seq.is_none(),
        context: context_tokens(usage),
        output: output_tokens(usage),
        cache_hit: cache_hit_rate(usage),
        cache_read: cache_read_tokens(usage),
        cache_write: cache_write_tokens(usage),
        provider: state.provider.clone(),
        model: state.model.clone(),
        shadowed_tokens: state.shadowed_tokens,
        summary_chars: state.summary_chars,
        error: state.error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn folds_compaction_transaction() {
        let start = SessionEventLike::new(
            "compaction/start",
            1.0,
            100.0,
            json!({"compactionId":"c1","turn":2}),
        );
        let mut state = new_compaction_state(&start);
        state = fold_compaction(
            state,
            &SessionEventLike::new(
                "compaction/summary",
                2.0,
                150.0,
                json!({"compactionId":"c1","provider":"deepseek","model":"deepseek-chat","usage":{"inputTokens":10,"outputTokens":3,"cacheReadTokens":4},"shadowedTokenCount":99,"summary":[{"type":"text","text":"hello"}]}),
            ),
        );
        state = fold_compaction(
            state,
            &SessionEventLike::new(
                "compaction/end",
                3.0,
                180.0,
                json!({"compactionId":"c1","turn":2}),
            ),
        );
        let metrics = compaction_metrics(&state);
        assert_eq!(metrics.wall, Some(80.0));
        assert!(!metrics.running);
        assert_eq!(metrics.context, Some(14.0));
        assert_eq!(metrics.output, Some(3.0));
        assert_eq!(metrics.summary_chars, Some(5.0));
        assert_eq!(metrics.shadowed_tokens, Some(99.0));
    }
}
