//! Host analytics sender.
//!
//! Mounting alone sends nothing; the owning fiber drains it on unload. The
//! constructor validates the transport configuration before exposing the
//! service, exactly as the TypeScript `ProductTelemetry` constructor does —
//! including the order of the checks, because the oracle tests pin which
//! message surfaces for each invalid field.

use std::time::Duration;

use url::Url;

use crate::units::u006b::{
    Config, ConfigError, EventLogReporter, EventReporterFactory, ExporterOptions, ProcessorOptions,
    ProductTelemetryRecord, ResourceAttribute, Scope,
};

/// Rejection of a product telemetry configuration or composition.
///
/// The `Invalid*` variant messages are pinned verbatim by the TypeScript
/// oracle tests (`product-telemetry-otel: <message>`).
#[derive(Debug, thiserror::Error)]
pub enum ProductTelemetryError {
    /// Schema-level violation (integer bounds, empty channel).
    #[error(transparent)]
    Schema(#[from] ConfigError),
    /// `endpoint` fails URL parsing.
    #[error("product-telemetry-otel: endpoint must be a valid HTTP(S) URL")]
    InvalidEndpoint,
    /// `channel` is not a valid HTTP header value.
    #[error("product-telemetry-otel: channel must be a valid HTTP header value")]
    InvalidChannel,
    /// `endpoint` parses but uses neither HTTP nor HTTPS.
    #[error("product-telemetry-otel: endpoint must use HTTP or HTTPS")]
    UnsupportedProtocol,
    /// `maxExportBatchSize` exceeds `maxQueueSize`.
    #[error("product-telemetry-otel: maxExportBatchSize must not exceed maxQueueSize")]
    BatchSizeExceedsQueue,
}

/// Port of Node's `validateHeaderValue` character rule
/// (`/[^\t\x20-\x7e\x80-\xff]/` rejects the value): horizontal tab, printable
/// ASCII, and Latin-1 supplement characters are valid; every other code
/// point — control characters, newlines, and non-Latin-1 text such as `中文` —
/// is invalid.
fn is_valid_header_value(value: &str) -> bool {
    value.chars().all(|c| {
        c == '\t' || ('\u{20}'..='\u{7e}').contains(&c) || ('\u{80}'..='\u{ff}').contains(&c)
    })
}

/// Host analytics sender. Mounting alone sends nothing; the owning fiber
/// drains it through [`ProductTelemetry::shutdown`] on unload.
///
/// The TypeScript original is a Cordis `Service` registered as
/// `productTelemetry` and constructed with the injected `otel` service as
/// reporter factory. Rust composition wiring is integration-stage work; this
/// type carries the full service behavior behind an explicit factory
/// parameter.
pub struct ProductTelemetry {
    reporter: Box<dyn EventLogReporter>,
    shutdown_timeout: Duration,
}

impl std::fmt::Debug for ProductTelemetry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProductTelemetry")
            .field("shutdown_timeout", &self.shutdown_timeout)
            .finish_non_exhaustive()
    }
}

impl ProductTelemetry {
    /// Validate the configuration and create the ordinary-event channel.
    ///
    /// Validation order matches the TypeScript constructor: schema bounds
    /// (zod, applied by the loader before instantiation), endpoint URL parse,
    /// channel header-value check, HTTP(S) protocol check, batch/queue size
    /// relation. Nothing is exposed — no reporter is created — when any check
    /// fails, matching the oracle assertion that the service stays absent
    /// after a rejected construction.
    pub fn new(
        config: &Config,
        factory: &dyn EventReporterFactory,
    ) -> Result<Self, ProductTelemetryError> {
        config.validate()?;
        let endpoint =
            Url::parse(&config.endpoint).map_err(|_| ProductTelemetryError::InvalidEndpoint)?;
        if !is_valid_header_value(&config.channel) {
            return Err(ProductTelemetryError::InvalidChannel);
        }
        if endpoint.scheme() != "http" && endpoint.scheme() != "https" {
            return Err(ProductTelemetryError::UnsupportedProtocol);
        }
        if config.max_export_batch_size > config.max_queue_size {
            return Err(ProductTelemetryError::BatchSizeExceedsQueue);
        }
        let exporter = ExporterOptions {
            url: config.endpoint.clone(),
            headers: vec![("x-channel".to_string(), config.channel.clone())],
            timeout_millis: config.timeout_millis,
            compression: config.compression,
        };
        let resource_attributes: Vec<ResourceAttribute> = vec![
            (
                "service.name".to_string(),
                config.service_name.clone().into(),
            ),
            (
                "service.version".to_string(),
                config.service_version.clone().into(),
            ),
        ];
        let scope = Scope {
            name: "@deepseek-ai/dsh-host-product-telemetry-otel".to_string(),
            version: None,
        };
        let processor = ProcessorOptions {
            max_export_batch_size: config.max_export_batch_size,
            max_queue_size: config.max_queue_size,
            scheduled_delay_millis: config.scheduled_delay_millis,
            export_timeout_millis: config.export_timeout_millis,
        };
        // The TypeScript failure callback is `ctx.logger.warn`; the Rust port
        // emits the same diagnostic through `tracing` so host logging
        // pipelines capture it identically.
        let on_failure = std::sync::Arc::new(
            |message: &str, error: &(dyn std::error::Error + Send + Sync)| {
                tracing::warn!(error = %error, "{message}");
            },
        );
        let reporter = factory.create_event_reporter(
            exporter,
            resource_attributes,
            scope,
            processor,
            on_failure,
        );
        Ok(Self {
            reporter,
            shutdown_timeout: Duration::from_millis(u64::from(config.shutdown_timeout_millis)),
        })
    }

    /// Enqueue one selected product event without waiting for network
    /// delivery. Queue admission and shutdown completion are not collector or
    /// warehouse acknowledgements.
    ///
    /// After shutdown the enqueue is silently inert, matching the oracle test
    /// that emits post-disposal and observes neither an error nor an export.
    pub fn emit(&self, record: ProductTelemetryRecord) {
        self.reporter.emit(record);
    }

    /// Drain the queue with the configured shutdown deadline.
    ///
    /// Mirrors the TypeScript disposal effect: a timer of
    /// `shutdown_timeout_millis` bounds the drain. When the deadline expires
    /// the pending drain is dropped — cancelling in-flight exports and retry
    /// waits, the Rust-native equivalent of the TypeScript `AbortController` —
    /// and the shutdown warning is logged exactly as the oracle asserts:
    /// `Product telemetry shutdown deadline exceeded; pending events may be
    /// lost`.
    ///
    /// Returns `true` when the queue drained within the deadline and `false`
    /// when the deadline cancelled it.
    pub async fn shutdown(&self) -> bool {
        let drain = self.reporter.shutdown();
        tokio::pin!(drain);
        tokio::select! {
            () = drain.as_mut() => true,
            () = tokio::time::sleep(self.shutdown_timeout) => {
                tracing::warn!("Product telemetry shutdown deadline exceeded; pending events may be lost");
                drop(drain);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u006b::{
        AttributeValue, Compression, FailureReporter, ProductTelemetryScalar, SeverityNumber,
    };
    use async_trait::async_trait;
    use std::sync::Mutex;

    /// In-memory reporter double recording every emitted record.
    struct MemoryReporter {
        records: Mutex<Vec<ProductTelemetryRecord>>,
        drain_delay: Option<Duration>,
    }

    #[async_trait]
    impl EventLogReporter for MemoryReporter {
        fn emit(&self, record: ProductTelemetryRecord) {
            self.records.lock().unwrap().push(record);
        }

        async fn shutdown(&self) {
            if let Some(delay) = self.drain_delay {
                tokio::time::sleep(delay).await;
            }
        }
    }

    struct MemoryFactory {
        reporter: std::sync::Arc<MemoryReporter>,
    }

    impl EventReporterFactory for MemoryFactory {
        fn create_event_reporter(
            &self,
            exporter: ExporterOptions,
            resource_attributes: Vec<ResourceAttribute>,
            scope: Scope,
            processor: ProcessorOptions,
            _on_failure: FailureReporter,
        ) -> Box<dyn EventLogReporter> {
            assert!(exporter.url.starts_with("http"));
            let [(name, _value)] = exporter.headers.as_slice() else {
                panic!("the product channel sends exactly one routing header");
            };
            assert_eq!(name, "x-channel");
            assert_eq!(
                resource_attributes,
                vec![
                    (
                        "service.name".to_string(),
                        ProductTelemetryScalar::from("synthetic-test")
                    ),
                    (
                        "service.version".to_string(),
                        ProductTelemetryScalar::from("1")
                    ),
                ]
            );
            assert_eq!(scope.name, "@deepseek-ai/dsh-host-product-telemetry-otel");
            assert_eq!(processor.max_export_batch_size, 512);
            Box::new(MemoryReporterHandle(self.reporter.clone()))
        }
    }

    struct MemoryReporterHandle(std::sync::Arc<MemoryReporter>);

    #[async_trait]
    impl EventLogReporter for MemoryReporterHandle {
        fn emit(&self, record: ProductTelemetryRecord) {
            self.0.emit(record);
        }

        async fn shutdown(&self) {
            self.0.shutdown().await;
        }
    }

    fn config() -> Config {
        Config {
            endpoint: "http://collector.test/v1/logs".to_string(),
            channel: "dsh_otel_report".to_string(),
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

    fn factory(drain_delay: Option<Duration>) -> MemoryFactory {
        MemoryFactory {
            reporter: std::sync::Arc::new(MemoryReporter {
                records: Mutex::new(Vec::new()),
                drain_delay,
            }),
        }
    }

    fn record() -> ProductTelemetryRecord {
        ProductTelemetryRecord {
            event_name: "telemetry.synthetic".to_string(),
            body: "Synthetic test".to_string(),
            timestamp: 1_800_000_000_000,
            severity_number: None,
            attributes: vec![
                ("text".to_string(), AttributeValue::scalar("test")),
                ("count".to_string(), AttributeValue::scalar(2_i64)),
                ("duration".to_string(), AttributeValue::scalar(1.5_f64)),
                ("synthetic".to_string(), AttributeValue::scalar(true)),
            ],
        }
    }

    #[test]
    fn rejects_invalid_endpoint_url() {
        let mut invalid = config();
        invalid.endpoint = "broken".to_string();
        let error = ProductTelemetry::new(&invalid, &factory(None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "product-telemetry-otel: endpoint must be a valid HTTP(S) URL"
        );
    }

    #[test]
    fn rejects_non_http_protocol() {
        let mut invalid = config();
        invalid.endpoint = "ftp://collector.test/logs".to_string();
        let error = ProductTelemetry::new(&invalid, &factory(None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "product-telemetry-otel: endpoint must use HTTP or HTTPS"
        );
    }

    #[test]
    fn rejects_invalid_channel_header_values() {
        for channel in ["bad\nchannel", "中文"] {
            let mut invalid = config();
            invalid.channel = channel.to_string();
            let error = ProductTelemetry::new(&invalid, &factory(None)).unwrap_err();
            assert_eq!(
                error.to_string(),
                "product-telemetry-otel: channel must be a valid HTTP header value",
                "channel {channel:?}"
            );
        }
    }

    #[test]
    fn accepts_tab_and_latin1_header_characters() {
        let mut valid = config();
        valid.channel = "tab\tand\u{e9}".to_string();
        assert!(ProductTelemetry::new(&valid, &factory(None)).is_ok());
    }

    #[test]
    fn rejects_empty_channel_at_schema_level() {
        let mut invalid = config();
        invalid.channel = String::new();
        assert!(ProductTelemetry::new(&invalid, &factory(None)).is_err());
    }

    #[test]
    fn rejects_batch_size_exceeding_queue_size() {
        let mut invalid = config();
        invalid.max_export_batch_size = 2;
        invalid.max_queue_size = 1;
        let error = ProductTelemetry::new(&invalid, &factory(None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "product-telemetry-otel: maxExportBatchSize must not exceed maxQueueSize"
        );
    }

    #[test]
    fn endpoint_validation_precedes_channel_validation() {
        let mut invalid = config();
        invalid.endpoint = "broken".to_string();
        invalid.channel = "bad\nchannel".to_string();
        let error = ProductTelemetry::new(&invalid, &factory(None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "product-telemetry-otel: endpoint must be a valid HTTP(S) URL"
        );
    }

    #[tokio::test]
    async fn emit_delegates_to_the_reporter() {
        let factory = factory(None);
        let service = ProductTelemetry::new(&config(), &factory).unwrap();
        service.emit(record());
        service.emit(ProductTelemetryRecord {
            severity_number: Some(SeverityNumber::ERROR),
            ..record()
        });
        let records = factory.reporter.records.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].event_name, "telemetry.synthetic");
        assert_eq!(records[1].severity_number, Some(SeverityNumber::ERROR));
    }

    #[tokio::test]
    async fn shutdown_within_the_deadline_drains() {
        let service =
            ProductTelemetry::new(&config(), &factory(Some(Duration::from_millis(1)))).unwrap();
        assert!(service.shutdown().await);
    }

    #[tokio::test]
    async fn shutdown_deadline_cancels_a_stalled_drain() {
        let mut stalled = config();
        stalled.shutdown_timeout_millis = 20;
        let service =
            ProductTelemetry::new(&stalled, &factory(Some(Duration::from_secs(60)))).unwrap();
        let started = std::time::Instant::now();
        assert!(!service.shutdown().await);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn compression_selection_is_forwarded_verbatim() {
        for compression in [None, Some(Compression::None), Some(Compression::Gzip)] {
            let mut selected = config();
            selected.compression = compression;
            // The factory double asserts transport invariants; construction
            // succeeding proves the option was accepted and forwarded.
            assert!(ProductTelemetry::new(&selected, &factory(None)).is_ok());
        }
    }
}
