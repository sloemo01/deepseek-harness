//! Ordinary event SDK batching over a cancellable HTTP transport.
//!
//! Rust migration of `packages/telemetry/otel/src/event-log.ts`. The JavaScript channel is a
//! `BatchLogRecordProcessor` inside the single-threaded SDK event loop; this port uses one
//! dedicated actor task per channel with the same count-based batching: enqueue is
//! synchronous and non-blocking, at most one export is in flight, the scheduled flush exports
//! one batch per tick, reaching `maxExportBatchSize` flushes immediately, and shutdown drains
//! every remaining batch before releasing the transport.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::units::u040c::otlp_json::serialize_request;
use crate::units::u040c::transport::{LogExporterOptions, OtlpLogExporter};
use crate::units::u040c::types::{
    AttributeValue, Attributes, EventAttributeValue, LogRecord, Scope, SeverityNumber,
};

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Explicitly selected analytics fields; object values may contain scalars only.
#[derive(Debug, Clone)]
pub struct OTelEventRecord {
    /// Product/DA-owned event name.
    pub event_name: String,
    /// Human-readable summary; never a prompt, response, credential, or file contents.
    pub body: String,
    /// Event occurrence time in Unix milliseconds. Observation time is assigned on enqueue.
    pub timestamp_ms: u64,
    /// OTel severity; `None` uses INFO.
    pub severity_number: Option<SeverityNumber>,
    /// Business fields selected by the caller; no automatic device or account identity.
    pub attributes: Vec<(String, EventAttributeValue)>,
}

/// Count-batching fields of the SDK `BatchLogRecordProcessor`; the exporter belongs to the
/// owning channel and self-observability metering is unsupported, exactly as in TypeScript.
#[derive(Debug, Clone)]
pub struct EventLogProcessorOptions {
    pub max_queue_size: Option<usize>,
    pub max_export_batch_size: Option<usize>,
    pub scheduled_delay_millis: Option<u64>,
    pub export_timeout_millis: Option<u64>,
}

/// Ordinary-event transport, resource, scope, and count-batching options.
pub struct EventLogOptions {
    pub exporter: LogExporterOptions,
    pub resource_attributes: Attributes,
    pub scope: Scope,
    pub processor: EventLogProcessorOptions,
    /// Report network failures without recording their content.
    pub on_failure: Box<dyn Fn(&str, Option<&dyn std::error::Error>) + Send + Sync>,
}

type WarnFn = Arc<dyn Fn(&str, Option<&dyn std::error::Error>) + Send + Sync>;

enum Command {
    Emit(Box<LogRecord>),
    Shutdown(oneshot::Sender<()>),
}

struct Actor {
    queue: VecDeque<LogRecord>,
    max_queue_size: usize,
    max_export_batch_size: usize,
    scheduled_delay: Duration,
    export_timeout: Duration,
    timer_deadline: Option<tokio::time::Instant>,
    exporter: Arc<OtlpLogExporter>,
    resource: Arc<Attributes>,
    scope: Arc<Scope>,
    warn: WarnFn,
    shutdown_waiters: Vec<oneshot::Sender<()>>,
}

impl Actor {
    fn enqueue(&mut self, record: LogRecord) {
        if self.queue.len() >= self.max_queue_size {
            // The SDK drops the record with a diag-only message; no user callback exists here.
            tracing::warn!("event log queue is full; record dropped");
            return;
        }
        self.queue.push_back(record);
        if self.timer_deadline.is_none() {
            self.timer_deadline = Some(tokio::time::Instant::now() + self.scheduled_delay);
        }
    }

    fn take_batch(&mut self) -> Vec<LogRecord> {
        let count = self.queue.len().min(self.max_export_batch_size);
        self.queue.drain(..count).collect()
    }

    /// Export one batch with the SDK's export-timeout race; success and failure both retire
    /// the batch, and failures surface through the channel's diagnostic callback as
    /// `Product telemetry export failed`.
    async fn export_batch(&self, batch: &[LogRecord]) {
        let payload = Bytes::from(serialize_request(batch, &self.resource, &self.scope));
        let export = self.exporter.export(payload);
        let result = match tokio::time::timeout(self.export_timeout, export).await {
            Ok(result) => result,
            Err(_) => Err(crate::units::u040c::transport::ExportError::new(
                "Event log export timed out",
            )),
        };
        if let Err(error) = result {
            (self.warn)("Product telemetry export failed", Some(&error));
        }
    }

    /// Export at most one batch (`flushOneBatch`); re-arms the timer while records remain.
    async fn flush_one_batch(&mut self, rx: &mut mpsc::UnboundedReceiver<Command>) {
        if self.queue.is_empty() {
            self.timer_deadline = None;
            return;
        }
        let batch = self.take_batch();
        self.export_batch(&batch).await;
        while let Ok(command) = rx.try_recv() {
            self.handle_control(command);
        }
        self.timer_deadline = if self.queue.is_empty() {
            None
        } else {
            Some(tokio::time::Instant::now() + self.scheduled_delay)
        };
    }

    /// Drain every remaining batch (`flushAll` on shutdown), then release the transport.
    async fn flush_all(&mut self, rx: &mut mpsc::UnboundedReceiver<Command>) {
        while !self.queue.is_empty() {
            let batch = self.take_batch();
            self.export_batch(&batch).await;
            while let Ok(command) = rx.try_recv() {
                self.handle_control(command);
            }
        }
        self.timer_deadline = None;
    }

    fn handle_control(&mut self, command: Command) {
        match command {
            Command::Emit(record) => self.enqueue(*record),
            Command::Shutdown(waiter) => self.shutdown_waiters.push(waiter),
        }
    }

    async fn finish_shutdown(&mut self) {
        self.exporter.shutdown().await;
        for waiter in self.shutdown_waiters.drain(..) {
            let _ = waiter.send(());
        }
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Command>) {
        loop {
            let timer = async {
                match self.timer_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                command = rx.recv() => {
                    match command {
                        Some(Command::Emit(record)) => {
                            self.enqueue(*record);
                            if self.queue.len() >= self.max_export_batch_size {
                                self.flush_one_batch(&mut rx).await;
                            }
                        }
                        Some(Command::Shutdown(waiter)) => {
                            self.shutdown_waiters.push(waiter);
                            // Abort-discarding cancellation is handled by the caller cancelling
                            // the channel token; remaining batches are drained here.
                            self.flush_all(&mut rx).await;
                            self.finish_shutdown().await;
                        }
                        None => return,
                    }
                }
                () = timer => {
                    self.flush_one_batch(&mut rx).await;
                }
            }
        }
    }
}

/// One caller-owned ordinary-event queue, independent of every Session-log queue.
///
/// Constructing the reporter spawns its queue actor on the current Tokio runtime.
pub struct EventLogReporter {
    tx: mpsc::UnboundedSender<Command>,
    cancellation: CancellationToken,
    // The exporter is owned by the actor after construction; shutdown goes through it.
    _private: (),
}

impl EventLogReporter {
    /// Create the channel (`new EventLogReporter(options)`).
    pub fn new(options: EventLogOptions) -> Self {
        let cancellation = CancellationToken::new();
        let exporter = Arc::new(OtlpLogExporter::new(
            &options.exporter,
            cancellation.clone(),
        ));
        let warn: WarnFn = Arc::new(options.on_failure);
        let (tx, rx) = mpsc::unbounded_channel();
        let actor = Actor {
            queue: VecDeque::new(),
            max_queue_size: options.processor.max_queue_size.unwrap_or(2048),
            max_export_batch_size: options.processor.max_export_batch_size.unwrap_or(512),
            scheduled_delay: Duration::from_millis(
                options.processor.scheduled_delay_millis.unwrap_or(5000),
            ),
            export_timeout: Duration::from_millis(
                options.processor.export_timeout_millis.unwrap_or(30_000),
            ),
            timer_deadline: None,
            exporter,
            resource: Arc::new(options.resource_attributes),
            scope: Arc::new(options.scope),
            warn,
            shutdown_waiters: Vec::new(),
        };
        tokio::spawn(actor.run(rx));
        Self {
            tx,
            cancellation,
            _private: (),
        }
    }

    /// Enqueue caller-selected analytics fields without acknowledging delivery (`emit`).
    /// Observation time is assigned here, on enqueue.
    pub fn emit(&self, record: OTelEventRecord) {
        let severity_number = record.severity_number.unwrap_or(SeverityNumber::Info);
        let attributes: Attributes = record
            .attributes
            .into_iter()
            .map(|(key, value)| {
                let value = match value {
                    EventAttributeValue::Scalar(scalar) => AttributeValue::from(scalar),
                    EventAttributeValue::Object(entries) => AttributeValue::KvList(entries),
                };
                (key, value)
            })
            .collect();
        let log_record = LogRecord {
            timestamp_ms: record.timestamp_ms,
            observed_timestamp_ms: now_unix_ms(),
            severity_number,
            severity_text: severity_number.severity_text().to_owned(),
            body: record.body,
            attributes,
            event_name: Some(record.event_name),
        };
        let _ = self.tx.send(Command::Emit(Box::new(log_record)));
    }

    /// Drain the queue and release its transport (`shutdown` without a deadline).
    pub async fn shutdown(&self) {
        self.shutdown_inner(None).await;
    }

    /// Drain the queue and release its transport, cancelling remaining exports when the
    /// caller's deadline token fires (`shutdown(signal)`): abort discards pending exports and
    /// cancels retry waits.
    pub async fn shutdown_with_deadline(&self, deadline: CancellationToken) {
        self.shutdown_inner(Some(deadline)).await;
    }

    async fn shutdown_inner(&self, deadline: Option<CancellationToken>) {
        if let Some(deadline) = deadline {
            let cancellation = self.cancellation.clone();
            tokio::spawn(async move {
                deadline.cancelled().await;
                cancellation.cancel();
            });
        }
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Command::Shutdown(tx)).is_err() {
            return;
        }
        let _ = rx.await;
    }
}
