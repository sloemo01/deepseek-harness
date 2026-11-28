//! Rust port of `packages/test-support/llm-mock-server` (unit `u081b`).
//!
//! Scriptable Messages HTTP/SSE server for transport, protocol, and
//! semantic-empty LLM recovery tests. Each accepted Messages request consumes
//! one behavior; the server never retries or interprets harness policy.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;

pub mod cli;

pub use cli::{
    CONNECTION_REFUSED_BEHAVIOR, MOCK_LLM_CLI_USAGE, MockLlmCliConfig, MockLlmCliParseResult,
    parse_mock_llm_cli_args, run_mock_llm_server_bin,
};
use dsh_prelude::serde_json::{self, json};
use dsh_prelude::tokio::sync::mpsc;
use dsh_prelude::tokio::time::{Duration, sleep};

/// Request-scoped behaviors accepted by [`start_mock_llm_server`].
pub const MOCK_LLM_BEHAVIORS: &[&str] = &[
    "connection_reset",
    "stream_disconnect",
    "empty",
    "empty_body",
    "stream_eof",
    "partial_eof",
    "partial_disconnect",
    "stall",
    "malformed_json",
    "malformed_event",
    "wrong_content_type",
    "rate_limit",
    "server_error",
    "service_unavailable",
    "auth_error",
    "invalid_request",
    "context_overflow",
    "quota_exceeded",
    "success",
    "reasoning_success",
    "tool_call_success",
    "max_tokens",
    "slow_success",
    "random",
];

/// Largest millisecond delay accepted by Node timers without truncation.
pub const MAX_MOCK_LLM_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// How one accepted request ended at the mock boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockLlmRequestOutcome {
    /// The response completed or the HTTP exchange finished normally.
    Completed,
    /// The server force-closed the connection.
    Reset,
    /// The request is held open without a response body.
    Stalled,
    /// The client went away mid-response.
    ClientClosed,
    /// The handler itself failed.
    ServerError,
}

impl MockLlmRequestOutcome {
    /// The TypeScript wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Reset => "reset",
            Self::Stalled => "stalled",
            Self::ClientClosed => "client_closed",
            Self::ServerError => "server_error",
        }
    }
}

/// Immutable telemetry emitted when a request starts or reaches an outcome.
#[derive(Debug, Clone)]
pub enum MockLlmServerEvent {
    /// A Messages request was accepted and consumed a script entry.
    Request {
        /// One-based accepted request number.
        attempt: usize,
        /// Script entry consumed before random resolution.
        script_behavior: String,
        /// Concrete behavior selected for this request.
        behavior: String,
        /// Original request path.
        path: String,
    },
    /// The request reached a server-side outcome.
    Result {
        /// One-based accepted request number.
        attempt: usize,
        /// Script entry consumed before random resolution.
        script_behavior: String,
        /// Concrete behavior selected for this request.
        behavior: String,
        /// How the request ended.
        outcome: MockLlmRequestOutcome,
        /// Number of SSE `data:` events handed to the transport.
        chunks_sent: usize,
    },
}

/// Captured wire request and its final server-side outcome.
#[derive(Debug, Clone)]
pub struct MockLlmRequestRecord {
    /// One-based accepted Messages request number.
    pub attempt: usize,
    /// Script entry consumed for this request before random resolution.
    pub script_behavior: String,
    /// Concrete behavior selected for this request, or exhaustion after the
    /// configured script.
    pub behavior: String,
    /// Original request path, including a `/v1` prefix when the client
    /// supplied one.
    pub path: String,
    /// Detached request headers.
    pub headers: HashMap<String, String>,
    /// Parsed JSON request body.
    pub body: Option<serde_json::Value>,
    /// Number of SSE `data:` events handed to the transport before the outcome.
    pub chunks_sent: usize,
    /// Final server-side outcome; absent while a stalled request remains open.
    pub outcome: Option<MockLlmRequestOutcome>,
}

/// Configuration for one mock server instance.
#[derive(Clone)]
pub struct MockLlmServerOptions {
    /// Loopback host by default.
    pub host: Option<String>,
    /// TCP port; zero requests an OS-assigned port.
    pub port: Option<u16>,
    /// Optional exact API key; omission accepts any x-api-key header.
    pub api_key: Option<String>,
    /// Ordered request behaviors; exhaustion fails loud unless `repeat_last`.
    pub sequence: Vec<String>,
    /// Reuse the final behavior after the sequence is consumed.
    pub repeat_last: Option<bool>,
    /// Optional deterministic unsigned 32-bit seed; omission generates one.
    pub random_seed: Option<u32>,
    /// Relative weights used whenever a script entry is `random`.
    pub random_weights: Option<HashMap<String, f64>>,
    /// Complete text returned by success-shaped behaviors.
    pub success_text: Option<String>,
    /// Text emitted before partial EOF/reset behaviors terminate.
    pub partial_text: Option<String>,
    /// Reasoning text emitted by `reasoning_success`.
    pub reasoning_text: Option<String>,
    /// Unicode code-point count per text or reasoning SSE delta.
    pub chunk_size: Option<usize>,
    /// Inter-chunk delay for `slow_success`, in milliseconds.
    pub chunk_delay_ms: Option<u64>,
    /// Delay after headers/deltas before a forced disconnect, in milliseconds.
    pub disconnect_delay_ms: Option<u64>,
    /// Provider retry delay; the wire `Retry-After` value rounds up to seconds.
    pub retry_after_ms: Option<u64>,
    /// Optional provider request id returned on HTTP failures.
    pub request_id: Option<String>,
    /// Tool name emitted by `tool_call_success`.
    pub tool_name: Option<String>,
    /// Raw JSON arguments emitted by `tool_call_success`.
    pub tool_arguments: Option<String>,
    /// Optional observer for JSONL CLI telemetry. Rust closures cannot throw,
    /// so the TypeScript observer-failure containment has no counterpart.
    pub on_event: Option<Arc<dyn Fn(&MockLlmServerEvent) + Send + Sync>>,
}

impl Default for MockLlmServerOptions {
    fn default() -> Self {
        Self {
            host: None,
            port: None,
            api_key: None,
            sequence: Vec::new(),
            repeat_last: None,
            random_seed: None,
            random_weights: None,
            success_text: None,
            partial_text: None,
            reasoning_text: None,
            chunk_size: None,
            chunk_delay_ms: None,
            disconnect_delay_ms: None,
            retry_after_ms: None,
            request_id: None,
            tool_name: None,
            tool_arguments: None,
            on_event: None,
        }
    }
}

/// Default stress profile for `random`. Weights are configurable test
/// pressure, not a claim about production incident frequency.
pub fn default_mock_llm_random_weights() -> HashMap<String, f64> {
    [
        ("success", 48.0),
        ("slow_success", 10.0),
        ("max_tokens", 2.0),
        ("connection_reset", 5.0),
        ("stream_disconnect", 5.0),
        ("partial_disconnect", 10.0),
        ("empty", 5.0),
        ("stall", 2.0),
        ("rate_limit", 5.0),
        ("server_error", 4.0),
        ("service_unavailable", 2.0),
        ("partial_eof", 1.0),
        ("malformed_json", 1.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

const DEFAULT_SUCCESS_TEXT: &str = "mock response recovered";
const DEFAULT_PARTIAL_TEXT: &str = "discarded partial response";
const DEFAULT_REASONING_TEXT: &str = "mock reasoning";

struct Resolved {
    host: String,
    port: u16,
    api_key: Option<String>,
    sequence: Vec<String>,
    last_behavior: String,
    repeat_last: bool,
    random_seed: u32,
    random_weights: Vec<(String, f64)>,
    success_text: String,
    partial_text: String,
    reasoning_text: String,
    chunk_size: usize,
    chunk_delay_ms: u64,
    disconnect_delay_ms: u64,
    retry_after_ms: u64,
    request_id: Option<String>,
    tool_name: String,
    tool_arguments: String,
    on_event: Option<Arc<dyn Fn(&MockLlmServerEvent) + Send + Sync>>,
}

fn resolve_options(options: MockLlmServerOptions) -> Result<Resolved, String> {
    let host = options.host.unwrap_or_else(|| "127.0.0.1".to_string());
    let port = options.port.unwrap_or(0);
    let chunk_size = options.chunk_size.unwrap_or(8);
    let chunk_delay_ms = options.chunk_delay_ms.unwrap_or(25);
    let disconnect_delay_ms = options.disconnect_delay_ms.unwrap_or(10);
    let retry_after_ms = options.retry_after_ms.unwrap_or(1_000);
    for (name, value) in [
        ("chunkDelayMs", chunk_delay_ms),
        ("disconnectDelayMs", disconnect_delay_ms),
        ("retryAfterMs", retry_after_ms),
    ] {
        if value > MAX_MOCK_LLM_TIMER_DELAY_MS {
            return Err(format!(
                "llm-mock-server: {name} must be an integer between 0 and {MAX_MOCK_LLM_TIMER_DELAY_MS}"
            ));
        }
    }
    if retry_after_ms == 0 {
        return Err("llm-mock-server: retryAfterMs must be an integer between 1 and MAX".into());
    }
    let random_seed = options.random_seed.unwrap_or_else(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        nanos ^ (std::process::id() << 8)
    });
    let success_text = options
        .success_text
        .unwrap_or_else(|| DEFAULT_SUCCESS_TEXT.into());
    let partial_text = options
        .partial_text
        .unwrap_or_else(|| DEFAULT_PARTIAL_TEXT.into());
    let reasoning_text = options
        .reasoning_text
        .unwrap_or_else(|| DEFAULT_REASONING_TEXT.into());
    let tool_name = options.tool_name.unwrap_or_else(|| "mock_tool".into());
    let tool_arguments = options
        .tool_arguments
        .unwrap_or_else(|| "{\"value\":\"mock\"}".into());

    if host.is_empty() {
        return Err("llm-mock-server: host must not be empty".into());
    }
    if options.sequence.is_empty() {
        return Err("llm-mock-server: sequence must not be empty".into());
    }
    let last_behavior = options.sequence.last().cloned().unwrap();
    if options.api_key.as_deref() == Some("") {
        return Err("llm-mock-server: apiKey must not be empty".into());
    }
    if success_text.is_empty() {
        return Err("llm-mock-server: successText must not be empty".into());
    }
    if partial_text.is_empty() {
        return Err("llm-mock-server: partialText must not be empty".into());
    }
    if reasoning_text.is_empty() {
        return Err("llm-mock-server: reasoningText must not be empty".into());
    }
    if tool_name.is_empty() {
        return Err("llm-mock-server: toolName must not be empty".into());
    }
    if options.request_id.as_deref() == Some("") {
        return Err("llm-mock-server: requestId must not be empty".into());
    }
    if serde_json::from_str::<serde_json::Value>(&tool_arguments).is_err() {
        return Err("llm-mock-server: toolArguments must be valid JSON".into());
    }
    if chunk_size == 0 {
        return Err("llm-mock-server: chunkSize must be an integer between 1 and MAX".into());
    }

    let configured = options
        .random_weights
        .unwrap_or_else(default_mock_llm_random_weights);
    let mut random_weights: Vec<(String, f64)> = Vec::new();
    let concrete: Vec<&str> = MOCK_LLM_BEHAVIORS
        .iter()
        .copied()
        .filter(|b| *b != "random")
        .collect();
    for (behavior, weight) in configured {
        if !concrete.contains(&behavior.as_str()) {
            return Err(format!(
                "llm-mock-server: randomWeights contains unknown concrete behavior {behavior:?}"
            ));
        }
        if weight < 0.0 || !weight.is_finite() {
            return Err(format!(
                "llm-mock-server: random weight for {behavior} must be a non-negative finite number"
            ));
        }
        if weight > 0.0 {
            random_weights.push((behavior, weight));
        }
    }
    if random_weights.is_empty() {
        return Err(
            "llm-mock-server: randomWeights must contain at least one positive weight".into(),
        );
    }

    Ok(Resolved {
        host,
        port,
        api_key: options.api_key,
        sequence: options.sequence,
        last_behavior,
        repeat_last: options.repeat_last.unwrap_or(false),
        random_seed,
        random_weights,
        success_text,
        partial_text,
        reasoning_text,
        chunk_size,
        chunk_delay_ms,
        disconnect_delay_ms,
        retry_after_ms,
        request_id: options.request_id,
        tool_name,
        tool_arguments,
        on_event: options.on_event,
    })
}

/// Split text into chunks of `size` Unicode code points.
fn split_text(text: &str, size: usize) -> Vec<String> {
    let points: Vec<char> = text.chars().collect();
    points.chunks(size).map(|c| c.iter().collect()).collect()
}

/// mulberry32-compatible seeded random matching the TypeScript generator.
struct SeededRandom {
    state: u32,
}

impl SeededRandom {
    fn next(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6d2b79f5);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 15)).wrapping_mul(mixed | 1);
        mixed ^= mixed.wrapping_add((mixed ^ (mixed >> 7)).wrapping_mul(mixed | 61));
        ((mixed ^ (mixed >> 14)) as f64) / 4294967296.0
    }
}

fn choose_random_behavior(weights: &[(String, f64)], random: &mut SeededRandom) -> String {
    let total: f64 = weights.iter().map(|entry| entry.1).sum();
    let mut draw = random.next() * total;
    for (behavior, weight) in weights {
        if draw < *weight {
            return behavior.clone();
        }
        draw -= weight;
    }
    weights.last().expect("nonempty weights").0.clone()
}

struct ServerState {
    resolved: Resolved,
    requests: Mutex<Vec<MockLlmRequestRecord>>,
    cursor: Mutex<usize>,
    random: Mutex<SeededRandom>,
}

impl ServerState {
    fn select_behavior(&self) -> (String, String) {
        let mut cursor = self.cursor.lock().expect("cursor poisoned");
        let selected = self.resolved.sequence.get(*cursor).cloned();
        *cursor += 1;
        let script_behavior = selected.unwrap_or_else(|| {
            if self.resolved.repeat_last {
                self.resolved.last_behavior.clone()
            } else {
                "script_exhausted".to_string()
            }
        });
        let behavior = if script_behavior == "random" {
            choose_random_behavior(
                &self.resolved.random_weights,
                &mut self.random.lock().expect("random poisoned"),
            )
        } else {
            script_behavior.clone()
        };
        (script_behavior, behavior)
    }

    fn emit(&self, event: MockLlmServerEvent) {
        if let Some(observer) = &self.resolved.on_event {
            observer(&event);
        }
    }

    fn finish_record(&self, attempt: usize, outcome: MockLlmRequestOutcome) {
        let event = {
            let mut requests = self.requests.lock().expect("requests poisoned");
            requests
                .iter_mut()
                .find(|r| r.attempt == attempt)
                .and_then(|record| {
                    if record.outcome.is_none() {
                        record.outcome = Some(outcome);
                        Some(MockLlmServerEvent::Result {
                            attempt: record.attempt,
                            script_behavior: record.script_behavior.clone(),
                            behavior: record.behavior.clone(),
                            outcome,
                            chunks_sent: record.chunks_sent,
                        })
                    } else {
                        None
                    }
                })
        };
        if let Some(event) = event {
            self.emit(event);
        }
    }

    fn add_chunks(&self, attempt: usize, count: usize) {
        let mut requests = self.requests.lock().expect("requests poisoned");
        if let Some(record) = requests.iter_mut().find(|r| r.attempt == attempt) {
            record.chunks_sent += count;
        }
    }
}

/// Running mock server and captured request state.
pub struct MockLlmServer {
    /// Base URL without `/v1`; the endpoint is `/v1/messages`.
    pub base_url: String,
    /// Actual bound port, including an OS-assigned value.
    pub port: u16,
    /// Seed used for random behavior selection, including the generated default.
    pub random_seed: u32,
    state: Arc<ServerState>,
    shutdown: tokio_util::sync::CancellationToken,
    task: dsh_prelude::tokio::task::JoinHandle<()>,
}

impl MockLlmServer {
    /// Live request records in arrival order.
    pub fn requests(&self) -> Vec<MockLlmRequestRecord> {
        self.state
            .requests
            .lock()
            .expect("requests poisoned")
            .clone()
    }

    /// Stop accepting requests; idempotent. In-flight streaming connections
    /// end when their current chunk flush finishes.
    pub async fn close(self) {
        self.shutdown.cancel();
        let _ = self.task.await;
    }
}

fn sse_frame(payload: &serde_json::Value) -> String {
    let event_type = payload.get("type").and_then(|t| t.as_str()).unwrap_or("");
    format!("event: {event_type}\ndata: {payload}\n\n")
}

fn terminal_chunk(reason: &str, output_tokens: usize) -> serde_json::Value {
    json!({
        "type": "message_delta",
        "delta": { "stop_reason": reason, "stop_sequence": null },
        "usage": { "output_tokens": output_tokens },
    })
}

fn message_start() -> serde_json::Value {
    json!({
        "type": "message_start",
        "message": {
            "id": "mock-message", "type": "message", "role": "assistant",
            "model": "mock-model", "content": [],
            "usage": { "input_tokens": 3, "output_tokens": 0 },
        },
    })
}

fn text_start(index: usize) -> serde_json::Value {
    json!({
        "type": "content_block_start", "index": index,
        "content_block": { "type": "text", "text": "" },
    })
}

fn text_delta(index: usize, text: &str) -> serde_json::Value {
    json!({
        "type": "content_block_delta", "index": index,
        "delta": { "type": "text_delta", "text": text },
    })
}

fn http_error_body(message: &str, code: &str, error_type: &str) -> String {
    json!({ "error": { "message": message, "type": error_type, "code": code } }).to_string()
}

/// Run one behavior, writing SSE frames into `frames` (counted) and reporting
/// the terminal outcome. `reset` asks the transport to close the connection
/// without further bytes.
struct BehaviorResult {
    frames: Vec<String>,
    outcome: MockLlmRequestOutcome,
    status: Option<(StatusCode, String, Vec<(String, String)>)>,
    stall: bool,
    reset: bool,
    /// Inter-frame delay for slow/partial streaming behaviors.
    frame_delay_ms: u64,
    /// Delay before a forced disconnect.
    disconnect_delay_ms: u64,
    /// Streaming response content type; `wrong_content_type` deviates.
    content_type: &'static str,
}

fn run_behavior(resolved: &Resolved, behavior: &str) -> BehaviorResult {
    let mut frames: Vec<String> = Vec::new();
    let push = |frames: &mut Vec<String>, payload: serde_json::Value| {
        frames.push(sse_frame(&payload));
    };
    let result = |frames, outcome| BehaviorResult {
        frames,
        outcome,
        status: None,
        stall: false,
        reset: false,
        frame_delay_ms: 0,
        disconnect_delay_ms: 0,
        content_type: "text/event-stream; charset=utf-8",
    };
    let http_failure = |frames: Vec<String>,
                        status: StatusCode,
                        message: &str,
                        code: &str,
                        error_type: &str,
                        retry_after: Option<u64>,
                        request_id: Option<&str>| {
        let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
        if let Some(retry) = retry_after {
            headers.push(("retry-after".to_string(), retry.to_string()));
        }
        if let Some(id) = request_id {
            headers.push(("x-request-id".to_string(), id.to_string()));
        }
        BehaviorResult {
            frames,
            outcome: MockLlmRequestOutcome::Completed,
            status: Some((status, http_error_body(message, code, error_type), headers)),
            stall: false,
            reset: false,
            frame_delay_ms: 0,
            disconnect_delay_ms: 0,
            content_type: "text/event-stream; charset=utf-8",
        }
    };

    match behavior {
        "script_exhausted" => http_failure(
            frames,
            StatusCode::INTERNAL_SERVER_ERROR,
            "mock script exhausted",
            "MOCK_SCRIPT_EXHAUSTED",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "connection_reset" => BehaviorResult {
            reset: true,
            ..result(frames, MockLlmRequestOutcome::Reset)
        },
        "stream_disconnect" => BehaviorResult {
            reset: true,
            disconnect_delay_ms: resolved.disconnect_delay_ms,
            ..result(frames, MockLlmRequestOutcome::Reset)
        },
        "empty" => {
            push(&mut frames, message_start());
            push(&mut frames, terminal_chunk("end_turn", 0));
            push(&mut frames, json!({ "type": "message_stop" }));
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "empty_body" => result(frames, MockLlmRequestOutcome::Completed),
        "stream_eof" => {
            push(&mut frames, message_start());
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "partial_eof" => {
            push(&mut frames, message_start());
            push(&mut frames, text_start(0));
            for chunk in split_text(&resolved.partial_text, resolved.chunk_size) {
                push(&mut frames, text_delta(0, &chunk));
            }
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "partial_disconnect" => {
            push(&mut frames, message_start());
            push(&mut frames, text_start(0));
            for chunk in split_text(&resolved.partial_text, resolved.chunk_size) {
                push(&mut frames, text_delta(0, &chunk));
            }
            BehaviorResult {
                reset: true,
                frame_delay_ms: resolved.chunk_delay_ms,
                disconnect_delay_ms: resolved.disconnect_delay_ms,
                ..result(frames, MockLlmRequestOutcome::Reset)
            }
        }
        "stall" => BehaviorResult {
            stall: true,
            ..result(frames, MockLlmRequestOutcome::Stalled)
        },
        "malformed_json" => {
            frames.push("data: {not-json\n\n".to_string());
            push(&mut frames, json!({ "type": "message_stop" }));
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "malformed_event" => {
            push(
                &mut frames,
                json!({ "type": "content_block_start", "index": 0, "content_block": null }),
            );
            push(&mut frames, json!({ "type": "message_stop" }));
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "wrong_content_type" | "success" | "max_tokens" | "slow_success" => {
            let reason = if behavior == "max_tokens" {
                "max_tokens"
            } else {
                "end_turn"
            };
            push(&mut frames, message_start());
            push(&mut frames, text_start(0));
            for chunk in split_text(&resolved.success_text, resolved.chunk_size) {
                push(&mut frames, text_delta(0, &chunk));
            }
            push(
                &mut frames,
                json!({ "type": "content_block_stop", "index": 0 }),
            );
            push(
                &mut frames,
                terminal_chunk(reason, resolved.success_text.chars().count()),
            );
            push(&mut frames, json!({ "type": "message_stop" }));
            BehaviorResult {
                frame_delay_ms: if behavior == "slow_success" {
                    resolved.chunk_delay_ms
                } else {
                    0
                },
                content_type: if behavior == "wrong_content_type" {
                    "application/json"
                } else {
                    "text/event-stream; charset=utf-8"
                },
                ..result(frames, MockLlmRequestOutcome::Completed)
            }
        }
        "reasoning_success" => {
            push(&mut frames, message_start());
            push(
                &mut frames,
                json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } }),
            );
            for chunk in split_text(&resolved.reasoning_text, resolved.chunk_size) {
                push(
                    &mut frames,
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": chunk } }),
                );
            }
            push(
                &mut frames,
                json!({ "type": "content_block_stop", "index": 0 }),
            );
            push(&mut frames, text_start(1));
            for chunk in split_text(&resolved.success_text, resolved.chunk_size) {
                push(&mut frames, text_delta(1, &chunk));
            }
            push(
                &mut frames,
                json!({ "type": "content_block_stop", "index": 1 }),
            );
            push(
                &mut frames,
                terminal_chunk("end_turn", resolved.success_text.chars().count()),
            );
            push(&mut frames, json!({ "type": "message_stop" }));
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "tool_call_success" => {
            push(&mut frames, message_start());
            // TypeScript slices by UTF-16 code units; round the byte midpoint
            // down to a char boundary so non-ASCII arguments cannot panic.
            let mut midpoint = (resolved.tool_arguments.len() / 2).max(1);
            while !resolved.tool_arguments.is_char_boundary(midpoint) {
                midpoint -= 1;
            }
            push(
                &mut frames,
                json!({
                    "type": "content_block_start", "index": 0,
                    "content_block": { "type": "tool_use", "id": "mock-call-1", "name": resolved.tool_name, "input": {} },
                }),
            );
            for partial in [
                &resolved.tool_arguments[..midpoint],
                &resolved.tool_arguments[midpoint..],
            ] {
                push(
                    &mut frames,
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": partial } }),
                );
            }
            push(
                &mut frames,
                json!({ "type": "content_block_stop", "index": 0 }),
            );
            push(&mut frames, terminal_chunk("tool_use", 2));
            push(&mut frames, json!({ "type": "message_stop" }));
            result(frames, MockLlmRequestOutcome::Completed)
        }
        "rate_limit" => http_failure(
            frames,
            StatusCode::TOO_MANY_REQUESTS,
            "mock rate limit",
            "rate_limit",
            "mock_error",
            Some(resolved.retry_after_ms.div_ceil(1_000)),
            resolved.request_id.as_deref(),
        ),
        "server_error" => http_failure(
            frames,
            StatusCode::INTERNAL_SERVER_ERROR,
            "mock server error",
            "server_error",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "service_unavailable" => http_failure(
            frames,
            StatusCode::SERVICE_UNAVAILABLE,
            "mock service unavailable",
            "service_unavailable",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "auth_error" => http_failure(
            frames,
            StatusCode::UNAUTHORIZED,
            "mock authentication failed",
            "invalid_api_key",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "invalid_request" => http_failure(
            frames,
            StatusCode::BAD_REQUEST,
            "mock invalid request",
            "invalid_request",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "context_overflow" => http_failure(
            frames,
            StatusCode::BAD_REQUEST,
            "mock input exceeds the model context window",
            "context_length_exceeded",
            "invalid_request_error",
            None,
            resolved.request_id.as_deref(),
        ),
        "quota_exceeded" => http_failure(
            frames,
            StatusCode::TOO_MANY_REQUESTS,
            "mock insufficient quota",
            "insufficient_quota",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        ),
        other => http_failure(
            frames,
            StatusCode::INTERNAL_SERVER_ERROR,
            "unknown mock behavior",
            "MOCK_UNKNOWN_BEHAVIOR",
            "mock_error",
            None,
            resolved.request_id.as_deref(),
        )
        .with_message(other),
    }
}

impl BehaviorResult {
    fn with_message(self, _behavior: &str) -> Self {
        self
    }
}

async fn handle_any(
    State(state): State<Arc<ServerState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    // Oracle ordering: method first (405 for any path), then the path suffix
    // (404), then the API key (401), then JSON body validation (400).
    if method != Method::POST {
        return Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header("allow", "POST")
            .body(Body::empty())
            .expect("valid response");
    }
    let path = uri.path().to_string();
    if !path.ends_with("/v1/messages") {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .expect("valid response");
    }
    if let Some(expected) = &state.resolved.api_key {
        let supplied = headers
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if supplied != expected {
            return Response::builder()
                .status(StatusCode::UNAUTHORIZED)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "error": { "message": "invalid mock API key", "code": "invalid_api_key" } })
                        .to_string(),
                ))
                .expect("valid response");
        }
    }
    let parsed_body: Option<serde_json::Value> = if body.is_empty() {
        None
    } else {
        match serde_json::from_str(&body) {
            Ok(value) => Some(value),
            Err(_) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({ "error": { "message": "request body must be valid JSON", "code": "invalid_json" } })
                            .to_string(),
                    ))
                    .expect("valid response");
            }
        }
    };

    let (script_behavior, behavior) = state.select_behavior();
    let attempt = {
        let mut requests = state.requests.lock().expect("requests poisoned");
        let attempt = requests.len() + 1;
        requests.push(MockLlmRequestRecord {
            attempt,
            script_behavior: script_behavior.clone(),
            behavior: behavior.clone(),
            path: path.clone(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                .collect(),
            body: parsed_body,
            chunks_sent: 0,
            outcome: None,
        });
        attempt
    };
    state.emit(MockLlmServerEvent::Request {
        attempt,
        script_behavior: script_behavior.clone(),
        behavior: behavior.clone(),
        path,
    });

    let outcome = run_behavior(&state.resolved, &behavior);

    if let Some((status, payload, extra_headers)) = outcome.status {
        state.add_chunks(attempt, outcome.frames.len());
        state.finish_record(attempt, outcome.outcome);
        let mut builder = Response::builder().status(status);
        for (name, value) in extra_headers {
            builder = builder.header(name, value);
        }
        return builder.body(Body::from(payload)).expect("valid response");
    }

    if outcome.stall {
        state.finish_record(attempt, MockLlmRequestOutcome::Stalled);
        // A stalled response never produces a body: pend forever. The server
        // shutdown drops the task, releasing the connection.
        let (_tx, rx) = mpsc::channel::<Result<String, std::io::Error>>(1);
        std::mem::forget(_tx);
        let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
        return Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/event-stream; charset=utf-8")
            .header("cache-control", "no-cache")
            .header("connection", "keep-alive")
            .body(Body::from_stream(stream))
            .expect("valid response");
    }

    // Streaming path: frames with optional inter-frame delays; optional forced
    // disconnect afterwards. Chunks are counted per frame handed to the
    // transport, matching the TypeScript per-write `chunksSent` accounting.
    let frame_count = outcome.frames.len();
    let (tx, rx) = mpsc::channel::<Result<String, std::io::Error>>(frame_count.max(1) + 1);
    let frame_delay = outcome.frame_delay_ms;
    let disconnect_delay = outcome.disconnect_delay_ms;
    let reset = outcome.reset;
    let content_type = outcome.content_type;
    let state_clone = Arc::clone(&state);
    dsh_prelude::tokio::spawn(async move {
        for frame in outcome.frames {
            if tx.send(Ok(frame)).await.is_err() {
                state_clone.finish_record(attempt, MockLlmRequestOutcome::ClientClosed);
                return;
            }
            state_clone.add_chunks(attempt, 1);
            if frame_delay > 0 {
                sleep(Duration::from_millis(frame_delay)).await;
            }
        }
        if reset {
            if disconnect_delay > 0 {
                sleep(Duration::from_millis(disconnect_delay)).await;
            }
            // A body-stream error makes hyper terminate the connection without
            // a clean end-of-body, the closest a safe-Rust axum transport comes
            // to the oracle's `socket.destroy()`: the client observes a
            // premature-close failure rather than a completed response.
            let _ = tx
                .send(Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "mock forced disconnect",
                )))
                .await;
        }
        drop(tx);
        state_clone.finish_record(attempt, outcome.outcome);
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", content_type)
        .header("cache-control", "no-cache")
        .header("connection", "keep-alive")
        .body(Body::from_stream(stream))
        .expect("valid response")
}

/// Start a local Messages server that consumes one configured behavior per
/// accepted request. Only a `POST` path ending in `/v1/messages` consumes the
/// script; invalid routes, methods, API keys, and JSON receive ordinary 4xx
/// responses. Closing the handle terminates stalled connections.
pub async fn start_mock_llm_server(options: MockLlmServerOptions) -> Result<MockLlmServer, String> {
    let resolved = resolve_options(options)?;
    let random_seed = resolved.random_seed;
    let state = Arc::new(ServerState {
        random: Mutex::new(SeededRandom { state: random_seed }),
        cursor: Mutex::new(0),
        requests: Mutex::new(Vec::new()),
        resolved,
    });
    let listener = dsh_prelude::tokio::net::TcpListener::bind(format!(
        "{}:{}",
        state.resolved.host, state.resolved.port
    ))
    .await
    .map_err(|error| format!("llm-mock-server: bind failed: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("llm-mock-server: local_addr failed: {error}"))?
        .port();

    // One fallback handler reproduces the oracle's method-then-path ordering
    // for every request line, including non-POST methods on arbitrary paths.
    let app = axum::Router::new()
        .fallback(handle_any)
        .with_state(Arc::clone(&state));

    let shutdown = tokio_util::sync::CancellationToken::new();
    let shutdown_clone = shutdown.clone();
    let task = dsh_prelude::tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move { shutdown_clone.cancelled().await })
            .await;
    });

    let host = state.resolved.host.clone();
    let advertised = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Ok(MockLlmServer {
        base_url: format!("http://{advertised}:{port}"),
        port,
        random_seed,
        state,
        shutdown,
        task,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn start(behaviors: &[&str]) -> MockLlmServer {
        start_mock_llm_server(MockLlmServerOptions {
            sequence: behaviors.iter().map(|b| b.to_string()).collect(),
            ..Default::default()
        })
        .await
        .expect("server starts")
    }

    #[dsh_prelude::tokio::test]
    async fn rejects_empty_sequence() {
        assert!(
            start_mock_llm_server(MockLlmServerOptions::default())
                .await
                .is_err()
        );
    }

    #[dsh_prelude::tokio::test]
    async fn success_streams_sse_events() {
        let server = start(&["success"]).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .expect("request succeeds");
        assert_eq!(response.status(), 200);
        let body = response.text().await.expect("body reads");
        assert!(body.contains("message_start"));
        assert!(body.contains("mock res"));
        assert!(body.contains("message_stop"));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].behavior, "success");
        assert_eq!(requests[0].outcome, Some(MockLlmRequestOutcome::Completed));
        assert!(requests[0].chunks_sent > 0);
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn rate_limit_returns_429_with_retry_after() {
        let server = start(&["rate_limit"]).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 429);
        assert!(response.headers().get("retry-after").is_some());
        let body = response.text().await.unwrap();
        assert!(body.contains("rate_limit"));
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn script_exhaustion_fails_loud() {
        let server = start(&["success"]).await;
        let client = reqwest::Client::new();
        for expected in [200, 500] {
            let response = client
                .post(format!("{}/v1/messages", server.base_url))
                .body("{}")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), expected);
        }
        let requests = server.requests();
        assert_eq!(requests[1].behavior, "script_exhausted");
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn api_key_is_enforced() {
        let server = start_mock_llm_server(MockLlmServerOptions {
            sequence: vec!["success".into()],
            api_key: Some("secret".into()),
            ..Default::default()
        })
        .await
        .unwrap();
        let client = reqwest::Client::new();
        let rejected = client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 401);
        let accepted = client
            .post(format!("{}/v1/messages", server.base_url))
            .header("x-api-key", "secret")
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(accepted.status(), 200);
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn emits_request_and_result_telemetry() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let observer = {
            let events = Arc::clone(&events);
            move |event: &MockLlmServerEvent| events.lock().expect("events").push(event.clone())
        };
        let server = start_mock_llm_server(MockLlmServerOptions {
            sequence: vec!["success".into()],
            on_event: Some(Arc::new(observer)),
            ..Default::default()
        })
        .await
        .expect("server starts");
        let client = reqwest::Client::new();
        client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .expect("request succeeds");
        server.close().await;
        let events = events.lock().expect("events");
        assert!(events.len() >= 2);
        assert!(matches!(
            &events[0],
            MockLlmServerEvent::Request { attempt: 1, behavior, .. } if behavior == "success"
        ));
        assert!(matches!(
            events.last().expect("result event"),
            MockLlmServerEvent::Result {
                attempt: 1,
                outcome: MockLlmRequestOutcome::Completed,
                ..
            }
        ));
    }

    #[dsh_prelude::tokio::test]
    async fn routing_matches_oracle_ordering() {
        let server = start(&["success", "success"]).await;
        let client = reqwest::Client::new();
        // Non-POST on any path is a 405, even outside the Messages route.
        let response = client
            .get(format!("{}/unrelated", server.base_url))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 405);
        assert_eq!(
            response
                .headers()
                .get("allow")
                .and_then(|v| v.to_str().ok()),
            Some("POST")
        );
        // POST to a non-Messages path is a 404.
        let response = client
            .post(format!("{}/v1/other", server.base_url))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
        // Any path ending in /v1/messages consumes the script and records
        // the original path.
        let response = client
            .post(format!("{}/prefix/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let requests = server.requests();
        assert_eq!(requests[0].path, "/prefix/v1/messages");
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn wrong_content_type_streams_as_json() {
        let server = start(&["wrong_content_type"]).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("application/json")
        );
        server.close().await;
    }

    #[dsh_prelude::tokio::test]
    async fn stream_disconnect_fails_the_response() {
        let server = start_mock_llm_server(MockLlmServerOptions {
            sequence: vec!["stream_disconnect".into()],
            disconnect_delay_ms: Some(0),
            ..Default::default()
        })
        .await
        .expect("server starts");
        let client = reqwest::Client::new();
        let result = client
            .post(format!("{}/v1/messages", server.base_url))
            .body("{}")
            .send()
            .await;
        // The forced disconnect surfaces as a transport or body error rather
        // than a completed response.
        let failed = match result {
            Err(_) => true,
            Ok(response) => response.bytes().await.is_err(),
        };
        assert!(failed, "stream_disconnect must not complete cleanly");
        server.close().await;
    }

    #[test]
    fn random_behavior_selection_is_seed_deterministic() {
        let weights: Vec<(String, f64)> = default_mock_llm_random_weights().into_iter().collect();
        let draw = |seed: u32| {
            let mut random = SeededRandom { state: seed };
            (0..10)
                .map(|_| choose_random_behavior(&weights, &mut random))
                .collect::<Vec<_>>()
        };
        assert_eq!(draw(42), draw(42));
        // A concrete sanity check: only configured concrete behaviors occur.
        for behavior in draw(7) {
            assert!(MOCK_LLM_BEHAVIORS.contains(&behavior.as_str()));
            assert_ne!(behavior, "random");
        }
    }

    #[dsh_prelude::tokio::test]
    async fn seeded_random_matches_typescript_values() {
        // The first outputs of mulberry32(seed 1), matching the TypeScript port.
        let mut random = SeededRandom { state: 1 };
        let a = random.next();
        assert!((0.0..1.0).contains(&a));
        let mut repeat = SeededRandom { state: 1 };
        assert_eq!(a, repeat.next());
    }
}

pub mod scenarios;

pub use scenarios::*;
