//! Platform-neutral reasoning-chunk stress harness model.
//!
//! The browser stress test is opt-in process/UI validation, not product UI. This
//! module preserves its externally paced adapter state machine, exact counters,
//! chunk text, lifecycle errors, and stream event shapes so the native GPUI
//! responsiveness stress harness can drive the same storm.

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, Mutex, MutexGuard};

use dsh_prelude::futures::{Stream, stream};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::{Notify, oneshot};

pub const CHUNK_COUNT: usize = 100_000;
pub const CHUNKS_PER_INTERVAL: usize = 128;
pub const CHUNK_INTERVAL_MS: u64 = 16;
pub const MAIN_THREAD_DELAY_BUDGET_MS: u64 = 250;
pub const PROVIDER: &str = "reasoning-stress-test";
pub const MODEL: &str = "reasoning-storm";
pub const MARKER: &str = "REASONING_STRESS_COMPLETE:100000";
pub const NO_BATCH_ERROR: &str = "reasoning stress adapter has no batch awaiting release";
pub const BATCH_IN_FLIGHT_ERROR: &str =
    "reasoning stress adapter accepts one batch release at a time";
pub const ONE_CALL_ERROR: &str = "reasoning stress adapter accepts one model call";

/// Stress adapter failure. Messages intentionally match the TypeScript errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StressError(pub String);

impl Display for StressError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl Error for StressError {}

/// Counters observed outside the browser/native window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningChunkStormState {
    pub chunk_count: usize,
    pub chunks_per_interval: usize,
    pub interval_ms: u64,
    pub emitted: usize,
    pub marker: String,
    pub emitting: bool,
}

#[derive(Debug, Default)]
struct Shared {
    release_batch: Option<oneshot::Sender<()>>,
    resolve_batch: Option<oneshot::Sender<()>>,
    batch_in_flight: bool,
    finish_requested: bool,
    emitted: usize,
    emitting: bool,
    started: bool,
    completed: bool,
}

/// Final reasoning block payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningBlock {
    #[serde(rename = "type")]
    pub block_type: &'static str,
    pub text: String,
}

/// Terminal stop reason payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishReason {
    pub kind: &'static str,
}

/// Stream chunks emitted by the stress model, preserving the LLM wire shapes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StressStreamChunk {
    #[serde(rename = "block-start")]
    BlockStart {
        index: usize,
        #[serde(rename = "blockType")]
        block_type: &'static str,
    },
    #[serde(rename = "reasoning-delta")]
    ReasoningDelta { index: usize, text: String },
    #[serde(rename = "block-end")]
    BlockEnd { index: usize, block: ReasoningBlock },
    #[serde(rename = "finish")]
    Finish { reason: FinishReason },
}

/// Externally paced model stream whose counters are observed outside the UI.
pub struct ReasoningStressAdapter {
    shared: Mutex<Shared>,
    started_notify: Notify,
    completed_notify: Notify,
    finish_notify: Notify,
}

impl Default for ReasoningStressAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ReasoningStressAdapter {
    pub fn new() -> Self {
        Self {
            shared: Mutex::new(Shared::default()),
            started_notify: Notify::new(),
            completed_notify: Notify::new(),
            finish_notify: Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().expect("stress adapter mutex poisoned")
    }

    /// Request the final block end and finish event, releasing any waiting batch.
    pub fn finish(&self) {
        let release = {
            let mut shared = self.lock();
            shared.finish_requested = true;
            shared.release_batch.take()
        };
        if let Some(release) = release {
            let _ = release.send(());
        }
        self.finish_notify.notify_one();
    }

    /// Release one paced batch and wait until the stream has delivered it.
    pub async fn emit_next_batch(&self) -> Result<(), StressError> {
        let (release, delivered) = {
            let mut shared = self.lock();
            if !shared.emitting || shared.release_batch.is_none() {
                return Err(StressError(NO_BATCH_ERROR.into()));
            }
            if shared.batch_in_flight {
                return Err(StressError(BATCH_IN_FLIGHT_ERROR.into()));
            }
            shared.batch_in_flight = true;
            let (resolve_batch, delivered) = oneshot::channel();
            shared.resolve_batch = Some(resolve_batch);
            let release = shared
                .release_batch
                .take()
                .expect("checked immediately above");
            (release, delivered)
        };
        let _ = release.send(());
        delivered.await.map_err(|_| {
            StressError("reasoning stress adapter stream dropped before batch delivery".into())
        })
    }

    pub fn state(&self) -> ReasoningChunkStormState {
        let shared = self.lock();
        ReasoningChunkStormState {
            chunk_count: CHUNK_COUNT,
            chunks_per_interval: CHUNKS_PER_INTERVAL,
            interval_ms: CHUNK_INTERVAL_MS,
            emitted: shared.emitted,
            marker: MARKER.into(),
            emitting: shared.emitting,
        }
    }

    /// Wait for the first batch to be requested by the model stream.
    pub async fn started(&self) {
        loop {
            let notified = self.started_notify.notified();
            if self.lock().started {
                return;
            }
            notified.await;
        }
    }

    /// Wait until every scheduled reasoning delta has been emitted.
    pub async fn completed(&self) {
        loop {
            let notified = self.completed_notify.notified();
            if self.lock().completed {
                return;
            }
            notified.await;
        }
    }

    /// Stream the paced reasoning storm. The returned stream is lazy exactly
    /// like the TypeScript async generator: waiting, batch accounting, and
    /// mutation advance only as the consumer polls events.
    pub fn stream(
        self: &Arc<Self>,
    ) -> impl Stream<Item = Result<StressStreamChunk, StressError>> + Send + use<> {
        let initial = StressStreamState {
            adapter: Arc::clone(self),
            phase: StressPhase::Start,
            parts: Vec::new(),
        };
        stream::unfold(initial, |state| async move {
            next_stress_event(state)
                .await
                .map(|(event, next)| (event, next))
        })
    }
}

enum StressPhase {
    Start,
    Waiting,
    Batch { end: usize, pending_yield: bool },
    AfterLoop,
    FinishGate,
    FinishEvent,
    Done,
}

struct StressStreamState {
    adapter: Arc<ReasoningStressAdapter>,
    phase: StressPhase,
    parts: Vec<String>,
}

fn reasoning_text(index: usize) -> String {
    if index == CHUNK_COUNT - 1 {
        format!("\n{MARKER}")
    } else if index % 64 == 63 {
        "推理\n".into()
    } else {
        "推理".into()
    }
}

async fn next_stress_event(
    mut state: StressStreamState,
) -> Option<(Result<StressStreamChunk, StressError>, StressStreamState)> {
    loop {
        match state.phase {
            StressPhase::Start => {
                let invalid = {
                    let shared = state.adapter.lock();
                    shared.emitting || shared.emitted != 0
                };
                if invalid {
                    state.phase = StressPhase::Done;
                    return Some((Err(StressError(ONE_CALL_ERROR.into())), state));
                }
                state.adapter.lock().emitting = true;
                state.phase = StressPhase::Waiting;
                return Some((
                    Ok(StressStreamChunk::BlockStart {
                        index: 0,
                        block_type: "reasoning",
                    }),
                    state,
                ));
            }
            StressPhase::Waiting => {
                if state.adapter.lock().emitted >= CHUNK_COUNT {
                    state.phase = StressPhase::AfterLoop;
                    continue;
                }
                let (release, receiver) = oneshot::channel();
                let already_finished = {
                    let mut shared = state.adapter.lock();
                    shared.release_batch = Some(release);
                    if shared.emitted == 0 && !shared.started {
                        shared.started = true;
                        state.adapter.started_notify.notify_one();
                    }
                    shared.finish_requested
                };
                if !already_finished {
                    if receiver.await.is_err() {
                        state.phase = StressPhase::Done;
                        return Some((
                            Err(StressError(
                                "reasoning stress adapter batch release channel closed".into(),
                            )),
                            state,
                        ));
                    }
                }
                if state.adapter.lock().finish_requested {
                    state.phase = StressPhase::AfterLoop;
                    continue;
                }
                let end = (state.adapter.lock().emitted + CHUNKS_PER_INTERVAL).min(CHUNK_COUNT);
                state.phase = StressPhase::Batch {
                    end,
                    pending_yield: false,
                };
            }
            StressPhase::Batch { end, pending_yield } => {
                if pending_yield {
                    state.adapter.lock().emitted += 1;
                    state.phase = StressPhase::Batch {
                        end,
                        pending_yield: false,
                    };
                    continue;
                }
                let next = {
                    let mut shared = state.adapter.lock();
                    if shared.emitted < end {
                        let index = shared.emitted;
                        let text = reasoning_text(index);
                        Some((index, text))
                    } else {
                        shared.batch_in_flight = false;
                        if let Some(resolve) = shared.resolve_batch.take() {
                            let _ = resolve.send(());
                        }
                        None
                    }
                };
                if let Some((_, text)) = next {
                    state.parts.push(text.clone());
                    state.phase = StressPhase::Batch {
                        end,
                        pending_yield: true,
                    };
                    return Some((
                        Ok(StressStreamChunk::ReasoningDelta { index: 0, text }),
                        state,
                    ));
                }
                state.phase = StressPhase::Waiting;
            }
            StressPhase::AfterLoop => {
                {
                    let mut shared = state.adapter.lock();
                    shared.emitting = false;
                    if shared.emitted == CHUNK_COUNT && !shared.completed {
                        shared.completed = true;
                        state.adapter.completed_notify.notify_one();
                    }
                }
                state.phase = StressPhase::FinishGate;
            }
            StressPhase::FinishGate => {
                loop {
                    let notified = state.adapter.finish_notify.notified();
                    if state.adapter.lock().finish_requested {
                        break;
                    }
                    notified.await;
                }
                state.phase = StressPhase::FinishEvent;
                return Some((
                    Ok(StressStreamChunk::BlockEnd {
                        index: 0,
                        block: ReasoningBlock {
                            block_type: "reasoning",
                            text: state.parts.join(""),
                        },
                    }),
                    state,
                ));
            }
            StressPhase::FinishEvent => {
                state.phase = StressPhase::Done;
                return Some((
                    Ok(StressStreamChunk::Finish {
                        reason: FinishReason { kind: "stop" },
                    }),
                    state,
                ));
            }
            StressPhase::Done => return None,
        }
    }
}

/// Heartbeat probe facts installed by the browser stress test.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StressProbe {
    pub interval_id: u64,
    pub interval_ms: u64,
    pub last_tick_at: f64,
    pub max_delay_ms: f64,
    pub samples: u64,
    pub interaction_due_at: f64,
    pub interaction_handled_at: Option<f64>,
}

impl StressProbe {
    /// Initial probe installed by the stress page script.
    pub fn new(now: f64) -> Self {
        Self {
            interval_id: 0,
            interval_ms: 50,
            last_tick_at: now,
            max_delay_ms: 0.0,
            samples: 0,
            interaction_due_at: now + 1_000.0,
            interaction_handled_at: None,
        }
    }

    pub fn tick(&mut self, at: f64) {
        self.max_delay_ms = self
            .max_delay_ms
            .max(at - self.last_tick_at - self.interval_ms as f64);
        self.last_tick_at = at;
        self.samples += 1;
    }

    pub fn handle_interaction(&mut self, at: f64) {
        if self.interaction_handled_at.is_none() {
            self.interaction_handled_at = Some(at);
        }
    }

    pub fn interaction_delay_ms(&self) -> Option<f64> {
        self.interaction_handled_at
            .map(|handled| handled - self.interaction_due_at)
    }
}

/// Browser-side heartbeat/interaction measurements evaluated by the stress test.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StressBrowserReport {
    pub max_main_thread_delay_ms: f64,
    pub interaction_delay_ms: Option<f64>,
    pub heartbeat_samples: u64,
}

impl StressBrowserReport {
    pub fn from_probe(probe: &StressProbe) -> Self {
        Self {
            max_main_thread_delay_ms: probe.max_delay_ms.max(0.0),
            interaction_delay_ms: probe.interaction_delay_ms(),
            heartbeat_samples: probe.samples,
        }
    }
}

/// Complete report printed as `reasoning-chunk stress report: <json>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningStressReport {
    pub chunk_count: usize,
    pub chunks_per_interval: usize,
    pub interval_ms: u64,
    pub emitted: usize,
    pub marker: String,
    pub emitting: bool,
    pub max_main_thread_delay_ms: f64,
    pub interaction_delay_ms: Option<f64>,
    pub heartbeat_samples: u64,
}

impl ReasoningStressReport {
    pub fn new(state: ReasoningChunkStormState, browser: StressBrowserReport) -> Self {
        Self {
            chunk_count: state.chunk_count,
            chunks_per_interval: state.chunks_per_interval,
            interval_ms: state.interval_ms,
            emitted: state.emitted,
            marker: state.marker,
            emitting: state.emitting,
            max_main_thread_delay_ms: browser.max_main_thread_delay_ms,
            interaction_delay_ms: browser.interaction_delay_ms,
            heartbeat_samples: browser.heartbeat_samples,
        }
    }

    /// Evaluate the non-framework assertions and return exact expectation failures.
    pub fn expectation_failures(&self) -> Vec<String> {
        let encoded =
            || dsh_prelude::serde_json::to_string(self).expect("stress report is serializable");
        let mut failures = Vec::new();
        if self.chunk_count != CHUNK_COUNT
            || self.chunks_per_interval != CHUNKS_PER_INTERVAL
            || self.interval_ms != CHUNK_INTERVAL_MS
            || self.emitted != CHUNK_COUNT
        {
            failures.push(format!("stress report counters differ: {}", encoded()));
        }
        if self.heartbeat_samples == 0 {
            failures.push(format!("stress heartbeat did not sample: {}", encoded()));
        }
        let Some(interaction_delay) = self.interaction_delay_ms else {
            failures.push(format!(
                "scheduled interaction was not handled: {}",
                encoded()
            ));
            return failures;
        };
        if self.max_main_thread_delay_ms >= MAIN_THREAD_DELAY_BUDGET_MS as f64 {
            failures.push(format!(
                "main-thread heartbeat delay exceeded budget: {}",
                encoded()
            ));
        }
        if interaction_delay >= MAIN_THREAD_DELAY_BUDGET_MS as f64 {
            failures.push(format!(
                "scheduled interaction delay exceeded budget: {}",
                encoded()
            ));
        }
        failures
    }
}

/// Serialize the exact stdout line emitted by the stress test.
pub fn reasoning_stress_report_line(report: &ReasoningStressReport) -> String {
    format!(
        "reasoning-chunk stress report: {}
",
        dsh_prelude::serde_json::to_string(report).expect("stress report is serializable")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_and_probe_are_exact() {
        assert_eq!(CHUNK_COUNT, 100_000);
        assert_eq!(MARKER, "REASONING_STRESS_COMPLETE:100000");
        let mut probe = StressProbe::new(100.0);
        assert_eq!(probe.interaction_due_at, 1_100.0);
        probe.tick(160.0);
        assert_eq!(probe.max_delay_ms, 10.0);
        probe.handle_interaction(1_200.0);
        probe.handle_interaction(1_300.0);
        assert_eq!(probe.interaction_delay_ms(), Some(100.0));
    }

    #[test]
    fn chunk_text_has_the_newline_marker_and_final_marker() {
        assert_eq!(reasoning_text(0), "推理");
        assert_eq!(reasoning_text(63), "推理\n");
        assert_eq!(reasoning_text(CHUNK_COUNT - 1), format!("\n{MARKER}"));
    }

    #[test]
    fn report_line_and_budget_validation_match_the_stress_test() {
        let adapter = ReasoningStressAdapter::new();
        let mut state = adapter.state();
        state.emitted = CHUNK_COUNT;
        let browser = StressBrowserReport {
            max_main_thread_delay_ms: 20.0,
            interaction_delay_ms: Some(30.0),
            heartbeat_samples: 2,
        };
        let report = ReasoningStressReport::new(state, browser);
        assert!(report.expectation_failures().is_empty());
        let line = reasoning_stress_report_line(&report);
        assert!(line.starts_with("reasoning-chunk stress report: {"));
        assert!(line.contains(r#""chunkCount":100000"#));
        assert!(line.ends_with(
            "}
"
        ));
    }

    #[test]
    fn state_shape_matches_the_browser_report_keys() {
        let adapter = ReasoningStressAdapter::new();
        let state = adapter.state();
        assert_eq!(state.chunk_count, CHUNK_COUNT);
        assert_eq!(state.chunks_per_interval, CHUNKS_PER_INTERVAL);
        assert_eq!(state.interval_ms, CHUNK_INTERVAL_MS);
        assert_eq!(state.emitted, 0);
        assert_eq!(state.marker, MARKER);
        assert!(!state.emitting);
    }

    #[dsh_prelude::tokio::test]
    async fn first_batch_is_externally_paced_and_post_yield_counted() {
        use dsh_prelude::futures::StreamExt;
        use dsh_prelude::tokio::sync::mpsc;
        use std::time::Duration;

        let adapter = Arc::new(ReasoningStressAdapter::new());
        let mut stream = Box::pin(adapter.stream());
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let driver = dsh_prelude::tokio::spawn(async move {
            while let Some(event) = stream.next().await {
                if events_tx.send(event).is_err() {
                    break;
                }
            }
        });

        assert!(matches!(
            events_rx.recv().await,
            Some(Ok(StressStreamChunk::BlockStart { index: 0, .. }))
        ));
        dsh_prelude::tokio::time::timeout(Duration::from_secs(1), adapter.started())
            .await
            .expect("stream registers its first batch");
        let emitter = dsh_prelude::tokio::spawn({
            let adapter = Arc::clone(&adapter);
            async move { adapter.emit_next_batch().await }
        });

        assert!(matches!(
            events_rx.recv().await,
            Some(Ok(StressStreamChunk::ReasoningDelta { .. }))
        ));
        for _ in 1..CHUNKS_PER_INTERVAL {
            assert!(matches!(
                events_rx.recv().await,
                Some(Ok(StressStreamChunk::ReasoningDelta { .. }))
            ));
        }
        dsh_prelude::tokio::time::timeout(Duration::from_secs(1), emitter)
            .await
            .expect("batch delivery settles")
            .expect("emitter task")
            .expect("batch release");
        assert_eq!(adapter.state().emitted, CHUNKS_PER_INTERVAL);

        adapter.finish();
        assert!(matches!(
            events_rx.recv().await,
            Some(Ok(StressStreamChunk::BlockEnd { .. }))
        ));
        assert!(matches!(
            events_rx.recv().await,
            Some(Ok(StressStreamChunk::Finish { .. }))
        ));
        drop(events_rx);
        driver.abort();
    }
}
