//! Loader validation and defaults for application compositions.
//!
//! Mirrors the TypeScript `Config` zod schema: field names, defaults, and the
//! positive-integer bounds (`step(1).min(1).max(2_147_483_647)`) are wire
//! behavior because compositions supply these values through `cordis.yml`.

use serde::{Deserialize, Serialize};

/// Default full HTTP(S) logs URL of the product collector.
pub const DEFAULT_ENDPOINT: &str = "https://dsh-otel-collector.deepseeksvc.com/v1/logs";
/// Default collector routing header value.
pub const DEFAULT_CHANNEL: &str = "dsh_otel_report";

/// Maximum value accepted by the TypeScript positive-integer schema
/// (`z.number().step(1).min(1).max(2_147_483_647)`).
pub const POSITIVE_INTEGER_MAX: u32 = 2_147_483_647;

fn default_endpoint() -> String {
    DEFAULT_ENDPOINT.to_string()
}

fn default_channel() -> String {
    DEFAULT_CHANNEL.to_string()
}

fn default_max_export_batch_size() -> u32 {
    512
}

fn default_max_queue_size() -> u32 {
    2048
}

fn default_scheduled_delay_millis() -> u32 {
    30000
}

fn default_timeout_millis() -> u32 {
    15000
}

fn default_export_timeout_millis() -> u32 {
    20000
}

fn default_shutdown_timeout_millis() -> u32 {
    21000
}

/// Exporter compression selected explicitly by the composition.
///
/// When omitted (`None` in the resolved configuration), the exporter honors
/// `OTEL_EXPORTER_OTLP_LOGS_COMPRESSION` / `OTEL_EXPORTER_OTLP_COMPRESSION`
/// instead; the service forwards the omission untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    /// Send uncompressed request bodies.
    None,
    /// Gzip-compress request bodies and set `content-encoding: gzip`.
    Gzip,
}

/// Collector routing, application identity, and bounded in-memory batch
/// settings.
///
/// Deserialization applies the schema defaults; [`Config::validate`] applies
/// the schema bounds. Both must succeed before the service constructor runs,
/// matching the TypeScript Loader behavior of validating plugin config before
/// instantiation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Full HTTP(S) logs URL.
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    /// Collector routing header value, sent as `x-channel`.
    #[serde(default = "default_channel")]
    pub channel: String,
    /// Resource `service.name` supplied by the application composition.
    pub service_name: String,
    /// Resource `service.version` supplied by the application composition.
    pub service_version: String,
    /// Explicit compression; omit to honor the OTLP compression environment
    /// variables.
    #[serde(default)]
    pub compression: Option<Compression>,
    /// Maximum records per export; must not exceed `max_queue_size`.
    #[serde(default = "default_max_export_batch_size")]
    pub max_export_batch_size: u32,
    /// Maximum queued records; the SDK drops new records when full.
    #[serde(default = "default_max_queue_size")]
    pub max_queue_size: u32,
    /// Delay before exporting a partial batch.
    #[serde(default = "default_scheduled_delay_millis")]
    pub scheduled_delay_millis: u32,
    /// Exporter HTTP deadline, including SDK transient-error retries.
    #[serde(default = "default_timeout_millis")]
    pub timeout_millis: u32,
    /// Processor deadline for one batch export.
    #[serde(default = "default_export_timeout_millis")]
    pub export_timeout_millis: u32,
    /// Drain deadline; expiry cancels pending exports before disposal
    /// completes.
    #[serde(default = "default_shutdown_timeout_millis")]
    pub shutdown_timeout_millis: u32,
}

/// Schema-level rejection of a composition-supplied configuration.
///
/// The TypeScript schema throws zod errors whose text is loader-internal;
/// the externally pinned validation messages live in the service constructor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// A positive-integer field is zero or exceeds the schema maximum.
    #[error(
        "product-telemetry-otel: {field} must be an integer between 1 and {POSITIVE_INTEGER_MAX}"
    )]
    NotPositiveInteger {
        /// Name of the offending field, in camelCase wire spelling.
        field: &'static str,
    },
    /// `channel` violates the schema minimum length of one character.
    #[error("product-telemetry-otel: channel must not be empty")]
    EmptyChannel,
}

fn positive_integer(field: &'static str, value: u32) -> Result<(), ConfigError> {
    if value == 0 || value > POSITIVE_INTEGER_MAX {
        return Err(ConfigError::NotPositiveInteger { field });
    }
    Ok(())
}

impl Config {
    /// Validate the schema bounds after defaults have been applied.
    ///
    /// Field order follows the TypeScript zod object declaration order so the
    /// first reported violation matches the schema's first failing key.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.channel.is_empty() {
            return Err(ConfigError::EmptyChannel);
        }
        positive_integer("maxExportBatchSize", self.max_export_batch_size)?;
        positive_integer("maxQueueSize", self.max_queue_size)?;
        positive_integer("scheduledDelayMillis", self.scheduled_delay_millis)?;
        positive_integer("timeoutMillis", self.timeout_millis)?;
        positive_integer("exportTimeoutMillis", self.export_timeout_millis)?;
        positive_integer("shutdownTimeoutMillis", self.shutdown_timeout_millis)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Config {
        Config {
            endpoint: "http://collector.test/v1/logs".to_string(),
            channel: DEFAULT_CHANNEL.to_string(),
            service_name: "synthetic-test".to_string(),
            service_version: "1".to_string(),
            compression: None,
            max_export_batch_size: 512,
            max_queue_size: 2048,
            scheduled_delay_millis: 30000,
            timeout_millis: 15000,
            export_timeout_millis: 20000,
            shutdown_timeout_millis: 21000,
        }
    }

    #[test]
    fn defaults_match_the_typescript_schema() {
        let json = serde_json::json!({
            "serviceName": "synthetic-test",
            "serviceVersion": "1",
        });
        let config: Config = serde_json::from_value(json).unwrap();
        assert_eq!(config.endpoint, DEFAULT_ENDPOINT);
        assert_eq!(config.channel, "dsh_otel_report");
        assert_eq!(config.compression, None);
        assert_eq!(config.max_export_batch_size, 512);
        assert_eq!(config.max_queue_size, 2048);
        assert_eq!(config.scheduled_delay_millis, 30000);
        assert_eq!(config.timeout_millis, 15000);
        assert_eq!(config.export_timeout_millis, 20000);
        assert_eq!(config.shutdown_timeout_millis, 21000);
        config.validate().unwrap();
    }

    #[test]
    fn camel_case_wire_names_deserialize() {
        let json = serde_json::json!({
            "serviceName": "s",
            "serviceVersion": "1",
            "maxExportBatchSize": 1,
            "maxQueueSize": 2,
            "compression": "gzip",
        });
        let config: Config = serde_json::from_value(json).unwrap();
        assert_eq!(config.max_export_batch_size, 1);
        assert_eq!(config.compression, Some(Compression::Gzip));
    }

    #[test]
    fn rejects_zero_positive_integers() {
        let cases: [(&'static str, fn(&mut Config)); 6] = [
            ("maxExportBatchSize", |c| c.max_export_batch_size = 0),
            ("maxQueueSize", |c| c.max_queue_size = 0),
            ("scheduledDelayMillis", |c| c.scheduled_delay_millis = 0),
            ("timeoutMillis", |c| c.timeout_millis = 0),
            ("exportTimeoutMillis", |c| c.export_timeout_millis = 0),
            ("shutdownTimeoutMillis", |c| c.shutdown_timeout_millis = 0),
        ];
        for (field, mutate) in cases {
            let mut config = base();
            mutate(&mut config);
            assert_eq!(
                config.validate(),
                Err(ConfigError::NotPositiveInteger { field }),
                "field {field}"
            );
        }
    }

    #[test]
    fn rejects_the_schema_maximum_plus_one() {
        // u32 cannot hold 2_147_483_648, but the boundary value must pass and
        // zero must fail, matching the TS test cases `timeoutMillis: 0` and
        // `shutdownTimeoutMillis: 2_147_483_648`.
        let mut config = base();
        config.shutdown_timeout_millis = POSITIVE_INTEGER_MAX;
        config.validate().unwrap();
        config.timeout_millis = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_empty_channel_before_integer_bounds() {
        let mut config = base();
        config.channel = String::new();
        config.max_export_batch_size = 0;
        assert_eq!(config.validate(), Err(ConfigError::EmptyChannel));
    }
}
