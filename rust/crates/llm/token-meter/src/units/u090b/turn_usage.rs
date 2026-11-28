//! Exact per-attempt and whole-turn provider token accounting.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::event::{
    MAX_SAFE_INTEGER, TokenMeterEvent, json_safe_u64, numeric_field, stream_usage_value,
};

/// One provider/model route that contributed a billed request attempt.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnTokenUsageRoute {
    pub provider: String,
    pub model: String,
}

/// Exact provider-reported token accounting for every attempt in one completed turn.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TurnTokenUsage {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routes: Option<Vec<TurnTokenUsageRoute>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NormalizedAttempt {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
    route: Option<TurnTokenUsageRoute>,
}

#[derive(Clone, Debug, PartialEq)]
enum AttemptState {
    Idle,
    Open {
        turn: f64,
        step: f64,
        sample: Option<Value>,
    },
    FinishClosed {
        turn: f64,
        step: f64,
    },
    Settled {
        turn: f64,
        step: f64,
        by_message: bool,
    },
}

impl AttemptState {
    fn coordinates(&self) -> Option<(f64, f64)> {
        match self {
            Self::Idle => None,
            Self::Open { turn, step, .. }
            | Self::FinishClosed { turn, step }
            | Self::Settled { turn, step, .. } => Some((*turn, *step)),
        }
    }

    fn same_attempt(&self, turn: f64, step: f64) -> bool {
        self.coordinates() == Some((turn, step))
    }
}

fn count(value: &Value) -> Option<u64> {
    json_safe_u64(value)
}

fn safe_sum(values: impl IntoIterator<Item = u64>) -> Option<u64> {
    let mut total = 0_u64;
    for value in values {
        total = total.checked_add(value)?;
        if total > MAX_SAFE_INTEGER {
            return None;
        }
    }
    Some(total)
}

fn optional_count(object: &serde_json::Map<String, Value>, key: &str) -> Option<Option<u64>> {
    match object.get(key) {
        None => Some(None),
        Some(value) => count(value).map(Some),
    }
}

fn normalize_usage(usage: &Value, route: Option<TurnTokenUsageRoute>) -> Option<NormalizedAttempt> {
    let object = usage.as_object()?;
    let input_tokens = count(object.get("inputTokens")?)?;
    let output_tokens = count(object.get("outputTokens")?)?;
    let cache_read_tokens = optional_count(object, "cacheReadTokens")?;
    let cache_write_tokens = optional_count(object, "cacheWriteTokens")?;
    let reasoning_tokens = optional_count(object, "reasoningTokens")?;
    if reasoning_tokens.is_some_and(|reasoning| reasoning > output_tokens) {
        return None;
    }

    let mut prompt_parts = vec![input_tokens];
    if let Some(cache_read) = cache_read_tokens {
        prompt_parts.push(cache_read);
    }
    if let Some(cache_write) = cache_write_tokens {
        prompt_parts.push(cache_write);
    }
    let known_prompt = safe_sum(prompt_parts)?;

    let total_tokens = match object.get("totalTokens") {
        Some(total) => {
            let total = count(total)?;
            if total < output_tokens {
                return None;
            }
            let exact_prompt = total - output_tokens;
            if exact_prompt < known_prompt {
                return None;
            }
            if cache_read_tokens.is_some()
                && cache_write_tokens.is_some()
                && exact_prompt != known_prompt
            {
                return None;
            }
            total
        }
        None => {
            if cache_read_tokens.is_none() || cache_write_tokens.is_none() {
                return None;
            }
            safe_sum([known_prompt, output_tokens])?
        }
    };

    Some(NormalizedAttempt {
        input_tokens,
        output_tokens,
        total_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        route,
    })
}

fn aggregate_attempts(attempts: &[NormalizedAttempt]) -> Option<TurnTokenUsage> {
    if attempts.is_empty() {
        return None;
    }
    let uncached_input_tokens = safe_sum(attempts.iter().map(|attempt| attempt.input_tokens))?;
    let output_tokens = safe_sum(attempts.iter().map(|attempt| attempt.output_tokens))?;
    let total_tokens = safe_sum(attempts.iter().map(|attempt| attempt.total_tokens))?;
    let optional_sum = |select: fn(&NormalizedAttempt) -> Option<u64>| {
        if attempts.iter().all(|attempt| select(attempt).is_some()) {
            safe_sum(attempts.iter().filter_map(select))
        } else {
            None
        }
    };
    let cache_read_tokens = optional_sum(|attempt| attempt.cache_read_tokens);
    let cache_write_tokens = optional_sum(|attempt| attempt.cache_write_tokens);
    let reasoning_tokens = optional_sum(|attempt| attempt.reasoning_tokens);

    let routes = if attempts.iter().all(|attempt| attempt.route.is_some()) {
        let mut unique: Vec<TurnTokenUsageRoute> = Vec::new();
        for route in attempts.iter().filter_map(|attempt| attempt.route.clone()) {
            if !unique.iter().any(|existing| {
                existing.provider == route.provider && existing.model == route.model
            }) {
                unique.push(route);
            }
        }
        Some(unique)
    } else {
        None
    };

    Some(TurnTokenUsage {
        uncached_input_tokens,
        output_tokens,
        total_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        routes,
    })
}

fn message_route(data: &Value) -> Option<TurnTokenUsageRoute> {
    let source = data.get("message")?.get("source")?;
    let provider = source.get("provider")?.as_str()?;
    let model = source.get("model")?.as_str()?;
    if provider.is_empty() || model.is_empty() {
        None
    } else {
        Some(TurnTokenUsageRoute {
            provider: provider.to_owned(),
            model: model.to_owned(),
        })
    }
}

fn event_stream_usage(data: &Value) -> Option<Value> {
    let stream = data.get("stream")?.as_array()?;
    stream_usage_value(stream)
}

fn explicit_or_stream_usage(data: &Value) -> Option<Value> {
    if let Some(usage) = data.as_object().and_then(|object| object.get("usage"))
        && !usage.is_null()
    {
        return Some(usage.clone());
    }
    event_stream_usage(data)
}

fn turn_step(data: &Value) -> Option<(f64, f64)> {
    Some((numeric_field(data, "turn")?, numeric_field(data, "step")?))
}

fn close_open(
    state: &AttemptState,
    attempts: &mut Vec<NormalizedAttempt>,
    route: Option<TurnTokenUsageRoute>,
) -> bool {
    let AttemptState::Open {
        sample: Some(sample),
        ..
    } = state
    else {
        return false;
    };
    let Some(normalized) = normalize_usage(sample, route) else {
        return false;
    };
    attempts.push(normalized);
    true
}

/// Fold one complete turn's durable attempt lifecycle into exact token accounting.
pub fn derive_turn_token_usage(events: &[TokenMeterEvent]) -> Option<TurnTokenUsage> {
    let mut state = AttemptState::Idle;
    let mut attempts = Vec::new();
    let mut turn: Option<f64> = None;
    let mut saw_end = false;
    let mut invalid = false;

    for event in events {
        if invalid {
            break;
        }
        if event.kind == "turn/start" {
            if turn.is_some() || state != AttemptState::Idle {
                invalid = true;
            } else {
                turn = numeric_field(&event.data, "turn");
                if turn.is_none() {
                    invalid = true;
                }
            }
            continue;
        }
        let Some(current_turn) = turn else {
            invalid = true;
            break;
        };
        if event.kind == "turn/end" {
            if numeric_field(&event.data, "turn") != Some(current_turn)
                || state != AttemptState::Idle
                || saw_end
            {
                invalid = true;
            } else {
                saw_end = true;
            }
            continue;
        }
        if saw_end {
            invalid = true;
            break;
        }
        match event.kind.as_str() {
            "step/start" => {
                let coordinates = turn_step(&event.data);
                if coordinates.map(|(turn, _)| turn) != Some(current_turn)
                    || state != AttemptState::Idle
                {
                    invalid = true;
                } else if let Some((turn, step)) = coordinates {
                    state = AttemptState::Open {
                        turn,
                        step,
                        sample: None,
                    };
                } else {
                    invalid = true;
                }
            }
            "llm/retry-started" => {
                let Some((event_turn, event_step)) = turn_step(&event.data) else {
                    invalid = true;
                    continue;
                };
                let valid = event_turn == current_turn
                    && matches!(
                        state,
                        AttemptState::Settled {
                            by_message: false,
                            ..
                        }
                    )
                    && state.same_attempt(event_turn, event_step);
                if !valid {
                    invalid = true;
                } else {
                    state = AttemptState::Open {
                        turn: event_turn,
                        step: event_step,
                        sample: None,
                    };
                }
            }
            "assistant/attempt" => {
                let Some((event_turn, event_step)) = turn_step(&event.data) else {
                    invalid = true;
                    continue;
                };
                if event_turn != current_turn
                    || !matches!(state, AttemptState::Open { .. })
                    || !state.same_attempt(event_turn, event_step)
                {
                    invalid = true;
                    continue;
                }
                let previous_sample = match &state {
                    AttemptState::Open { sample, .. } => sample.clone(),
                    _ => None,
                };
                let sample = event_stream_usage(&event.data).or(previous_sample);
                state = AttemptState::Open {
                    turn: event_turn,
                    step: event_step,
                    sample,
                };
                if !close_open(&state, &mut attempts, None) {
                    invalid = true;
                } else {
                    state = AttemptState::FinishClosed {
                        turn: event_turn,
                        step: event_step,
                    };
                }
            }
            "assistant/message" => {
                let Some((event_turn, event_step)) = turn_step(&event.data) else {
                    invalid = true;
                    continue;
                };
                if event_turn != current_turn
                    || !matches!(state, AttemptState::Open { .. })
                    || !state.same_attempt(event_turn, event_step)
                {
                    invalid = true;
                    continue;
                }
                let previous_sample = match &state {
                    AttemptState::Open { sample, .. } => sample.clone(),
                    _ => None,
                };
                let sample = explicit_or_stream_usage(&event.data).or(previous_sample);
                state = AttemptState::Open {
                    turn: event_turn,
                    step: event_step,
                    sample,
                };
                if !close_open(&state, &mut attempts, message_route(&event.data)) {
                    invalid = true;
                } else {
                    state = AttemptState::Settled {
                        turn: event_turn,
                        step: event_step,
                        by_message: true,
                    };
                }
            }
            "llm/retry" => {
                let Some((event_turn, event_step)) = turn_step(&event.data) else {
                    invalid = true;
                    continue;
                };
                if event_turn != current_turn
                    || state == AttemptState::Idle
                    || !state.same_attempt(event_turn, event_step)
                {
                    invalid = true;
                    continue;
                }
                if matches!(state, AttemptState::Settled { .. })
                    || (matches!(state, AttemptState::Open { .. })
                        && !close_open(&state, &mut attempts, None))
                {
                    invalid = true;
                }
                if !invalid {
                    state = AttemptState::Settled {
                        turn: event_turn,
                        step: event_step,
                        by_message: false,
                    };
                }
            }
            "step/end" => {
                let Some((event_turn, event_step)) = turn_step(&event.data) else {
                    invalid = true;
                    continue;
                };
                if event_turn != current_turn
                    || state == AttemptState::Idle
                    || !state.same_attempt(event_turn, event_step)
                {
                    invalid = true;
                    continue;
                }
                if matches!(state, AttemptState::Open { .. })
                    && !close_open(&state, &mut attempts, None)
                {
                    invalid = true;
                }
                if !invalid {
                    state = AttemptState::Idle;
                }
            }
            _ => {}
        }
    }

    if invalid || !saw_end || state != AttemptState::Idle {
        return None;
    }
    aggregate_attempts(&attempts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(seq: u64, kind: &str, data: Value) -> TokenMeterEvent {
        TokenMeterEvent::new(kind, seq, data)
    }

    fn usage() -> Value {
        json!({
            "inputTokens": 100,
            "outputTokens": 20,
            "totalTokens": 170,
            "cacheReadTokens": 50
        })
    }

    fn message(seq: u64) -> TokenMeterEvent {
        event(
            seq,
            "assistant/message",
            json!({
                "turn": 1,
                "step": 1,
                "stream": [],
                "usage": usage(),
                "message": {
                    "id": "m",
                    "role": "assistant",
                    "content": [{"type":"text","text":"done"}],
                    "source": {"kind":"model","provider":"deepseek","model":"deepseek-chat"}
                }
            }),
        )
    }

    #[test]
    fn derives_complete_turn_usage() {
        let events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            message(3),
            event(90, "step/end", json!({"turn":1,"step":1})),
            event(
                91,
                "turn/end",
                json!({"turn":1,"reason":{"kind":"completed"}}),
            ),
        ];
        let result = derive_turn_token_usage(&events).unwrap();
        assert_eq!(result.uncached_input_tokens, 100);
        assert_eq!(result.total_tokens, 170);
        assert_eq!(result.cache_read_tokens, Some(50));
        assert_eq!(
            result.routes.unwrap()[0],
            TurnTokenUsageRoute {
                provider: "deepseek".into(),
                model: "deepseek-chat".into()
            }
        );
    }

    #[test]
    fn fails_closed_for_missing_usage() {
        let mut data = message(3).data.clone();
        data.as_object_mut().unwrap().remove("usage");
        let events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            event(3, "assistant/message", data),
            event(4, "step/end", json!({"turn":1,"step":1})),
            event(5, "turn/end", json!({"turn":1})),
        ];
        assert_eq!(derive_turn_token_usage(&events), None);
    }
    fn attempt_with_usage(seq: u64, usage: Value) -> TokenMeterEvent {
        event(
            seq,
            "assistant/attempt",
            json!({
                "turn":1,
                "step":1,
                "stream":[
                    {"type":"chunk","time":seq,"chunk":{"type":"usage","usage":usage}},
                    {"type":"chunk","time":seq+1,"chunk":{"type":"finish","reason":{"kind":"error","failure":{"code":"HTTP","message":"failed"}}}}
                ]
            }),
        )
    }

    #[test]
    fn counts_an_error_attempt_once_across_its_retry_boundary() {
        let first = json!({
            "inputTokens":100,
            "outputTokens":20,
            "totalTokens":170,
            "cacheReadTokens":50
        });
        let second_usage = json!({
            "inputTokens":40,
            "outputTokens":10,
            "totalTokens":70,
            "cacheReadTokens":20
        });
        let mut second = message(6).data.clone();
        second["usage"] = second_usage;
        let events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            attempt_with_usage(3, first),
            event(4, "llm/retry", json!({"turn":1,"step":1})),
            event(5, "llm/retry-started", json!({"turn":1,"step":1,"retry":1})),
            event(6, "assistant/message", second),
            event(7, "step/end", json!({"turn":1,"step":1})),
            event(8, "turn/end", json!({"turn":1})),
        ];
        let result = derive_turn_token_usage(&events).unwrap();
        assert_eq!(result.uncached_input_tokens, 140);
        assert_eq!(result.output_tokens, 30);
        assert_eq!(result.total_tokens, 240);
        assert_eq!(result.cache_read_tokens, Some(70));
        assert_eq!(result.cache_write_tokens, None);
        assert_eq!(result.routes, None);
    }

    #[test]
    fn rejects_integral_count_overflow_and_contradictory_exact_totals() {
        let mut data = message(3).data.clone();
        data["usage"] = json!({
            "inputTokens":100,
            "outputTokens":20,
            "totalTokens":171,
            "cacheReadTokens":50,
            "cacheWriteTokens":0
        });
        let events = vec![
            event(1, "turn/start", json!({"turn":1})),
            event(2, "step/start", json!({"turn":1,"step":1})),
            event(3, "assistant/message", data),
            event(4, "step/end", json!({"turn":1,"step":1})),
            event(5, "turn/end", json!({"turn":1})),
        ];
        assert_eq!(derive_turn_token_usage(&events), None);
    }
}
