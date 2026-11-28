//! Byte-bounded, count-batched Session-log reporter.
//!
//! This is the native implementation of the narrow `ctx.otel.createSessionLogReporter`
//! facade consumed by the TypeScript backend. It is deliberately local to this
//! unit until the `dsh-telemetry-otel` migration unit exposes its owning API.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::{self, sync::watch};

use super::{
    otlp::{InstrumentationScope, OtlpHttpJsonExporter, OtlpLogRecord, serialize_logs_request},
    types::{LogExporterOptions, SessionLogProcessorOptions, TelemetryAttributeValue},
};

/// Collector request ceiling in uncompressed UTF-8 bytes, including the OTLP envelope.
pub const SESSION_LOG_MAX_REQUEST_BYTES: u64 = 4_000_000;
const MAX_PROCESSOR_VALUE: f64 = 2_147_483_647.0;

/// Diagnostic callback required by the reporter. The error string never
/// contains record content beyond sizes and transport status.
pub type SessionLogFailureHook = Arc<dyn Fn(String, Option<String>) + Send + Sync>;

/// Session-log transport and byte/count queue settings.
#[derive(Clone)]
pub struct SessionLogOptions {
    pub exporter: LogExporterOptions,
    pub processor: Option<SessionLogProcessorOptions>,
    pub max_request_bytes: Option<f64>,
    pub scope: InstrumentationScope,
    pub resource_attributes: BTreeMap<String, TelemetryAttributeValue>,
    pub on_failure: SessionLogFailureHook,
}

/// One canonical event with its separately owned Session identity and redacted payload.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionLogRecord {
    pub session_id: String,
    /// Complete serialized event envelope; `data` is the capture policy's exported copy.
    pub event: Value,
    pub attributes: BTreeMap<String, TelemetryAttributeValue>,
    /// Omitted values use INFO (severity number 9).
    pub severity_number: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedSessionLogProcessorConfig {
    pub max_queue_size: u64,
    pub max_export_batch_size: u64,
    pub scheduled_delay_millis: u64,
    pub export_timeout_millis: u64,
}

fn positive_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value >= 1.0 && value <= MAX_PROCESSOR_VALUE
}

fn processor_value(
    processor: Option<&SessionLogProcessorOptions>,
    key: &'static str,
    default: u64,
) -> Result<u64, String> {
    let raw = match key {
        "maxQueueSize" => processor.and_then(|options| options.max_queue_size),
        "maxExportBatchSize" => processor.and_then(|options| options.max_export_batch_size),
        "scheduledDelayMillis" => processor.and_then(|options| options.scheduled_delay_millis),
        "exportTimeoutMillis" => processor.and_then(|options| options.export_timeout_millis),
        _ => unreachable!("fixed processor key"),
    };
    if let Some(value) = raw {
        if !positive_integer(value) {
            return Err(format!(
                "session log processor.{key} must be a positive integer no greater than 2147483647"
            ));
        }
        return Ok(value as u64);
    }
    Ok(default)
}

/// Validate byte and queue settings before constructing the SDK-equivalent pipeline.
pub fn resolve_session_log_limits(
    max_request_bytes: Option<f64>,
    processor: Option<&SessionLogProcessorOptions>,
) -> Result<(u64, ResolvedSessionLogProcessorConfig), String> {
    let limit = max_request_bytes.unwrap_or(SESSION_LOG_MAX_REQUEST_BYTES as f64);
    if !limit.is_finite()
        || limit.fract() != 0.0
        || limit < 1.0
        || limit > SESSION_LOG_MAX_REQUEST_BYTES as f64
    {
        return Err(format!(
            "session log maxRequestBytes must be an integer between 1 and {SESSION_LOG_MAX_REQUEST_BYTES}"
        ));
    }
    let max_queue_size = processor_value(processor, "maxQueueSize", 2_048)?;
    let max_export_batch_size = processor_value(processor, "maxExportBatchSize", 512)?;
    let scheduled_delay_millis = processor_value(processor, "scheduledDelayMillis", 1_000)?;
    let export_timeout_millis = processor_value(processor, "exportTimeoutMillis", 30_000)?;
    if max_export_batch_size > max_queue_size {
        return Err("session log maxExportBatchSize must not exceed maxQueueSize".to_owned());
    }
    Ok((
        limit as u64,
        ResolvedSessionLogProcessorConfig {
            max_queue_size,
            max_export_batch_size,
            scheduled_delay_millis,
            export_timeout_millis,
        },
    ))
}

#[derive(Debug)]
struct QueuedRecord {
    record: OtlpLogRecord,
    bytes: usize,
}

#[derive(Debug)]
struct ProcessorState {
    queue: VecDeque<QueuedRecord>,
    bytes: usize,
    active: bool,
    stopped: bool,
    shutdown_started: bool,
    timer_generation: u64,
    state_version: u64,
}

struct ProcessorInner {
    state: Mutex<ProcessorState>,
    state_updates: watch::Sender<u64>,
    exporter: OtlpHttpJsonExporter,
    resource_attributes: BTreeMap<String, TelemetryAttributeValue>,
    scope: InstrumentationScope,
    limit: u64,
    config: ResolvedSessionLogProcessorConfig,
    on_failure: SessionLogFailureHook,
}

impl ProcessorInner {
    fn touch(&self, state: &mut ProcessorState) {
        state.state_version = state.state_version.wrapping_add(1);
        self.state_updates.send_replace(state.state_version);
    }

    fn warn(&self, message: &str, error: Option<String>) {
        (self.on_failure)(message.to_owned(), error);
    }

    fn start_flush(self: &Arc<Self>) {
        let should_spawn = {
            let mut state = self
                .state
                .lock()
                .expect("session telemetry processor poisoned");
            state.timer_generation = state.timer_generation.wrapping_add(1);
            if state.active || state.queue.is_empty() || state.stopped {
                false
            } else {
                state.active = true;
                self.touch(&mut state);
                true
            }
        };
        if !should_spawn {
            return;
        }
        let inner = Arc::clone(self);
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move { inner.drain().await });
            }
            Err(_) => {
                let mut state = self
                    .state
                    .lock()
                    .expect("session telemetry processor poisoned");
                state.active = false;
                self.touch(&mut state);
                drop(state);
                self.warn(
                    "Session log export failed",
                    Some("no Tokio runtime is available for the native exporter".to_owned()),
                );
            }
        }
    }

    async fn drain(self: Arc<Self>) {
        loop {
            let (batch, batch_bytes) = {
                let mut state = self
                    .state
                    .lock()
                    .expect("session telemetry processor poisoned");
                if state.stopped || state.queue.is_empty() {
                    state.active = false;
                    self.touch(&mut state);
                    return;
                }
                let mut bytes = 0_u64;
                let mut count = 0_u64;
                for entry in &state.queue {
                    if count == self.config.max_export_batch_size
                        || bytes + entry.bytes as u64 > self.limit
                    {
                        break;
                    }
                    bytes += entry.bytes as u64;
                    count += 1;
                }
                let mut batch = Vec::with_capacity(count as usize);
                let mut batch_bytes = 0_usize;
                for _ in 0..count {
                    if let Some(entry) = state.queue.pop_front() {
                        batch_bytes += entry.bytes;
                        batch.push(entry.record);
                    }
                }
                state.bytes = state.bytes.saturating_sub(batch_bytes);
                self.touch(&mut state);
                (batch, batch_bytes)
            };
            if batch.is_empty() {
                continue;
            }
            if let Err(error) = self.export_batch(batch).await {
                self.warn("Session log export failed", Some(error));
            }
            let _ = batch_bytes;
        }
    }

    async fn export_batch(&self, batch: Vec<OtlpLogRecord>) -> Result<(), String> {
        let mut export = Box::pin(self.exporter.export(
            &self.resource_attributes,
            &self.scope,
            &batch,
        ));
        let mut watchdog = Box::pin(tokio::time::sleep(Duration::from_millis(
            self.config.export_timeout_millis,
        )));
        dsh_prelude::tokio::select! {
            result = &mut export => result,
            _ = &mut watchdog => {
                self.warn(
                    "Session log request exceeded exportTimeoutMillis; waiting for transport settlement",
                    None,
                );
                export.await
            }
        }
    }
}

/// Owns feedback-authorized Session logs; no product-event provider or queue is mounted.
pub struct SessionLogReporter {
    inner: Arc<ProcessorInner>,
}

impl SessionLogReporter {
    /// Construct the explicit transport and queue after validating every owned limit.
    pub fn new(options: SessionLogOptions) -> Result<Self, String> {
        let (limit, config) =
            resolve_session_log_limits(options.max_request_bytes, options.processor.as_ref())?;
        let url = options
            .exporter
            .url
            .as_deref()
            .ok_or_else(|| "session log exporter.url is required".to_owned())?;
        let exporter = OtlpHttpJsonExporter::new(&options.exporter, url)?;
        let (state_updates, _) = watch::channel(0_u64);
        Ok(Self {
            inner: Arc::new(ProcessorInner {
                state: Mutex::new(ProcessorState {
                    queue: VecDeque::new(),
                    bytes: 0,
                    active: false,
                    stopped: false,
                    shutdown_started: false,
                    timer_generation: 0,
                    state_version: 0,
                }),
                state_updates,
                exporter,
                resource_attributes: options.resource_attributes,
                scope: options.scope,
                limit,
                config,
                on_failure: options.on_failure,
            }),
        })
    }

    /// Enqueue one complete event without acknowledging network delivery.
    pub fn report_session_log(&self, record: SessionLogRecord) {
        enum Rejection {
            Full,
            Oversized(usize),
        }

        let severity_number = record.severity_number.unwrap_or(9);
        let severity_text = severity_text(severity_number).to_owned();
        let content = match dsh_prelude::serde_json::to_string(&record.event) {
            Ok(content) => content,
            Err(error) => {
                self.inner.warn(
                    "Session log serialization failed; record rejected",
                    Some(error.to_string()),
                );
                return;
            }
        };
        let time_millis = record
            .event
            .get("time")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as u128;
        let mut attributes = record.attributes;
        attributes.insert(
            "sessionId".to_owned(),
            TelemetryAttributeValue::String(record.session_id),
        );
        attributes.insert(
            "content".to_owned(),
            TelemetryAttributeValue::String(content),
        );
        let log_record = OtlpLogRecord {
            time_unix_nano: time_millis * 1_000_000,
            observed_time_unix_nano: time_millis * 1_000_000,
            severity_number,
            severity_text,
            event_name: "session-log".to_owned(),
            body: "session-log".to_owned(),
            attributes,
        };

        let mut timer_generation = None;
        let mut start_now = false;
        let rejection = {
            let mut state = self
                .inner
                .state
                .lock()
                .expect("session telemetry processor poisoned");
            if state.stopped || state.shutdown_started {
                return;
            }
            if state.queue.len() as u64 >= self.inner.config.max_queue_size {
                Some(Rejection::Full)
            } else {
                let serialized = match serialize_logs_request(
                    &self.inner.resource_attributes,
                    &self.inner.scope,
                    std::slice::from_ref(&log_record),
                ) {
                    Ok(serialized) => serialized,
                    Err(error) => {
                        drop(state);
                        self.inner.warn(
                            "Session log serialization failed; record rejected",
                            Some(error),
                        );
                        return;
                    }
                };
                let bytes = serialized.len();
                if bytes as u64 > self.inner.limit {
                    Some(Rejection::Oversized(bytes))
                } else {
                    state.queue.push_back(QueuedRecord {
                        record: log_record,
                        bytes,
                    });
                    state.bytes += bytes;
                    self.inner.touch(&mut state);
                    if !state.active
                        && (state.queue.len() as u64 >= self.inner.config.max_export_batch_size
                            || state.bytes as u64 >= self.inner.limit)
                    {
                        start_now = true;
                    } else if !state.active {
                        state.timer_generation = state.timer_generation.wrapping_add(1);
                        timer_generation = Some(state.timer_generation);
                    }
                    None
                }
            }
        };

        match rejection {
            Some(Rejection::Full) => {
                self.inner
                    .warn("Session log queue is full; record rejected", None);
                return;
            }
            Some(Rejection::Oversized(bytes)) => {
                self.inner.warn(
                    "Session log record rejected; content was not truncated",
                    Some(format!(
                        "Session log record exceeds maxRequestBytes: {bytes} > {}",
                        self.inner.limit
                    )),
                );
                return;
            }
            None => {}
        }

        if start_now {
            self.inner.clone().start_flush();
        } else if let Some(generation) = timer_generation {
            let inner = self.inner.clone();
            let delay = self.inner.config.scheduled_delay_millis;
            match tokio::runtime::Handle::try_current() {
                Ok(handle) => {
                    handle.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                        let current = {
                            let state = inner
                                .state
                                .lock()
                                .expect("session telemetry processor poisoned");
                            !state.active
                                && !state.stopped
                                && !state.queue.is_empty()
                                && state.timer_generation == generation
                        };
                        if current {
                            inner.start_flush();
                        }
                    });
                }
                Err(_) => {
                    inner.warn(
                        "Session log export failed",
                        Some("no Tokio runtime is available for the export timer".to_owned()),
                    );
                }
            }
        }
    }

    /// Flush currently queued records. In-flight transport is never cancelled.
    pub async fn force_flush(&self) {
        self.inner.clone().start_flush();
        let mut updates = self.inner.state_updates.subscribe();
        loop {
            let done = {
                let state = self
                    .inner
                    .state
                    .lock()
                    .expect("session telemetry processor poisoned");
                !state.active && (state.queue.is_empty() || state.stopped)
            };
            if done || updates.changed().await.is_err() {
                return;
            }
        }
    }

    /// Stop queued requests after the owning backend's shutdown deadline; an
    /// active transport may still settle, but no queued request may start.
    pub fn stop_pending(&self) {
        let mut state = self
            .inner
            .state
            .lock()
            .expect("session telemetry processor poisoned");
        state.stopped = true;
        state.queue.clear();
        state.bytes = 0;
        state.timer_generation = state.timer_generation.wrapping_add(1);
        self.inner.touch(&mut state);
    }

    /// Drain queued requests and reach transport quiescence. Records reported
    /// after shutdown has begun are ignored, as they are by the SDK provider.
    pub async fn shutdown(&self) {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .expect("session telemetry processor poisoned");
            state.shutdown_started = true;
            self.inner.touch(&mut state);
        }
        self.force_flush().await;
    }
}

fn severity_text(number: u32) -> &'static str {
    match number {
        1..=4 => "TRACE",
        5..=8 => "DEBUG",
        9..=12 => "INFO",
        13..=16 => "WARN",
        17..=20 => "ERROR",
        21..=24 => "FATAL",
        _ => "INFO",
    }
}
