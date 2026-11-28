//! Cross-lane facade for the shared OTel ordinary-event channel.
//!
//! CROSS-LANE SEAM: in TypeScript these types belong to
//! `@deepseek-ai/dsh-otel` (`EventLogReporter`, `EventLogOptions`), which is
//! migrating in crate `dsh-telemetry-otel` under unit `u040c` — outside this
//! lane's ownership. The definitions below are deliberately narrow copies of
//! that contract, limited to what `product-telemetry-otel` consumes. When
//! `u040c` lands, integration should replace these definitions with the real
//! crate API; the semantics documented on each item are the behavioral
//! contract the replacement must keep.

use std::error::Error;
use std::sync::Arc;

use async_trait::async_trait;

use crate::units::u006b::{Compression, ProductTelemetryRecord, ProductTelemetryScalar};

/// Diagnostic callback invoked when one batch export permanently fails.
///
/// The TypeScript consumer passes `(message, error) => ctx.logger.warn(...)`.
/// The reporter calls it with the message `"Product telemetry export failed"`
/// and the export error; it never throws export failures back into `emit`.
pub type FailureReporter = Arc<dyn Fn(&str, &(dyn Error + Send + Sync)) + Send + Sync>;

/// Exporter HTTP settings consumed by the ordinary-event channel.
///
/// Mirrors the subset of `LogExporterOptions` the product telemetry service
/// forwards: endpoint URL, the routing header, the HTTP deadline, and
/// compression.
#[derive(Debug, Clone, PartialEq)]
pub struct ExporterOptions {
    /// Full HTTP(S) logs destination.
    pub url: String,
    /// Explicit collector-local headers. The transport must not merge ambient
    /// `OTEL_EXPORTER_OTLP_HEADERS` credentials into these; the oracle test
    /// `isolates collector headers from ambient OpenTelemetry credentials`
    /// pins that isolation.
    pub headers: Vec<(String, String)>,
    /// Exporter HTTP deadline in milliseconds, including SDK transient-error
    /// retries within the same budget.
    pub timeout_millis: u32,
    /// Explicit compression. `None` means the composition omitted compression,
    /// in which case the transport honors `OTEL_EXPORTER_OTLP_LOGS_COMPRESSION`
    /// then `OTEL_EXPORTER_OTLP_COMPRESSION` — exactly the TypeScript spread
    /// that omits the key when compression is undefined.
    pub compression: Option<Compression>,
}

/// One resource attribute (`service.name`, `service.version`) attached to
/// every exported batch.
pub type ResourceAttribute = (String, ProductTelemetryScalar);

/// Instrumentation scope stamped on every exported record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    /// Scope name; the product channel uses
    /// `@deepseek-ai/dsh-host-product-telemetry-otel`.
    pub name: String,
    /// Optional scope version.
    pub version: Option<String>,
}

/// Count-batching processor settings forwarded to the SDK batch processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessorOptions {
    /// Maximum records per export; must not exceed `max_queue_size`.
    pub max_export_batch_size: u32,
    /// Maximum queued records; the SDK drops new records when full.
    pub max_queue_size: u32,
    /// Delay before exporting a partial batch.
    pub scheduled_delay_millis: u32,
    /// Processor deadline for one batch export.
    pub export_timeout_millis: u32,
}

/// One caller-owned ordinary-event queue, independent of every Session-log
/// queue.
///
/// Contract copied from the TypeScript `EventLogReporter`:
///
/// - `emit` enqueues caller-selected analytics fields without acknowledging
///   delivery. It never blocks on the network and never panics on export
///   failure. On enqueue it assigns the current time as the observation
///   timestamp, defaults a missing severity to INFO (9), and derives the
///   severity text. After shutdown, `emit` is silently inert (the oracle
///   disposes the fiber, emits again, and expects neither a throw nor an
///   export).
/// - `shutdown` drains the queue and releases the transport. The future must
///   be cancellation-safe: dropping it cancels in-flight exports and retry
///   waits. This replaces the TypeScript `AbortSignal` parameter, which
///   exists only because JavaScript promises cannot be cancelled — in Rust
///   dropping the future is the cancellation mechanism.
#[async_trait]
pub trait EventLogReporter: Send + Sync {
    /// Enqueue one caller-owned ordinary event without waiting for network
    /// delivery. Queue admission is not a collector acknowledgement.
    fn emit(&self, record: ProductTelemetryRecord);

    /// Drain the queue and release the transport, completing any exports that
    /// finish before the caller drops this future.
    async fn shutdown(&self);
}

/// Factory for independent ordinary-event channels, mirroring the TypeScript
/// `ctx.otel.createEventReporter(options)` injected service method.
///
/// Each call creates a queue sharing no state with other channels; the
/// consumer owns draining it during fiber disposal.
pub trait EventReporterFactory: Send + Sync {
    /// Create an independent ordinary-event channel with count-based
    /// batching.
    fn create_event_reporter(
        &self,
        exporter: ExporterOptions,
        resource_attributes: Vec<ResourceAttribute>,
        scope: Scope,
        processor: ProcessorOptions,
        on_failure: FailureReporter,
    ) -> Box<dyn EventLogReporter>;
}
