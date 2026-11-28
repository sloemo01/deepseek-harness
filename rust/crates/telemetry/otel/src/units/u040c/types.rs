//! Shared vocabulary for the OTLP log channels: severity, attribute values, and log records.
//!
//! Rust migration of the scalar/record types embedded in
//! `packages/telemetry/otel/src/event-log.ts` and `session-log.ts`.

use std::fmt;

/// OTel severity numbers (`SeverityNumber` in `@opentelemetry/api-logs`).
///
/// The discriminants are the exact wire values emitted in OTLP JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum SeverityNumber {
    Trace = 1,
    Trace2 = 2,
    Trace3 = 3,
    Trace4 = 4,
    Debug = 5,
    Debug2 = 6,
    Debug3 = 7,
    Debug4 = 8,
    Info = 9,
    Info2 = 10,
    Info3 = 11,
    Info4 = 12,
    Warn = 13,
    Warn2 = 14,
    Warn3 = 15,
    Warn4 = 16,
    Error = 17,
    Error2 = 18,
    Error3 = 19,
    Error4 = 20,
    Fatal = 21,
    Fatal2 = 22,
    Fatal3 = 23,
    Fatal4 = 24,
}

impl SeverityNumber {
    /// The severity text emitted alongside the number, matching the JavaScript
    /// `SeverityNumber[severityNumber]` reverse-enum lookup (e.g. `INFO`).
    pub fn severity_text(self) -> &'static str {
        match self {
            Self::Trace => "TRACE",
            Self::Trace2 => "TRACE2",
            Self::Trace3 => "TRACE3",
            Self::Trace4 => "TRACE4",
            Self::Debug => "DEBUG",
            Self::Debug2 => "DEBUG2",
            Self::Debug3 => "DEBUG3",
            Self::Debug4 => "DEBUG4",
            Self::Info => "INFO",
            Self::Info2 => "INFO2",
            Self::Info3 => "INFO3",
            Self::Info4 => "INFO4",
            Self::Warn => "WARN",
            Self::Warn2 => "WARN2",
            Self::Warn3 => "WARN3",
            Self::Warn4 => "WARN4",
            Self::Error => "ERROR",
            Self::Error2 => "ERROR2",
            Self::Error3 => "ERROR3",
            Self::Error4 => "ERROR4",
            Self::Fatal => "FATAL",
            Self::Fatal2 => "FATAL2",
            Self::Fatal3 => "FATAL3",
            Self::Fatal4 => "FATAL4",
        }
    }
}

impl Default for SeverityNumber {
    fn default() -> Self {
        Self::Info
    }
}

impl fmt::Display for SeverityNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.severity_text())
    }
}

/// Scalar values accepted by the collector's attributes map (`OTelEventScalar`).
#[derive(Debug, Clone, PartialEq)]
pub enum EventScalar {
    Str(String),
    Int(i64),
    Double(f64),
    Bool(bool),
}

impl From<&str> for EventScalar {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}
impl From<String> for EventScalar {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}
impl From<bool> for EventScalar {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<i64> for EventScalar {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}
impl From<i32> for EventScalar {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}
impl From<usize> for EventScalar {
    fn from(value: usize) -> Self {
        Self::Int(value as i64)
    }
}
impl From<f64> for EventScalar {
    fn from(value: f64) -> Self {
        Self::Double(value)
    }
}

/// One business attribute value: a scalar, or a flat object of scalars
/// (`Record<string, OTelEventScalar>` in TypeScript, encoded as an OTLP kvlist).
#[derive(Debug, Clone, PartialEq)]
pub enum EventAttributeValue {
    Scalar(EventScalar),
    /// Object values may contain scalars only; order is preserved.
    Object(Vec<(String, EventScalar)>),
}

impl<T: Into<EventScalar>> From<T> for EventAttributeValue {
    fn from(value: T) -> Self {
        Self::Scalar(value.into())
    }
}

/// General OTLP attribute value, covering the `AttributeValue` union of
/// `@opentelemetry/api`: scalars and homogeneous scalar arrays, plus kvlists
/// for nested event objects.
#[derive(Debug, Clone, PartialEq)]
pub enum AttributeValue {
    Str(String),
    Int(i64),
    Double(f64),
    Bool(bool),
    Array(Vec<EventScalar>),
    KvList(Vec<(String, EventScalar)>),
}

impl From<EventScalar> for AttributeValue {
    fn from(value: EventScalar) -> Self {
        match value {
            EventScalar::Str(s) => Self::Str(s),
            EventScalar::Int(i) => Self::Int(i),
            EventScalar::Double(d) => Self::Double(d),
            EventScalar::Bool(b) => Self::Bool(b),
        }
    }
}

impl From<&str> for AttributeValue {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}
impl From<String> for AttributeValue {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}
impl From<bool> for AttributeValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<i64> for AttributeValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}
impl From<f64> for AttributeValue {
    fn from(value: f64) -> Self {
        Self::Double(value)
    }
}

/// Ordered attribute list matching the insertion-ordered JavaScript `Attributes` record.
pub type Attributes = Vec<(String, AttributeValue)>;

/// Instrumentation scope supplied by the business owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub name: String,
    pub version: Option<String>,
}

/// One buffered log record (`ReadableLogRecord` in the JavaScript SDK), carrying
/// everything the serializer needs. Resource and scope live on the channel and are
/// folded in at serialization time.
#[derive(Debug, Clone)]
pub struct LogRecord {
    /// Event occurrence time in Unix milliseconds.
    pub timestamp_ms: u64,
    /// Observation time in Unix milliseconds, assigned on enqueue.
    pub observed_timestamp_ms: u64,
    pub severity_number: SeverityNumber,
    pub severity_text: String,
    /// Human-readable summary; never a prompt, response, credential, or file contents.
    pub body: String,
    pub attributes: Attributes,
    /// OTel `eventName`, a product/DA-owned event name or a fixed channel name.
    pub event_name: Option<String>,
}

/// Convert Unix milliseconds to the nanosecond count serialized in OTLP JSON.
pub(crate) fn millis_to_unix_nanos(ms: u64) -> u128 {
    u128::from(ms) * 1_000_000
}
