//! Caller-selected ordinary analytics record types.
//!
//! Mirrors `OTelEventRecord` / `OTelEventScalar` from `@deepseek-ai/dsh-otel`.
//! The TypeScript scalar is `string | number | boolean`, with the exporter
//! splitting `number` into OTLP `intValue` / `doubleValue` by integrality.
//! Rust callers select the representation explicitly at the typed boundary;
//! the OTLP wire output is unchanged.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Scalar values accepted in product attributes.
///
/// Object attribute values may contain scalars only, matching the collector's
/// Arrow attributes map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProductTelemetryScalar {
    /// OTLP `boolValue`.
    Bool(bool),
    /// OTLP `intValue`.
    Int(i64),
    /// OTLP `doubleValue`.
    Double(f64),
    /// OTLP `stringValue`.
    Text(String),
}

impl From<bool> for ProductTelemetryScalar {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for ProductTelemetryScalar {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for ProductTelemetryScalar {
    fn from(value: f64) -> Self {
        Self::Double(value)
    }
}

impl From<&str> for ProductTelemetryScalar {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for ProductTelemetryScalar {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

/// One attribute value: a scalar or a single-level scalar map.
///
/// Attributes are insertion-ordered key/value pairs because the TypeScript
/// implementation preserves JavaScript object insertion order onto the wire
/// (`kvlistValue.values` is asserted verbatim in the oracle tests); a sorted
/// or hashed map would silently reorder fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttributeValue {
    /// A scalar attribute.
    Scalar(ProductTelemetryScalar),
    /// A nested map attribute serialized as OTLP `kvlistValue`; nested values
    /// are scalars only, in insertion order.
    Map(Vec<(String, ProductTelemetryScalar)>),
}

impl AttributeValue {
    /// Wrap a scalar as an attribute value.
    pub fn scalar(value: impl Into<ProductTelemetryScalar>) -> Self {
        Self::Scalar(value.into())
    }
}

/// OTel severity number; omitted values use `INFO` on enqueue, assigned by
/// the reporter exactly as in the TypeScript `EventLogReporter.emit`.
///
/// The numeric range and names follow the OpenTelemetry severity
/// specification (`SeverityNumber` in `@opentelemetry/api-logs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SeverityNumber(pub u8);

impl SeverityNumber {
    /// `SeverityNumber.INFO` (9), the enqueue default.
    pub const INFO: Self = Self(9);
    /// `SeverityNumber.ERROR` (17).
    pub const ERROR: Self = Self(17);
    /// `SeverityNumber.WARN` (13).
    pub const WARN: Self = Self(13);
    /// `SeverityNumber.DEBUG` (5).
    pub const DEBUG: Self = Self(5);
    /// `SeverityNumber.TRACE` (1).
    pub const TRACE: Self = Self(1);
    /// `SeverityNumber.FATAL` (21).
    pub const FATAL: Self = Self(21);
}

impl fmt::Display for SeverityNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Matches the TypeScript `SeverityNumber[severityNumber]` reverse-enum
        // lookup used for `severityText` in the reporter.
        let name = match self.0 {
            1..=4 => "TRACE",
            5..=8 => "DEBUG",
            9..=12 => "INFO",
            13..=16 => "WARN",
            17..=20 => "ERROR",
            21..=24 => "FATAL",
            _ => "UNSPECIFIED",
        };
        f.write_str(name)
    }
}

/// Explicitly selected analytics fields; attribute object values may contain
/// scalars only.
///
/// This is a caller-owned event containing only approved analytics fields:
/// never a prompt, response, credential, file contents, or automatic device
/// or account identity.
#[derive(Debug, Clone, PartialEq)]
pub struct ProductTelemetryRecord {
    /// Product/DA-owned event name.
    pub event_name: String,
    /// Human-readable summary.
    pub body: String,
    /// Event occurrence time in Unix milliseconds. Observation time is
    /// assigned on enqueue by the reporter.
    pub timestamp: u64,
    /// OTel severity; omitted values use [`SeverityNumber::INFO`].
    pub severity_number: Option<SeverityNumber>,
    /// Business fields selected by the caller, in insertion order.
    pub attributes: Vec<(String, AttributeValue)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_number_constants_match_otel() {
        assert_eq!(SeverityNumber::INFO.0, 9);
        assert_eq!(SeverityNumber::ERROR.0, 17);
    }

    #[test]
    fn attributes_preserve_insertion_order() {
        let record = ProductTelemetryRecord {
            event_name: "telemetry.synthetic".to_string(),
            body: "Synthetic test".to_string(),
            timestamp: 1_800_000_000_000,
            severity_number: None,
            attributes: vec![(
                "model".to_string(),
                AttributeValue::Map(vec![
                    ("provider".to_string(), ProductTelemetryScalar::from("test")),
                    ("count".to_string(), ProductTelemetryScalar::from(1_i64)),
                    ("enabled".to_string(), ProductTelemetryScalar::from(false)),
                ]),
            )],
        };
        let AttributeValue::Map(values) = &record.attributes[0].1 else {
            panic!("expected map attribute");
        };
        let keys: Vec<&str> = values.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["provider", "count", "enabled"]);
    }
}
