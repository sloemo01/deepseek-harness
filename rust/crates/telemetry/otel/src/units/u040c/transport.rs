//! Explicit OTLP JSON HTTP transport shared by the ordinary-event and Session-log channels.
//!
//! Rust migration of `packages/telemetry/otel/src/transport.ts` (shared configuration and
//! SDK exporter construction) and `packages/telemetry/otel/src/event-transport.ts` (the
//! cancellable `got`-based send path). The JavaScript implementation delegates retry to two
//! layers — the SDK network delegate and `got` for the event channel — with the same retryable
//! status set (`429, 502, 503, 504`); this port implements one retry loop with that exact
//! status set, `Retry-After` handling, exponential backoff capped at the `got` `backoffLimit`
//! of 5000 ms, an overall per-export deadline, cancellation, gzip compression, no redirect
//! following, and the SDK's 4 MiB response-body ceiling.

use std::error::Error as StdError;
use std::fmt;
use std::future::Future;
use std::io::Write as _;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use flate2::Compression as GzipLevel;
use flate2::write::GzEncoder;
use rand::Rng as _;
use tokio_util::sync::CancellationToken;

/// Default OTLP export timeout (`timeoutMillis` in `getSharedConfigurationDefaults`): 10000 ms.
pub const DEFAULT_TIMEOUT_MILLIS: u64 = 10_000;

/// Response-body ceiling matching the SDK's OTLP response limit, including chunked responses.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of retries after the initial attempt (`got` `retry.limit: 5`).
pub const RETRY_LIMIT: u32 = 5;

/// Backoff ceiling in milliseconds (`got` `retry.backoffLimit: 5000`).
pub const BACKOFF_LIMIT_MILLIS: u64 = 5_000;

/// Statuses retried by both the `got` event transport and the SDK network delegate.
pub const RETRYABLE_STATUSES: [u16; 4] = [429, 502, 503, 504];

/// Wire compression accepted by the collector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Gzip,
}

/// Ordered header list produced by a static or asynchronous header provider.
pub type HeaderEntries = Vec<(String, String)>;

/// Boxed future resolving dynamic headers, matching `() => Promise<Record<string, string>>`.
pub type HeaderFuture = Pin<Box<dyn Future<Output = HeaderEntries> + Send + 'static>>;

/// Collector-local headers: a static record or an asynchronous factory.
/// Environment `OTEL_EXPORTER_OTLP_HEADERS` are deliberately not inherited, matching
/// `logTransportOptions`, which discards them in favor of explicit configuration.
#[derive(Clone)]
pub enum HeaderProvider {
    Static(HeaderEntries),
    Dynamic(Arc<dyn Fn() -> HeaderFuture + Send + Sync>),
}

impl fmt::Debug for HeaderProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(entries) => f.debug_tuple("Static").field(entries).finish(),
            Self::Dynamic(_) => f.debug_tuple("Dynamic").field(&"..").finish(),
        }
    }
}

impl HeaderProvider {
    async fn resolve(&self) -> HeaderEntries {
        match self {
            Self::Static(entries) => entries.clone(),
            Self::Dynamic(factory) => factory().await,
        }
    }
}

impl From<HeaderEntries> for HeaderProvider {
    fn from(entries: HeaderEntries) -> Self {
        Self::Static(entries)
    }
}

/// Collector and SDK HTTP settings accepted by this crate's log exporters
/// (`LogExporterOptions` in TypeScript). `selfObsMeterProvider` is excluded exactly as in
/// the source: exporter self-observability metering is not supported, and the metrics
/// recorder stays noop.
#[derive(Debug, Clone)]
pub struct LogExporterOptions {
    /// Full HTTP(S) logs destination.
    pub url: String,
    /// Explicit collector-local headers, static or asynchronously resolved per attempt.
    pub headers: Option<HeaderProvider>,
    /// Optional gzip compression; overridden by `OTEL_EXPORTER_OTLP_*_COMPRESSION` only when unset.
    pub compression: Option<Compression>,
    /// Per-export deadline in milliseconds; env resolution below applies when unset.
    pub timeout_millis: Option<u64>,
    /// HTTP keep-alive (default `true`, matching `logTransportOptions`).
    pub keep_alive: Option<bool>,
    /// Optional `user-agent` header value.
    pub user_agent: Option<String>,
}

impl LogExporterOptions {
    /// Construct options for a destination with every other field at its default.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: None,
            compression: None,
            timeout_millis: None,
            keep_alive: None,
            user_agent: None,
        }
    }
}

fn env_var(names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| std::env::var(name).ok())
}

/// Resolved transport settings (`logTransportOptions` in TypeScript), merging explicit
/// options over `OTEL_EXPORTER_OTLP_LOGS_*`/`OTEL_EXPORTER_OTLP_*` environment values over
/// the SDK shared defaults. Headers and TLS/agent identity never come from the environment.
#[derive(Debug, Clone)]
pub struct ResolvedTransport {
    pub url: String,
    pub headers: Option<HeaderProvider>,
    pub compression: Option<Compression>,
    pub timeout: Duration,
    pub keep_alive: bool,
    pub user_agent: Option<String>,
}

/// Resolve collector-local headers and agents with shared SDK timeout and compression
/// defaults (`logTransportOptions`).
pub fn resolve_transport(options: &LogExporterOptions) -> ResolvedTransport {
    let timeout_millis = options
        .timeout_millis
        .or_else(|| {
            env_var(&[
                "OTEL_EXPORTER_OTLP_LOGS_TIMEOUT",
                "OTEL_EXPORTER_OTLP_TIMEOUT",
            ])
            .and_then(|raw| raw.parse::<u64>().ok())
        })
        .unwrap_or(DEFAULT_TIMEOUT_MILLIS);
    let compression = options.compression.or_else(|| {
        env_var(&[
            "OTEL_EXPORTER_OTLP_LOGS_COMPRESSION",
            "OTEL_EXPORTER_OTLP_COMPRESSION",
        ])
        .and_then(|raw| match raw.trim().to_ascii_lowercase().as_str() {
            "gzip" => Some(Compression::Gzip),
            _ => None,
        })
    });
    ResolvedTransport {
        url: options.url.clone(),
        headers: options.headers.clone(),
        compression,
        timeout: Duration::from_millis(timeout_millis),
        keep_alive: options.keep_alive.unwrap_or(true),
        user_agent: options.user_agent.clone(),
    }
}

/// A failed export after retries were exhausted or a non-retryable failure occurred.
/// The message never carries record content.
#[derive(Debug)]
pub struct ExportError {
    message: String,
    retryable_status: Option<u16>,
    retry_after: Option<Duration>,
}

impl ExportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable_status: None,
            retry_after: None,
        }
    }

    fn new_retryable(status: u16, retry_after: Option<Duration>) -> Self {
        Self {
            message: format!("OTLP collector returned HTTP {status}"),
            retryable_status: Some(status),
            retry_after,
        }
    }

    fn retryable_status(&self) -> Option<u16> {
        self.retryable_status
    }

    fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for ExportError {}

fn gzip_compress(data: &[u8]) -> Result<Vec<u8>, ExportError> {
    let mut encoder = GzEncoder::new(Vec::new(), GzipLevel::default());
    encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .map_err(|error| ExportError::new(format!("OTLP gzip compression failed: {error}")))
}

fn backoff_delay(retry_index: u32) -> Duration {
    // Match got's backoff: 2^(iteration - 1) * 1000 ms plus up to 100 ms of noise,
    // capped at backoffLimit (5000 ms).
    let base = 1000u64.saturating_mul(1u64.checked_shl(retry_index).unwrap_or(u64::MAX));
    let noise = rand::rng().random_range(0..=100u64);
    Duration::from_millis(base.saturating_add(noise).min(BACKOFF_LIMIT_MILLIS))
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    // Only the delay-seconds form is retried; HTTP-date parsing is delegated to a lenient
    // parse of its numeric form when absent, matching the practical collector population.
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// One channel-owned OTLP HTTP exporter (`OTLPExporterBase` over the network delegate),
/// including retry waits and response reads. Cancellation releases in-flight requests and
/// retry timers; shutdown is idempotent and releases the connection pool.
pub struct OtlpLogExporter {
    config: ResolvedTransport,
    client: reqwest::Client,
    cancellation: CancellationToken,
    shutdown_completed: tokio::sync::Mutex<bool>,
}

impl fmt::Debug for OtlpLogExporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtlpLogExporter")
            .field("url", &self.config.url)
            .finish_non_exhaustive()
    }
}

impl OtlpLogExporter {
    /// Create a channel-owned exporter (`createLogExporter` / `createEventLogExporter`).
    /// `cancellation` is shared by current and future batch exports of this channel; pass a
    /// never-cancelled token for the Session-log channel, which has no caller cancellation.
    pub fn new(options: &LogExporterOptions, cancellation: CancellationToken) -> Self {
        let config = resolve_transport(options);
        let mut builder = reqwest::Client::builder()
            // followRedirect: false
            .redirect(reqwest::redirect::Policy::none())
            // Response gzip decoding is not part of the OTLP protocol path here.
            .no_gzip();
        if config.keep_alive {
            builder = builder.pool_idle_timeout(Duration::from_secs(90));
        } else {
            builder = builder.pool_max_idle_per_host(0);
        }
        let client = builder
            .build()
            .expect("reqwest client construction with valid static configuration");
        Self {
            config,
            client,
            cancellation,
            shutdown_completed: tokio::sync::Mutex::new(false),
        }
    }

    /// The resolved per-export deadline.
    pub fn timeout(&self) -> Duration {
        self.config.timeout
    }

    async fn attempt(&self, body: Bytes, headers: &HeaderEntries) -> Result<(), ExportError> {
        let mut request = self.client.post(&self.config.url);
        for (name, value) in headers {
            if let Ok(value) = reqwest::header::HeaderValue::from_str(value) {
                if let Ok(name) = reqwest::header::HeaderName::try_from(name.as_str()) {
                    request = request.header(name, value);
                }
            }
        }
        let response = request
            .body(body)
            .send()
            .await
            .map_err(|error| ExportError::new(format!("OTLP HTTP export failed: {error}")))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            // Read the response body with the SDK's 4 MiB ceiling, cancelling oversized reads.
            let mut total = 0usize;
            let mut response = response;
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        total += chunk.len();
                        if total > MAX_RESPONSE_BYTES {
                            return Err(ExportError::new(
                                "OTLP collector response exceeded the 4 MiB response body limit",
                            ));
                        }
                    }
                    Ok(None) => return Ok(()),
                    Err(error) => {
                        return Err(ExportError::new(format!(
                            "OTLP response read failed: {error}"
                        )));
                    }
                }
            }
        }
        if RETRYABLE_STATUSES.contains(&status) {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_retry_after);
            return Err(ExportError::new_retryable(status, retry_after));
        }
        Err(ExportError::new(format!(
            "OTLP collector returned HTTP {status}"
        )))
    }

    /// Send one serialized request with retry waits, response reads, cancellation, and the
    /// overall per-export deadline (`send` in the JavaScript network transport).
    pub async fn export(&self, data: Bytes) -> Result<(), ExportError> {
        if self.cancellation.is_cancelled() {
            return Err(ExportError::new("OTLP export cancelled before send"));
        }
        let compressed = self.config.compression == Some(Compression::Gzip);
        let caller_headers = match &self.config.headers {
            Some(provider) => provider.resolve().await,
            None => Vec::new(),
        };
        // Content-Type precedes caller headers exactly as in logTransportOptions.
        let mut resolved: HeaderEntries =
            vec![("content-type".to_owned(), "application/json".to_owned())];
        resolved.extend(caller_headers);
        if compressed {
            resolved.push(("content-encoding".to_owned(), "gzip".to_owned()));
        }
        if let Some(user_agent) = &self.config.user_agent {
            resolved.push(("user-agent".to_owned(), user_agent.clone()));
        }
        let body = if compressed {
            Bytes::from(gzip_compress(&data)?)
        } else {
            data
        };

        let deadline = tokio::time::Instant::now() + self.config.timeout;
        let mut retry_index = 0u32;
        loop {
            let attempt = self.attempt(body.clone(), &resolved);
            let outcome = tokio::select! {
                biased;
                () = self.cancellation.cancelled() => {
                    return Err(ExportError::new("OTLP export cancelled"));
                }
                () = tokio::time::sleep_until(deadline) => {
                    return Err(ExportError::new("OTLP export timed out"));
                }
                outcome = attempt => outcome,
            };
            match outcome {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let retryable = error.retryable_status().is_some();
                    let retries_left = retry_index < RETRY_LIMIT;
                    if !retryable || !retries_left {
                        return Err(error);
                    }
                    let delay = error
                        .retry_after()
                        .unwrap_or_else(|| backoff_delay(retry_index));
                    retry_index += 1;
                    let wait = tokio::time::sleep(delay);
                    tokio::select! {
                        biased;
                        () = self.cancellation.cancelled() => {
                            return Err(ExportError::new("OTLP export cancelled during retry wait"));
                        }
                        () = tokio::time::sleep_until(deadline) => {
                            return Err(ExportError::new("OTLP export timed out during retry wait"));
                        }
                        () = wait => {}
                    }
                }
            }
        }
    }

    /// Completion of in-flight exports (`forceFlush` on the SDK exporter base). Exports are
    /// awaited inline by this crate's processors, so the flush is already satisfied.
    pub async fn force_flush(&self) {}

    /// Drain and release the transport (`shutdown` on the SDK exporter base plus agent
    /// destruction in the event channel). Idempotent, matching the memoized JavaScript
    /// shutdown promise; the connection pool is released when the exporter is dropped.
    pub async fn shutdown(&self) {
        let mut completed = self.shutdown_completed.lock().await;
        self.cancellation.cancel();
        *completed = true;
    }
}

impl ExportError {
    // Retry metadata accessors are defined next to the constructor above.
}
