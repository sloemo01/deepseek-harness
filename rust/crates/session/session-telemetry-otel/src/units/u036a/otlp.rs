//! OTLP/HTTP JSON serialization and explicit transport for Session-log records.

use std::{collections::BTreeMap, io::Write, time::Duration};

use dsh_prelude::serde_json::{Map, Value, json};
use flate2::{Compression, write::GzEncoder};
use reqwest::{
    Client,
    header::{HeaderMap, HeaderName, HeaderValue},
};

use super::types::{CompressionAlgorithm, LogExporterOptions, TelemetryAttributeValue};

/// Instrumentation scope copied verbatim into every OTLP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentationScope {
    pub name: String,
    pub version: Option<String>,
}

/// One already-created SDK log record in the narrow form needed by the JSON serializer.
#[derive(Debug, Clone, PartialEq)]
pub struct OtlpLogRecord {
    pub time_unix_nano: u128,
    pub observed_time_unix_nano: u128,
    pub severity_number: u32,
    pub severity_text: String,
    pub event_name: String,
    pub body: String,
    pub attributes: BTreeMap<String, TelemetryAttributeValue>,
}

fn any_value(value: &TelemetryAttributeValue) -> Value {
    match value {
        TelemetryAttributeValue::String(text) => json!({ "stringValue": text }),
        TelemetryAttributeValue::Number(number) => {
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= i64::MIN as f64
                && *number <= i64::MAX as f64
            {
                json!({ "intValue": *number as i64 })
            } else if number.is_finite() {
                json!({ "doubleValue": number })
            } else {
                // OpenTelemetry attributes cannot represent non-finite doubles.
                // Configuration validation rejects them for owned values; for a
                // policy-produced attribute the JSON wire representation uses a
                // string rather than silently dropping the key.
                json!({ "stringValue": number.to_string() })
            }
        }
    }
}

fn otlp_attributes(attributes: &BTreeMap<String, TelemetryAttributeValue>) -> Vec<Value> {
    attributes
        .iter()
        .map(|(key, value)| json!({ "key": key, "value": any_value(value) }))
        .collect()
}

fn serialize_record(record: &OtlpLogRecord) -> Value {
    json!({
        "timeUnixNano": record.time_unix_nano.to_string(),
        "observedTimeUnixNano": record.observed_time_unix_nano.to_string(),
        "severityNumber": record.severity_number,
        "severityText": record.severity_text,
        "eventName": record.event_name,
        "body": { "stringValue": record.body },
        "attributes": otlp_attributes(&record.attributes),
        "droppedAttributesCount": 0,
    })
}

/// Serialize an `ExportLogsServiceRequest` in the OTLP/HTTP JSON form emitted
/// by the OpenTelemetry JavaScript SDK for one resource and one scope.
pub fn serialize_logs_request(
    resource_attributes: &BTreeMap<String, TelemetryAttributeValue>,
    scope: &InstrumentationScope,
    records: &[OtlpLogRecord],
) -> Result<Vec<u8>, String> {
    let mut scope_value = Map::new();
    scope_value.insert("name".to_owned(), Value::String(scope.name.clone()));
    if let Some(version) = &scope.version {
        scope_value.insert("version".to_owned(), Value::String(version.clone()));
    }
    let request = json!({
        "resourceLogs": [{
            "resource": {
                "attributes": otlp_attributes(resource_attributes),
                "droppedAttributesCount": 0,
            },
            "scopeLogs": [{
                "scope": Value::Object(scope_value),
                "logRecords": records.iter().map(serialize_record).collect::<Vec<_>>(),
            }],
        }],
    });
    dsh_prelude::serde_json::to_vec(&request).map_err(|error| error.to_string())
}

/// Explicit collector transport. It inherits no ambient credentials or OTLP
/// environment headers; routing headers come only from plugin configuration.
#[derive(Debug, Clone)]
pub struct OtlpHttpJsonExporter {
    client: Client,
    url: String,
    headers: Vec<(String, String)>,
    compression: CompressionAlgorithm,
    timeout: Duration,
    user_agent: String,
}

fn timeout_from_env() -> Option<f64> {
    for name in [
        "OTEL_EXPORTER_OTLP_LOGS_TIMEOUT",
        "OTEL_EXPORTER_OTLP_TIMEOUT",
    ] {
        if let Some(value) = std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<f64>().ok())
        {
            if value.is_finite() && value > 0.0 {
                return Some(value);
            }
            dsh_prelude::tracing::warn!(
                "Configuration: {name} is invalid, expected number greater than 0 (actual: {value})"
            );
        }
    }
    None
}

fn compression_from_env() -> Option<CompressionAlgorithm> {
    for name in [
        "OTEL_EXPORTER_OTLP_LOGS_COMPRESSION",
        "OTEL_EXPORTER_OTLP_COMPRESSION",
    ] {
        if let Ok(value) = std::env::var(name) {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match value {
                "none" => return Some(CompressionAlgorithm::None),
                "gzip" => return Some(CompressionAlgorithm::Gzip),
                _ => {
                    dsh_prelude::tracing::warn!(
                        "Configuration: {name} is invalid, expected 'none' or 'gzip' (actual: '{value}')"
                    );
                }
            }
        }
    }
    None
}

impl OtlpHttpJsonExporter {
    pub fn new(options: &LogExporterOptions, url: &str) -> Result<Self, String> {
        let timeout_millis = options
            .timeout_millis
            .or_else(timeout_from_env)
            .unwrap_or(10_000.0);
        if !timeout_millis.is_finite() || timeout_millis <= 0.0 {
            return Err(format!(
                "Configuration: timeoutMillis is invalid, expected number greater than 0 (actual: '{}')",
                crate::units::u036a::backend::format_js_number(timeout_millis)
            ));
        }
        let mut builder =
            Client::builder().timeout(Duration::from_secs_f64(timeout_millis / 1000.0));
        if let Some(user_agent) = &options.user_agent {
            builder = builder.user_agent(user_agent.clone());
        }
        if options.keep_alive == Some(false) {
            builder = builder.pool_max_idle_per_host(0);
        }
        let client = builder
            .build()
            .map_err(|error| format!("session log HTTP client construction failed: {error}"))?;
        Ok(Self {
            client,
            url: url.to_owned(),
            headers: options
                .headers
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            compression: options
                .compression
                .or_else(compression_from_env)
                .unwrap_or(CompressionAlgorithm::None),
            timeout: Duration::from_secs_f64(timeout_millis / 1000.0),
            user_agent: match &options.user_agent {
                Some(user_agent) => format!("{user_agent} OTel-OTLP-Exporter-JavaScript/0.222.0"),
                None => "OTel-OTLP-Exporter-JavaScript/0.222.0".to_owned(),
            },
        })
    }

    /// Serialize and POST one batch, including the OTLP exporter's retryable-status
    /// transport behavior. A non-2xx collector response is an export failure after
    /// the bounded retry sequence; response bodies are never logged.
    pub async fn export(
        &self,
        resource_attributes: &BTreeMap<String, TelemetryAttributeValue>,
        scope: &InstrumentationScope,
        records: &[OtlpLogRecord],
    ) -> Result<(), String> {
        let uncompressed = serialize_logs_request(resource_attributes, scope, records)?;
        let mut attempts = 5_u8;
        let mut next_backoff_millis = 1_000.0_f64;
        let deadline = std::time::Instant::now() + self.timeout;
        let mut outcome = self.send_once(&uncompressed, self.timeout).await;

        while let TransportOutcome::Retryable {
            retry_in_millis, ..
        } = outcome.clone()
        {
            if attempts == 0 {
                break;
            }
            attempts -= 1;
            let jitter = rand::random::<f64>() * 0.4 - 0.2;
            let backoff = (next_backoff_millis * (1.0 + jitter)).clamp(0.0, 5_000.0);
            next_backoff_millis *= 1.5;
            let retry_in = retry_in_millis.map(|value| value as f64).unwrap_or(backoff);
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if retry_in > remaining.as_secs_f64() * 1000.0 {
                break;
            }
            dsh_prelude::tokio::time::sleep(Duration::from_secs_f64(retry_in / 1000.0)).await;
            outcome = self.send_once(&uncompressed, remaining).await;
        }

        match outcome {
            TransportOutcome::Success => Ok(()),
            TransportOutcome::Failure(error) | TransportOutcome::Retryable { error, .. } => {
                Err(error)
            }
        }
    }

    async fn send_once(&self, uncompressed: &[u8], timeout: Duration) -> TransportOutcome {
        let (body, content_encoding) = match self.compression {
            CompressionAlgorithm::None => (uncompressed.to_vec(), None),
            CompressionAlgorithm::Gzip => {
                let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
                match encoder
                    .write_all(uncompressed)
                    .and_then(|()| encoder.finish())
                {
                    Ok(compressed) => (compressed, Some("gzip")),
                    Err(error) => {
                        return TransportOutcome::Failure(format!(
                            "session log gzip compression failed: {error}"
                        ));
                    }
                }
            }
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        if let Some(encoding) = content_encoding {
            headers.insert(
                reqwest::header::CONTENT_ENCODING,
                HeaderValue::from_static(encoding),
            );
        }
        for (name, value) in &self.headers {
            let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
                return TransportOutcome::Failure(format!("invalid exporter header name {name:?}"));
            };
            let Ok(value) = HeaderValue::from_str(value) else {
                return TransportOutcome::Failure(format!(
                    "invalid exporter header value for {name:?}"
                ));
            };
            headers.insert(name, value);
        }
        if let Ok(value) = HeaderValue::from_str(&self.user_agent) {
            headers.insert(reqwest::header::USER_AGENT, value);
        }

        let response = match self
            .client
            .post(&self.url)
            .headers(headers)
            .timeout(timeout)
            .body(body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                let retryable = error.is_timeout()
                    || error.is_connect()
                    || error.is_request()
                    || error_is_retryable_network(&error.to_string());
                let error = format!("Session log HTTP export failed: {error}");
                return if retryable {
                    TransportOutcome::Retryable {
                        error,
                        retry_in_millis: None,
                    }
                } else {
                    TransportOutcome::Failure(error)
                };
            }
        };
        let status = response.status();
        if status.is_success() {
            return TransportOutcome::Success;
        }
        let status_code = status.as_u16();
        if matches!(status_code, 429 | 502 | 503 | 504) {
            return TransportOutcome::Retryable {
                error: format!("Export failed with retryable status {status_code}"),
                retry_in_millis: response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(parse_retry_after_millis),
            };
        }
        TransportOutcome::Failure(format!(
            "Session log HTTP export failed with status {status_code}"
        ))
    }
}

#[derive(Clone)]
enum TransportOutcome {
    Success,
    Failure(String),
    Retryable {
        error: String,
        retry_in_millis: Option<u64>,
    },
}

fn error_is_retryable_network(error: &str) -> bool {
    // reqwest does not expose stable Node-style errno values. Timeouts,
    // connection refusal/reset, DNS, and unreachable-host failures carry these
    // stable crate-level descriptions and correspond to the retryable errno
    // set in the TypeScript transport.
    error.contains("timed out")
        || error.contains("connection refused")
        || error.contains("connection reset")
        || error.contains("dns error")
        || error.contains("unreachable")
}

fn parse_retry_after_millis(value: &str) -> Option<u64> {
    if let Ok(seconds) = value.trim().parse::<i64>() {
        return Some(if seconds > 0 {
            seconds as u64 * 1000
        } else {
            0
        });
    }
    let at = httpdate::parse_http_date(value).ok()?;
    let delay = at
        .duration_since(std::time::SystemTime::now())
        .unwrap_or(Duration::ZERO);
    Some(delay.as_millis().min(u64::MAX as u128) as u64)
}
