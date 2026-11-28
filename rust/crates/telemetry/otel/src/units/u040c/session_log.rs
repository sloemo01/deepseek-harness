//! Session-log records in an independent byte-bounded OTLP queue.
//!
//! Rust migration of `packages/telemetry/otel/src/session-log.ts`. The TypeScript processor
//! runs inside the single-threaded SDK event loop; this port uses one dedicated actor task
//! per channel, which provides the same strictly ordered, one-request-in-flight semantics:
//! emits are measured and enqueued in order, exactly one export is active at a time, and
//! records arriving during an in-flight export join the same drain.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::units::u040c::otlp_json::serialize_request;
use crate::units::u040c::transport::{ExportError, LogExporterOptions, OtlpLogExporter};
use crate::units::u040c::types::{AttributeValue, Attributes, LogRecord, Scope, SeverityNumber};

/// Collector request ceiling in uncompressed UTF-8 bytes, including the OTLP envelope.
pub const SESSION_LOG_MAX_REQUEST_BYTES: usize = 4_000_000;

/// Cross-lane facade for the branded `SessionId` of `@deepseek-ai/dsh-session`.
///
/// The Rust session-format unit owns the canonical branded id; this channel only needs an
/// opaque, non-empty string it never interprets, so the facade is a newtype. The integrator
/// should convert at the channel boundary and may replace this type with a re-export once
/// the session unit lands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionId(pub String);

/// One canonical event with its separately owned Session identity and redacted payload.
///
/// `event` is the complete serialized event envelope (the capture policy's exported copy)
/// as a JSON value, exactly as `JSON.stringify` would receive it in TypeScript; `event_time_ms`
/// is the envelope's `time` field in Unix milliseconds, duplicated so the reporter does not
/// re-interpret the payload.
#[derive(Debug, Clone)]
pub struct SessionLogRecord {
    pub session_id: SessionId,
    /// Complete event envelope; data is the capture policy's exported copy.
    pub event: Value,
    /// `event.time` in Unix milliseconds, used as both timestamp and observation time.
    pub event_time_ms: u64,
    /// Additional capture metadata; sessionId and content are always assigned by the reporter.
    pub attributes: Attributes,
    /// `None` uses INFO.
    pub severity_number: Option<SeverityNumber>,
}

/// Byte and count batching fields implemented by the Session-log processor.
/// `exporter` and self-observability metering are excluded exactly as in TypeScript.
#[derive(Debug, Clone, Default)]
pub struct SessionLogProcessorOptions {
    pub max_queue_size: Option<usize>,
    pub max_export_batch_size: Option<usize>,
    pub scheduled_delay_millis: Option<u64>,
    pub export_timeout_millis: Option<u64>,
}

/// Session-log transport and byte/count queue settings.
pub struct SessionLogOptions {
    /// Explicit destination and SDK transport settings; exporter self-observability metering
    /// is not supported.
    pub exporter: LogExporterOptions,
    /// Session-only queue settings, independent of product-event aggregation.
    pub processor: Option<SessionLogProcessorOptions>,
    /// May lower, but never exceed, the collector's 4,000,000-byte limit.
    pub max_request_bytes: Option<usize>,
    /// Instrumentation scope supplied by the business owner.
    pub scope: Scope,
    /// Application and anonymous identity carried on the OTLP resource.
    pub resource_attributes: Attributes,
    /// Report rejected single records and network failures without recording their content.
    pub on_failure: Box<dyn Fn(&str, Option<&dyn std::error::Error>) + Send + Sync>,
}

/// Validate byte and queue settings before constructing a pipeline
/// (`resolveSessionLogLimits`); returns the resolved collector request limit.
pub fn resolve_session_log_limits(
    max_request_bytes: Option<usize>,
    processor: Option<&SessionLogProcessorOptions>,
) -> Result<usize, SessionLogConfigError> {
    let limit = max_request_bytes.unwrap_or(SESSION_LOG_MAX_REQUEST_BYTES);
    if limit < 1 || limit > SESSION_LOG_MAX_REQUEST_BYTES {
        return Err(SessionLogConfigError::new(format!(
            "session log maxRequestBytes must be an integer between 1 and {SESSION_LOG_MAX_REQUEST_BYTES}"
        )));
    }
    let int_max = 2_147_483_647u64;
    let fields: [(&str, Option<u64>); 4] = [
        (
            "maxQueueSize",
            processor.and_then(|p| p.max_queue_size.map(|v| v as u64)),
        ),
        (
            "maxExportBatchSize",
            processor.and_then(|p| p.max_export_batch_size.map(|v| v as u64)),
        ),
        (
            "scheduledDelayMillis",
            processor.and_then(|p| p.scheduled_delay_millis),
        ),
        (
            "exportTimeoutMillis",
            processor.and_then(|p| p.export_timeout_millis),
        ),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            if value < 1 || value > int_max {
                return Err(SessionLogConfigError::new(format!(
                    "session log processor.{key} must be a positive integer no greater than 2147483647"
                )));
            }
        }
    }
    let queue = processor.and_then(|p| p.max_queue_size).unwrap_or(2048);
    let batch = processor
        .and_then(|p| p.max_export_batch_size)
        .unwrap_or(512);
    if batch > queue {
        return Err(SessionLogConfigError::new(
            "session log maxExportBatchSize must not exceed maxQueueSize",
        ));
    }
    Ok(limit)
}

/// A loud configuration failure, matching the thrown `Error` messages of the TypeScript original.
#[derive(Debug)]
pub struct SessionLogConfigError {
    message: String,
}

impl SessionLogConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SessionLogConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SessionLogConfigError {}

type WarnFn = Arc<dyn Fn(&str, Option<&dyn std::error::Error>) + Send + Sync>;

enum Command {
    Emit {
        record: Box<LogRecord>,
        bytes: usize,
    },
    StopPending,
    Shutdown(oneshot::Sender<()>),
}

struct ProcessorState {
    queue: VecDeque<(LogRecord, usize)>,
    bytes: usize,
    stopped: bool,
    timer_deadline: Option<tokio::time::Instant>,
}

struct ResolvedProcessorConfig {
    max_queue_size: usize,
    max_export_batch_size: usize,
    scheduled_delay: Duration,
    export_timeout: Duration,
}

struct Actor {
    state: ProcessorState,
    config: ResolvedProcessorConfig,
    limit: usize,
    exporter: Arc<OtlpLogExporter>,
    resource: Arc<Attributes>,
    scope: Arc<Scope>,
    warn: WarnFn,
    shutdown_waiters: Vec<oneshot::Sender<()>>,
    draining: bool,
}

impl Actor {
    fn enqueue(&mut self, record: LogRecord, bytes: usize) {
        if self.state.stopped {
            return;
        }
        if self.state.queue.len() >= self.config.max_queue_size {
            (self.warn)("Session log queue is full; record rejected", None);
            return;
        }
        self.state.bytes += bytes;
        self.state.queue.push_back((record, bytes));
        if !self.draining {
            if self.state.queue.len() >= self.config.max_export_batch_size
                || self.state.bytes >= self.limit
            {
                self.state.timer_deadline = None;
                self.draining = true;
            } else if self.state.timer_deadline.is_none() {
                self.state.timer_deadline =
                    Some(tokio::time::Instant::now() + self.config.scheduled_delay);
            }
        }
    }

    /// Take up to count/byte limits worth of records (`drain`'s batch selection).
    fn take_batch(&mut self) -> Vec<LogRecord> {
        let mut bytes = 0usize;
        let mut count = 0usize;
        for entry in &self.state.queue {
            if count == self.config.max_export_batch_size || bytes + entry.1 > self.limit {
                break;
            }
            bytes += entry.1;
            count += 1;
        }
        // Each measured record includes its resource/scope envelope. The shared envelope in
        // this provider's multi-record request cannot exceed their sum.
        let drained: Vec<(LogRecord, usize)> = self.state.queue.drain(..count).collect();
        self.state.bytes -= bytes;
        drained.into_iter().map(|(record, _)| record).collect()
    }

    /// One transport request, warning once when it outlasts `exportTimeoutMillis` while
    /// continuing to wait for settlement (`send` in the TypeScript processor).
    async fn send(&self, records: &[LogRecord]) {
        let payload = Bytes::from(serialize_request(records, &self.resource, &self.scope));
        let export = self.exporter.export(payload);
        tokio::pin!(export);
        let result = tokio::select! {
            biased;
            result = &mut export => result,
            () = tokio::time::sleep(self.config.export_timeout) => {
                (self.warn)(
                    "Session log request exceeded exportTimeoutMillis; waiting for transport settlement",
                    None,
                );
                export.await
            }
        };
        if let Err(error) = result {
            (self.warn)("Session log export failed", Some(&error));
        }
        // The export callback precedes removal from the SDK concurrency queue.
        self.exporter.force_flush().await;
    }

    /// Drain batches until the queue is empty or the processor is stopped, completing all
    /// accumulated flush waiters afterwards, then the memoized shutdown (`forceFlush`/`drain`
    /// in the TypeScript processor). Records emitted during an in-flight send join the same
    /// drain, matching the `while (this.queue.length > 0)` loop.
    async fn drain(&mut self, rx: &mut mpsc::UnboundedReceiver<Command>) {
        self.draining = true;
        while !self.state.stopped && !self.state.queue.is_empty() {
            let batch = self.take_batch();
            if batch.is_empty() {
                break;
            }
            self.send(&batch).await;
            while let Ok(command) = rx.try_recv() {
                self.handle_control(command);
            }
        }
        self.draining = false;
        self.state.timer_deadline = None;
        if self.state.queue.is_empty() {
            if !self.shutdown_waiters.is_empty() {
                self.exporter.shutdown().await;
                for waiter in self.shutdown_waiters.drain(..) {
                    let _ = waiter.send(());
                }
                // Shutdown ends the processor; later records drop like a stopped processor.
                self.state.stopped = true;
            }
        }
    }

    /// Control commands that do not themselves await (`onEmit`, `stopPending`, memoized
    /// `shutdown` bookkeeping).
    fn handle_control(&mut self, command: Command) {
        match command {
            Command::Emit { record, bytes } => self.enqueue(*record, bytes),
            Command::StopPending => {
                self.state.stopped = true;
                self.state.queue.clear();
                self.state.bytes = 0;
                self.state.timer_deadline = None;
            }
            Command::Shutdown(waiter) => {
                self.shutdown_waiters.push(waiter);
                self.draining = true;
            }
        }
    }

    fn wants_drain(&self) -> bool {
        self.draining || !self.shutdown_waiters.is_empty()
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Command>) {
        loop {
            let timer = async {
                match self.state.timer_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                command = rx.recv() => {
                    match command {
                        Some(command) => {
                            self.handle_control(command);
                            if self.wants_drain() {
                                self.drain(&mut rx).await;
                            }
                        }
                        None => return,
                    }
                }
                () = timer => {
                    self.state.timer_deadline = None;
                    if !self.state.queue.is_empty() {
                        self.draining = true;
                        self.drain(&mut rx).await;
                    }
                }
            }
        }
    }
}
/// Owns feedback-authorized Session logs; no product-event provider or queue is mounted.
///
/// Constructing the reporter spawns its queue actor on the current Tokio runtime; reporting
/// is synchronous and never blocks the caller, exactly like the JavaScript `onEmit` path.
pub struct SessionLogReporter {
    tx: mpsc::UnboundedSender<Command>,
    resource: Arc<Attributes>,
    scope: Arc<Scope>,
    limit: usize,
    warn: WarnFn,
}

impl SessionLogReporter {
    /// Create the channel (`new SessionLogReporter(options)`); validation failures are loud,
    /// matching the thrown errors of `resolveSessionLogLimits`.
    pub fn new(options: SessionLogOptions) -> Result<Self, SessionLogConfigError> {
        let limit =
            resolve_session_log_limits(options.max_request_bytes, options.processor.as_ref())?;
        let processor = options.processor.unwrap_or_default();
        let config = ResolvedProcessorConfig {
            max_queue_size: processor.max_queue_size.unwrap_or(2048),
            max_export_batch_size: processor.max_export_batch_size.unwrap_or(512),
            scheduled_delay: Duration::from_millis(
                processor.scheduled_delay_millis.unwrap_or(1000),
            ),
            export_timeout: Duration::from_millis(
                processor.export_timeout_millis.unwrap_or(30_000),
            ),
        };
        let warn: WarnFn = Arc::new(options.on_failure);
        // The Session-log channel has no caller cancellation; its token is only cancelled by
        // the exporter's own shutdown.
        let exporter = Arc::new(OtlpLogExporter::new(
            &options.exporter,
            CancellationToken::new(),
        ));
        let resource = Arc::new(options.resource_attributes);
        let scope = Arc::new(options.scope);
        let (tx, rx) = mpsc::unbounded_channel();
        let actor = Actor {
            state: ProcessorState {
                queue: VecDeque::new(),
                bytes: 0,
                stopped: false,
                timer_deadline: None,
            },
            config,
            limit,
            exporter: exporter.clone(),
            resource: resource.clone(),
            scope: scope.clone(),
            warn: warn.clone(),
            shutdown_waiters: Vec::new(),
            draining: false,
        };
        tokio::spawn(actor.run(rx));
        Ok(Self {
            tx,
            resource,
            scope,
            limit,
            warn,
        })
    }

    /// Enqueue one complete event without acknowledging network delivery
    /// (`reportSessionLog`). Records whose serialized envelope exceeds the byte ceiling are
    /// rejected synchronously with the exact TypeScript diagnostic; their content is never
    /// truncated.
    pub fn report_session_log(&self, record: SessionLogRecord) {
        let severity_number = record.severity_number.unwrap_or(SeverityNumber::Info);
        // `{ ...record.attributes, sessionId, content }`: caller keys first, then the two
        // reporter-owned keys override any duplicates.
        let mut attributes: Attributes = record
            .attributes
            .into_iter()
            .filter(|(key, _)| key != "sessionId" && key != "content")
            .collect();
        attributes.push((
            "sessionId".to_owned(),
            AttributeValue::Str(record.session_id.0.clone()),
        ));
        let content = serde_json::to_string(&record.event).unwrap_or_else(|_| "null".to_owned());
        attributes.push(("content".to_owned(), AttributeValue::Str(content)));
        let log_record = LogRecord {
            timestamp_ms: record.event_time_ms,
            observed_timestamp_ms: record.event_time_ms,
            severity_number,
            severity_text: severity_number.severity_text().to_owned(),
            body: "session-log".to_owned(),
            attributes,
            event_name: Some("session-log".to_owned()),
        };
        // Byte measurement serializes a one-record request, envelope included, exactly like
        // `JsonLogsSerializer.serializeRequest([record])`. Owned-value serialization in Rust
        // cannot fail the way JavaScript object serialization can, so the serialization-failure
        // rejection path of the original has no reachable counterpart here.
        let bytes = serialize_request(
            std::slice::from_ref(&log_record),
            &self.resource,
            &self.scope,
        )
        .len();
        if bytes > self.limit {
            let error = ExportError::new(format!(
                "Session log record exceeds maxRequestBytes: {bytes} > {}",
                self.limit
            ));
            (self.warn)(
                "Session log record rejected; content was not truncated",
                Some(&error),
            );
            return;
        }
        // A closed channel (post-shutdown or actor exit) drops the record exactly like the
        // stopped TypeScript processor.
        let _ = self.tx.send(Command::Emit {
            record: Box::new(log_record),
            bytes,
        });
    }

    /// Stop queued requests after the owning backend's shutdown deadline; an active transport
    /// may still settle (`stopPending`). After this call every further record is dropped.
    pub fn stop_pending(&self) {
        let _ = self.tx.send(Command::StopPending);
    }

    /// Drain queued requests and release the SDK transport (`shutdown`). Memoized: concurrent
    /// shutdowns share one completion.
    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Command::Shutdown(tx)).is_err() {
            return;
        }
        let _ = rx.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limit_is_the_collector_ceiling() {
        assert_eq!(
            resolve_session_log_limits(None, None).expect("defaults valid"),
            SESSION_LOG_MAX_REQUEST_BYTES
        );
    }

    #[test]
    fn limit_may_lower_but_never_exceed_the_ceiling() {
        assert!(resolve_session_log_limits(Some(1), None).is_ok());
        assert_eq!(
            resolve_session_log_limits(Some(SESSION_LOG_MAX_REQUEST_BYTES + 1), None)
                .expect_err("above ceiling")
                .to_string(),
            "session log maxRequestBytes must be an integer between 1 and 4000000"
        );
        assert!(resolve_session_log_limits(Some(0), None).is_err());
    }

    #[test]
    fn batch_must_not_exceed_queue() {
        let processor = SessionLogProcessorOptions {
            max_queue_size: Some(10),
            max_export_batch_size: Some(11),
            ..Default::default()
        };
        assert_eq!(
            resolve_session_log_limits(None, Some(&processor))
                .expect_err("batch above queue")
                .to_string(),
            "session log maxExportBatchSize must not exceed maxQueueSize"
        );
    }

    #[test]
    fn processor_fields_must_be_positive_and_bounded() {
        let processor = SessionLogProcessorOptions {
            scheduled_delay_millis: Some(0),
            ..Default::default()
        };
        assert_eq!(
            resolve_session_log_limits(None, Some(&processor))
                .expect_err("zero delay")
                .to_string(),
            "session log processor.scheduledDelayMillis must be a positive integer no greater than 2147483647"
        );
    }
}
