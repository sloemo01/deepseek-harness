//! Migration unit `u036a` for `packages/session/session-telemetry-otel`.
//!
//! Implements the feedback-authorized OpenTelemetry Session backend: exact mode
//! and transport validation, feedback-only canonical capture authorization,
//! redaction containment, one-record-per-event ledger identity/severity mapping,
//! byte/count-batched OTLP/HTTP JSON delivery (including gzip), and bounded
//! shutdown. Narrow facades for the Session canonical object, redaction
//! waterfall, logger, and anonymous identity are documented in `types.rs` and
//! `identity.rs` because their owning migration units land independently.

pub mod backend;
pub mod identity;
pub mod otlp;
pub mod reporter;
pub mod types;

pub use backend::{
    APP_IDENTITY, APP_PRODUCT, APP_REPOSITORY_URL, AppIdentity, DEFAULT_SHUTDOWN_TIMEOUT_MILLIS,
    DISABLED_FEEDBACK_WARNING, MAX_TIMER_DELAY_MILLIS, NON_CANONICAL_EVENT_WARNING,
    ORACLE_PACKAGE_VERSION, OpenTelemetryBackendDependencies, OpenTelemetrySessionBackend,
    OpenTelemetrySessionBackendPlugin, SessionTelemetryOtelError, format_js_number, is_feedback,
};
pub use identity::{
    ANONYMOUS_USER_ID_FILE_NAME, DSH_HOME_ENV, get_or_create_anonymous_user_id, resolve_dsh_home,
};
pub use otlp::{InstrumentationScope, OtlpHttpJsonExporter, OtlpLogRecord, serialize_logs_request};
pub use reporter::{
    SESSION_LOG_MAX_REQUEST_BYTES, SessionLogFailureHook, SessionLogOptions, SessionLogRecord,
    SessionLogReporter, resolve_session_log_limits,
};
pub use types::{
    CanonicalSession, CompressionAlgorithm, Config, DEFAULT_TELEMETRY_MODE,
    FeedbackCommittedInspection, LogExporterOptions, PassThroughRedactor, RecordRedactor,
    SessionLogProcessorOptions, SessionTelemetryChannel, SessionTelemetryMode,
    SessionTelemetryRecord, SessionTelemetrySeverity, SessionTelemetrySharingStatus,
    SessionTelemetrySourceEvent, TelemetryAttributeValue, TelemetryLogger, TracingTelemetryLogger,
};
