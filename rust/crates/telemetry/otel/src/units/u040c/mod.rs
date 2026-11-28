//! Migration unit `u040c` for `packages/telemetry/otel`.
//!
//! Independent ordinary-event and Session-log OTLP/JSON channels:
//!
//! - [`transport`]: explicit OTLP JSON HTTP transport (`transport.ts` + `event-transport.ts`) —
//!   shared timeout/compression environment resolution without ambient headers or TLS identity,
//!   retries on 429/502/503/504 with `Retry-After` and capped exponential backoff, gzip request
//!   compression, no redirect following, the SDK's 4 MiB response ceiling, per-export deadlines,
//!   and cancellation releasing both in-flight requests and retry waits.
//! - [`otlp_json`]: proto3-JSON-mapping `ExportLogsServiceRequest` serialization
//!   (`JsonLogsSerializer`), used both for wire payloads and for the Session-log per-record byte
//!   measurement.
//! - [`session_log`]: the byte-bounded Session-log channel (`session-log.ts`) with exact queue
//!   validation, per-record byte measurement against the collector's 4,000,000-byte ceiling,
//!   content-never-truncated rejection, one-request-in-flight drain, and the export watchdog.
//! - [`event_log`]: the count-batched ordinary-event channel (`event-log.ts`) with the SDK's
//!   batching defaults and cancellable shutdown deadline.
//! - [`service`]: the `OTel` factory surface (`index.ts`).
//!
//! Cross-lane facades, documented at their definitions: [`session_log::SessionId`] stands in for
//! the session unit's branded id, and [`session_log::SessionLogRecord`] carries the canonical
//! event as pre-serialized JSON because the session-format unit owns `SessionEvent`.

pub mod event_log;
pub mod otlp_json;
pub mod service;
pub mod session_log;
pub mod transport;
pub mod types;

pub use event_log::{EventLogOptions, EventLogProcessorOptions, EventLogReporter, OTelEventRecord};
pub use service::OTel;
pub use session_log::{
    SESSION_LOG_MAX_REQUEST_BYTES, SessionId, SessionLogConfigError, SessionLogOptions,
    SessionLogProcessorOptions, SessionLogRecord, SessionLogReporter, resolve_session_log_limits,
};
pub use transport::{
    BACKOFF_LIMIT_MILLIS, Compression, DEFAULT_TIMEOUT_MILLIS, ExportError, HeaderEntries,
    HeaderProvider, LogExporterOptions, MAX_RESPONSE_BYTES, OtlpLogExporter, RETRY_LIMIT,
    RETRYABLE_STATUSES, ResolvedTransport, resolve_transport,
};
pub use types::{
    AttributeValue, Attributes, EventAttributeValue, EventScalar, LogRecord, Scope, SeverityNumber,
};
