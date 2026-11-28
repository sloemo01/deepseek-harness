//! Public vocabulary and validation inputs for the feedback-authorized OTel backend.

use std::collections::BTreeMap;

use dsh_core::{events::EventEnvelope, ids::SessionId, session_header::SessionHeader};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Session-sharing policy selected by `Config.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionTelemetryMode {
    /// Capture session history only when feedback is explicitly submitted.
    #[serde(rename = "FEEDBACK_ONLY")]
    FeedbackOnly,
    /// Construct no transport and keep all feedback local.
    #[serde(rename = "DISABLED")]
    Disabled,
}

impl SessionTelemetryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FeedbackOnly => "FEEDBACK_ONLY",
            Self::Disabled => "DISABLED",
        }
    }
}

/// Default session-sharing policy for schema and direct construction.
pub const DEFAULT_TELEMETRY_MODE: SessionTelemetryMode = SessionTelemetryMode::FeedbackOnly;

/// Backend-independent sharing vocabulary disclosed by the telemetry service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionTelemetrySharingStatus {
    #[serde(rename = "full")]
    Full,
    #[serde(rename = "feedback-only")]
    FeedbackOnly,
    #[serde(rename = "disabled")]
    Disabled,
}

impl SessionTelemetrySharingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::FeedbackOnly => "feedback-only",
            Self::Disabled => "disabled",
        }
    }
}

/// Three-level alerting severity pre-mapped by the capture seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionTelemetrySeverity {
    Info,
    Warn,
    Error,
}

impl SessionTelemetrySeverity {
    /// OpenTelemetry severity number (`INFO`, `WARN`, `ERROR`).
    pub fn severity_number(self) -> u32 {
        match self {
            Self::Info => 9,
            Self::Warn => 13,
            Self::Error => 17,
        }
    }

    pub fn severity_text(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// Ledger records mirror canonical Session events; operational records have no log home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionTelemetryChannel {
    Ledger,
    Ops,
}

/// One primitive attribute value accepted by the capture seam.
///
/// JavaScript has one `number` type. At OTLP serialization time integral safe
/// values become `intValue` and fractional values become `doubleValue`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TelemetryAttributeValue {
    String(String),
    Number(f64),
}

impl From<String> for TelemetryAttributeValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for TelemetryAttributeValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<u64> for TelemetryAttributeValue {
    fn from(value: u64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<u32> for TelemetryAttributeValue {
    fn from(value: u32) -> Self {
        Self::Number(value as f64)
    }
}

impl From<i64> for TelemetryAttributeValue {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<f64> for TelemetryAttributeValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

/// Canonical event identity without its payload. The redacted payload travels
/// in `SessionTelemetryRecord.body`, matching the TypeScript seam exactly.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionTelemetrySourceEvent {
    pub session_id: SessionId,
    /// Complete serialized event envelope except `data`.
    pub envelope: Value,
}

/// One logical record handed to a backend after capture-time redaction.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionTelemetryRecord {
    pub source_event: Option<SessionTelemetrySourceEvent>,
    pub channel: SessionTelemetryChannel,
    /// Unix epoch milliseconds.
    pub time: i64,
    pub severity: SessionTelemetrySeverity,
    pub attributes: BTreeMap<String, TelemetryAttributeValue>,
    pub body: Value,
}

/// Explicit OTLP/HTTP JSON transport settings.
///
/// Rust represents the SDK's object options as typed fields plus `extra` so
/// configuration is lossless. Fields implemented natively by this migration
/// are honored; unsupported SDK-specific fields remain visible to the
/// integration facade rather than being silently discarded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogExporterOptions {
    /// Full HTTP(S) logs endpoint. Required outside `DISABLED` mode.
    pub url: Option<String>,
    /// Explicit routing headers. Ambient environment credentials are never inherited.
    pub headers: BTreeMap<String, String>,
    pub compression: Option<CompressionAlgorithm>,
    pub timeout_millis: Option<f64>,
    pub user_agent: Option<String>,
    pub keep_alive: Option<bool>,
    pub concurrency_limit: Option<f64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Compression names used by the OpenTelemetry JavaScript exporter option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressionAlgorithm {
    None,
    Gzip,
}

/// Byte/count/cadence/watchdog settings for the session-log processor.
///
/// Numeric fields are `f64` at the configuration boundary so the validator can
/// reject fractional, infinite, and non-positive values with the oracle's exact
/// fail-loud messages instead of letting deserialization lose that evidence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionLogProcessorOptions {
    pub max_queue_size: Option<f64>,
    pub max_export_batch_size: Option<f64>,
    pub scheduled_delay_millis: Option<f64>,
    pub export_timeout_millis: Option<f64>,
}

/// Plugin configuration: sharing policy, SDK transport options, queue
/// settings, shutdown bound, and uncompressed request byte ceiling.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub mode: Option<SessionTelemetryMode>,
    pub exporter: Option<LogExporterOptions>,
    pub processor: Option<SessionLogProcessorOptions>,
    pub shutdown_timeout_millis: Option<f64>,
    pub max_request_bytes: Option<f64>,
}

/// Snapshot emitted by the message-feedback owner after a cold committed write.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackCommittedInspection {
    pub meta: SessionHeader,
    pub events: Vec<EventEnvelope>,
    pub inherited_event_count: u64,
}

/// Narrow facade supplied by the Session owner.
///
/// INTEGRATION POINT (`dsh-core-session` / the Session store migration unit):
/// implement this over the canonical live `Session` object. `is_canonical_event`
/// must have the oracle's object-identity semantics (`session.eventAt(seq) ===
/// event`); comparing only sequence numbers is insufficient because a forged
/// bus event must not authorize upload. `capture_key` must identify the Session
/// object (not merely the session id) so restored cold snapshots and live objects
/// follow the TypeScript `WeakMap<Session, cursor>` behavior.
pub trait CanonicalSession: Send + Sync {
    fn id(&self) -> &SessionId;
    fn header(&self) -> &SessionHeader;
    fn inherited_event_count(&self) -> u64;
    fn capture_key(&self) -> u64;
    fn is_canonical_event(&self, event: &EventEnvelope) -> bool;
    /// Clone canonical events whose `seq` is at least `from_seq`, in log order.
    fn snapshot_events_from(&self, from_seq: u64) -> Vec<EventEnvelope>;
}

/// Capture-time redaction hook.
///
/// INTEGRATION POINT (`dsh-session-session-telemetry`, unit `u038a` and the
/// native Cordis waterfall owner): compose every `session-telemetry/record`
/// listener into this one synchronous facade. The innermost fallback is the
/// unchanged record. An error is contained by the backend and withholds that
/// one record fail-closed, exactly like a throwing waterfall listener.
pub trait RecordRedactor: Send + Sync {
    fn redact(&self, record: SessionTelemetryRecord) -> Result<SessionTelemetryRecord, String>;
}

/// Pass-through redaction when no deployment rules are mounted.
#[derive(Debug, Default, Clone, Copy)]
pub struct PassThroughRedactor;

impl RecordRedactor for PassThroughRedactor {
    fn redact(&self, record: SessionTelemetryRecord) -> Result<SessionTelemetryRecord, String> {
        Ok(record)
    }
}

/// Logger facade for the oracle's warning-only operational reporting.
pub trait TelemetryLogger: Send + Sync {
    fn warn(&self, message: &str);
    fn warn_with_error(&self, message: &str, error: &str) {
        self.warn(&format!("{message} {error}"));
    }
}

/// `tracing` implementation used when no host logger has been integrated yet.
#[derive(Debug, Default, Clone, Copy)]
pub struct TracingTelemetryLogger;

impl TelemetryLogger for TracingTelemetryLogger {
    fn warn(&self, message: &str) {
        dsh_prelude::tracing::warn!("{message}");
    }

    fn warn_with_error(&self, message: &str, error: &str) {
        dsh_prelude::tracing::warn!("{message}: {error}");
    }
}
