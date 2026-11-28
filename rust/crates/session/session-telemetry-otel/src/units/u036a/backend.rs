//! Feedback-authorized OpenTelemetry Session backend.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use dsh_core::{events::EventEnvelope, ids::SessionId, session_header::SessionHeader};
use dsh_prelude::serde_json::Value;
use url::Url;

use super::{
    identity::get_or_create_anonymous_user_id,
    otlp::InstrumentationScope,
    reporter::{SessionLogOptions, SessionLogRecord, SessionLogReporter},
    types::{
        CanonicalSession, Config, DEFAULT_TELEMETRY_MODE, FeedbackCommittedInspection,
        PassThroughRedactor, RecordRedactor, SessionTelemetryChannel, SessionTelemetryMode,
        SessionTelemetryRecord, SessionTelemetrySharingStatus, SessionTelemetrySourceEvent,
        TelemetryAttributeValue, TelemetryLogger, TracingTelemetryLogger,
    },
};

pub const DISABLED_FEEDBACK_WARNING: &str =
    "OpenTelemetry session upload is DISABLED; this feedback is not uploaded through OpenTelemetry";
pub const NON_CANONICAL_EVENT_WARNING: &str =
    "session telemetry ignored an event absent from the canonical session log";
pub const DEFAULT_SHUTDOWN_TIMEOUT_MILLIS: u64 = 3_000;

// Node clamps larger timer delays to one millisecond. This is a runtime
// protocol limit, not a deployment default.
pub const MAX_TIMER_DELAY_MILLIS: u64 = 2_147_483_647;

/// Version of the TypeScript package at the migration oracle commit. The Rust
/// scaffold crates are all `0.0.0`, so keeping the oracle package version here
/// preserves the instrumentation-scope and resource wire values until native
/// packaging metadata exists.
pub const ORACLE_PACKAGE_VERSION: &str = "0.2.3-alpha.2";
pub const APP_PRODUCT: &str = "deepseek-harness";
pub const APP_REPOSITORY_URL: &str = "https://github.com/deepseek-ai/deepseek-harness";

/// Format a JavaScript number the way `String(number)` does in oracle diagnostics.
pub fn format_js_number(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value == f64::INFINITY {
        "Infinity".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_owned()
    } else if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// Static public application identity carried on the OTLP resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppIdentity {
    pub product: &'static str,
    pub version: &'static str,
    pub url: &'static str,
}

pub const APP_IDENTITY: AppIdentity = AppIdentity {
    product: APP_PRODUCT,
    version: ORACLE_PACKAGE_VERSION,
    url: APP_REPOSITORY_URL,
};

/// Host-owned integration dependencies for the backend.
#[derive(Clone)]
pub struct OpenTelemetryBackendDependencies {
    pub logger: Arc<dyn TelemetryLogger>,
    pub redactor: Arc<dyn RecordRedactor>,
    /// Harness-home-scoped anonymous user id provider.
    pub anonymous_user_id: Arc<dyn Fn() -> String + Send + Sync>,
    pub app_identity: AppIdentity,
    /// Version of this instrumentation scope (`session-telemetry-otel`).
    pub scope_version: String,
}

impl Default for OpenTelemetryBackendDependencies {
    fn default() -> Self {
        Self {
            logger: Arc::new(TracingTelemetryLogger),
            redactor: Arc::new(PassThroughRedactor),
            anonymous_user_id: Arc::new(get_or_create_anonymous_user_id),
            app_identity: APP_IDENTITY,
            scope_version: ORACLE_PACKAGE_VERSION.to_owned(),
        }
    }
}

impl std::fmt::Debug for OpenTelemetryBackendDependencies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenTelemetryBackendDependencies")
            .finish_non_exhaustive()
    }
}

/// Constructor configuration failure. The display string is intentionally the
/// oracle's exact failure text without an additional Rust error prefix.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{0}")]
pub struct SessionTelemetryOtelError(pub String);

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

fn sharing_status_for(mode: SessionTelemetryMode) -> SessionTelemetrySharingStatus {
    match mode {
        SessionTelemetryMode::FeedbackOnly => SessionTelemetrySharingStatus::FeedbackOnly,
        SessionTelemetryMode::Disabled => SessionTelemetrySharingStatus::Disabled,
    }
}

/// Only this Session's explicit feedback authorizes replay; fork seeds do not.
pub fn is_feedback(session: &dyn CanonicalSession, event: &EventEnvelope) -> bool {
    if event.seq.get() < session.inherited_event_count() {
        return false;
    }
    match event.kind.as_str() {
        "feedback/record" => true,
        "feedback/message-put" | "feedback/message-delete" => {
            event.data.get("sessionId").and_then(Value::as_str) == Some(session.id().as_str())
        }
        _ => false,
    }
}

struct BackendInner {
    sharing: SessionTelemetrySharingStatus,
    reporter: Option<SessionLogReporter>,
    shutdown_timeout_millis: f64,
    logger: Arc<dyn TelemetryLogger>,
    redactor: Arc<dyn RecordRedactor>,
    handoff_cursors: Mutex<HashMap<u64, i64>>,
    capture_mutex: Mutex<()>,
}

/// The backend plugin. It always represents the `sessionTelemetry` service:
/// direct `emit` is deliberately a no-op, and only canonical feedback captured
/// through [`Self::handle_session_event`] or [`Self::handle_feedback_committed`]
/// authorizes replay.
#[derive(Clone)]
pub struct OpenTelemetrySessionBackend {
    inner: Arc<BackendInner>,
}

impl std::fmt::Debug for OpenTelemetrySessionBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenTelemetrySessionBackend")
            .field("sharing", &self.inner.sharing)
            .finish_non_exhaustive()
    }
}

impl OpenTelemetrySessionBackend {
    /// Cordis injection keys declared by the TypeScript service class.
    pub const INJECT: [&'static str; 2] = ["sessions", "otel"];

    /// Validate configuration and construct the mode-specific backend.
    pub fn new(
        config: Config,
        dependencies: OpenTelemetryBackendDependencies,
    ) -> Result<Self, SessionTelemetryOtelError> {
        let mode = config.mode.unwrap_or(DEFAULT_TELEMETRY_MODE);
        let sharing = sharing_status_for(mode);
        if mode == SessionTelemetryMode::Disabled {
            return Ok(Self {
                inner: Arc::new(BackendInner {
                    sharing,
                    reporter: None,
                    shutdown_timeout_millis: DEFAULT_SHUTDOWN_TIMEOUT_MILLIS as f64,
                    logger: dependencies.logger,
                    redactor: dependencies.redactor,
                    handoff_cursors: Mutex::new(HashMap::new()),
                    capture_mutex: Mutex::new(()),
                }),
            });
        }

        let exporter = config.exporter.clone().unwrap_or_default();
        let url = exporter.url.clone().unwrap_or_default();
        if url.is_empty() {
            return Err(SessionTelemetryOtelError(
                "session-telemetry-otel: exporter.url is required (the full OTLP logs endpoint)"
                    .to_owned(),
            ));
        }
        let parsed = Url::parse(&url).map_err(|_| {
            SessionTelemetryOtelError(format!(
                "session-telemetry-otel: exporter.url is not a valid URL: {}",
                json_string(&url)
            ))
        })?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(SessionTelemetryOtelError(format!(
                "session-telemetry-otel: exporter.url must be http(s), got {}:",
                parsed.scheme()
            )));
        }

        // Reject empty batches before allocating the reporter. The reporter's
        // own validator rejects values above the timer/protocol range too.
        if let Some(batch_size) = config
            .processor
            .as_ref()
            .and_then(|processor| processor.max_export_batch_size)
            && (!batch_size.is_finite() || batch_size.fract() != 0.0 || batch_size < 1.0)
        {
            return Err(SessionTelemetryOtelError(format!(
                "session-telemetry-otel: processor.maxExportBatchSize must be a positive integer, got {}",
                format_js_number(batch_size)
            )));
        }

        let shutdown_timeout = config
            .shutdown_timeout_millis
            .unwrap_or(DEFAULT_SHUTDOWN_TIMEOUT_MILLIS as f64);
        if !shutdown_timeout.is_finite()
            || shutdown_timeout <= 0.0
            || shutdown_timeout > MAX_TIMER_DELAY_MILLIS as f64
        {
            return Err(SessionTelemetryOtelError(format!(
                "session-telemetry-otel: shutdownTimeoutMillis must be a positive finite number no greater than {MAX_TIMER_DELAY_MILLIS}, got {}",
                format_js_number(shutdown_timeout)
            )));
        }
        let shutdown_timeout_millis = shutdown_timeout;

        let mut resource_attributes: BTreeMap<String, TelemetryAttributeValue> = BTreeMap::new();
        resource_attributes.insert(
            "service.name".to_owned(),
            TelemetryAttributeValue::String(dependencies.app_identity.product.to_owned()),
        );
        resource_attributes.insert(
            "service.version".to_owned(),
            TelemetryAttributeValue::String(dependencies.app_identity.version.to_owned()),
        );
        resource_attributes.insert(
            "user.id".to_owned(),
            TelemetryAttributeValue::String((dependencies.anonymous_user_id)()),
        );

        let logger_for_failures = dependencies.logger.clone();
        let on_failure: super::reporter::SessionLogFailureHook =
            Arc::new(move |message: String, error: Option<String>| {
                if let Some(error) = error {
                    logger_for_failures.warn_with_error(&message, &error);
                } else {
                    logger_for_failures.warn(&message);
                }
            });
        let reporter = SessionLogReporter::new(SessionLogOptions {
            exporter,
            processor: config.processor.clone(),
            max_request_bytes: config.max_request_bytes,
            scope: InstrumentationScope {
                name: "@deepseek-ai/dsh-session-telemetry-otel".to_owned(),
                version: Some(dependencies.scope_version.clone()),
            },
            resource_attributes,
            on_failure,
        })
        .map_err(SessionTelemetryOtelError)?;

        Ok(Self {
            inner: Arc::new(BackendInner {
                sharing,
                reporter: Some(reporter),
                shutdown_timeout_millis,
                logger: dependencies.logger,
                redactor: dependencies.redactor,
                handoff_cursors: Mutex::new(HashMap::new()),
                capture_mutex: Mutex::new(()),
            }),
        })
    }

    pub fn sharing(&self) -> SessionTelemetrySharingStatus {
        self.inner.sharing
    }

    /// Drop direct records. Only a new canonical feedback submission can
    /// authorize capture through the private coordinator path.
    pub fn emit(&self, _record: SessionTelemetryRecord) {}

    /// Process one live `session/event` emission.
    pub fn handle_session_event(&self, session: &dyn CanonicalSession, event: &EventEnvelope) {
        if !is_feedback(session, event) {
            return;
        }
        if self.inner.reporter.is_none() {
            self.inner.logger.warn(DISABLED_FEEDBACK_WARNING);
            return;
        }
        if !session.is_canonical_event(event) {
            self.inner.logger.warn(NON_CANONICAL_EVENT_WARNING);
            return;
        }
        self.capture_session(session, Some(event.seq.get()));
    }

    /// Process one cold feedback commit inspection. The backend reconstructs a
    /// detached canonical-log view and captures it only when its final event is
    /// this session's own feedback.
    pub fn handle_feedback_committed(&self, inspection: FeedbackCommittedInspection) {
        if self.inner.reporter.is_none() {
            return;
        }
        let Some(committed) = inspection.events.last().cloned() else {
            return;
        };
        let session = RestoredCanonicalSession::new(
            inspection.meta,
            inspection.events,
            inspection.inherited_event_count,
        );
        if is_feedback(&session, &committed) {
            self.capture_session(&session, Some(committed.seq.get()));
        }
    }

    /// Capture the canonical suffix after this Session object's handoff cursor,
    /// optionally stopping at an inclusive sequence boundary.
    pub fn capture_session(&self, session: &dyn CanonicalSession, through_seq: Option<u64>) {
        let _capture_guard = self
            .inner
            .capture_mutex
            .lock()
            .expect("session telemetry capture mutex poisoned");
        let cursor = self
            .inner
            .handoff_cursors
            .lock()
            .expect("session telemetry cursor mutex poisoned")
            .get(&session.capture_key())
            .copied()
            // This backend composes the coordinator with `includeHistory: true`.
            .unwrap_or(-1);
        let from_seq = if cursor < 0 { 0 } else { cursor as u64 + 1 };
        for event in session.snapshot_events_from(from_seq) {
            if let Some(through) = through_seq
                && event.seq.get() > through
            {
                break;
            }
            match self.capture_event(session, &event) {
                Ok(()) => {
                    self.inner
                        .handoff_cursors
                        .lock()
                        .expect("session telemetry cursor mutex poisoned")
                        .insert(session.capture_key(), event.seq.get() as i64);
                }
                Err(error) => {
                    self.inner
                        .logger
                        .warn(&format!("telemetry: capture step failed: {error}"));
                }
            }
        }
    }

    fn capture_event(
        &self,
        session: &dyn CanonicalSession,
        event: &EventEnvelope,
    ) -> Result<(), String> {
        let mut envelope_value = dsh_prelude::serde_json::to_value(event)
            .map_err(|error| format!("session envelope serialization failed: {error}"))?;
        if let Some(object) = envelope_value.as_object_mut() {
            object.remove("data");
        }
        let header = session.header();
        let mut attributes = BTreeMap::new();
        attributes.insert(
            "session.id".to_owned(),
            TelemetryAttributeValue::String(session.id().to_string()),
        );
        attributes.insert(
            "session.format_version".to_owned(),
            TelemetryAttributeValue::Number(header.version as f64),
        );
        attributes.insert(
            "event.type".to_owned(),
            TelemetryAttributeValue::String(event.kind.clone()),
        );
        attributes.insert(
            "event.seq".to_owned(),
            TelemetryAttributeValue::Number(event.seq.get() as f64),
        );
        if let Some(cwd) = &header.cwd {
            attributes.insert(
                "session.cwd".to_owned(),
                TelemetryAttributeValue::String(cwd.clone()),
            );
        }
        if let Some(parent) = &header.parent_session {
            attributes.insert(
                "session.parent_id".to_owned(),
                TelemetryAttributeValue::String(parent.to_string()),
            );
        }
        if header.is_seeded {
            attributes.insert(
                "session.seed_length".to_owned(),
                TelemetryAttributeValue::Number(session.inherited_event_count() as f64),
            );
        }

        let record = SessionTelemetryRecord {
            source_event: Some(SessionTelemetrySourceEvent {
                session_id: session.id().clone(),
                envelope: envelope_value,
            }),
            channel: SessionTelemetryChannel::Ledger,
            time: event.time,
            severity: severity_of(event),
            attributes,
            body: event.data.clone(),
        };
        let redacted = self.inner.redactor.redact(record)?;
        self.enqueue(redacted);
        Ok(())
    }

    /// Private sink used only after canonical feedback authorization.
    fn enqueue(&self, record: SessionTelemetryRecord) {
        let Some(source_event) = record.source_event else {
            self.inner
                .logger
                .warn("Session log record withheld: redaction removed sourceEvent");
            return;
        };
        let Some(reporter) = &self.inner.reporter else {
            return;
        };
        let mut event = source_event.envelope;
        if let Some(object) = event.as_object_mut() {
            object.insert("data".to_owned(), record.body);
        }
        reporter.report_session_log(SessionLogRecord {
            session_id: source_event.session_id.to_string(),
            event,
            attributes: record.attributes,
            severity_number: Some(record.severity.severity_number()),
        });
    }

    /// Drain queued HTTP requests until the deployment deadline. The watchdog
    /// never releases an unsettled transport slot. At the outer deadline queued
    /// records are abandoned and no further requests may start.
    pub async fn shutdown(&self) -> Result<(), SessionTelemetryOtelError> {
        let Some(reporter) = &self.inner.reporter else {
            return Ok(());
        };
        let outcome = dsh_prelude::tokio::time::timeout(
            Duration::from_secs_f64(self.inner.shutdown_timeout_millis / 1000.0),
            reporter.shutdown(),
        )
        .await;
        match outcome {
            Ok(()) => Ok(()),
            Err(_) => {
                reporter.stop_pending();
                Err(SessionTelemetryOtelError(format!(
                    "session-telemetry-otel: provider shutdown exceeded {}ms",
                    format_js_number(self.inner.shutdown_timeout_millis)
                )))
            }
        }
    }
}

/// Cordis plugin adapter for the backend service.
///
/// This adapter preserves service registration ownership and teardown ordering.
/// Native event subscriptions are intentionally not invented here: the Session
/// store/event-bus migration unit must call [`OpenTelemetrySessionBackend::handle_session_event`]
/// for `session/event` and [`OpenTelemetrySessionBackend::handle_feedback_committed`]
/// for `feedback/committed` with its canonical objects. Those calls are exact
/// synchronous backend entry points; registering them remains the bus owner's role.
pub struct OpenTelemetrySessionBackendPlugin {
    config: Config,
    dependencies: OpenTelemetryBackendDependencies,
}

impl OpenTelemetrySessionBackendPlugin {
    pub fn new(config: Config, dependencies: OpenTelemetryBackendDependencies) -> Self {
        Self {
            config,
            dependencies,
        }
    }
}

#[async_trait::async_trait]
impl dsh_cordis::Plugin for OpenTelemetrySessionBackendPlugin {
    fn name(&self) -> &'static str {
        "session-telemetry-otel"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
        let backend = Arc::new(OpenTelemetrySessionBackend::new(
            self.config.clone(),
            self.dependencies.clone(),
        )?);
        ctx.provide("sessionTelemetry", backend.clone())?;
        let logger = self.dependencies.logger.clone();
        ctx.effect(move || async move {
            if let Err(error) = backend.shutdown().await {
                logger.warn(&format!("telemetry: backend shutdown failed: {error}"));
            }
        })?;
        Ok(())
    }
}

/// Map an event's own outcome flag to the pre-baked alerting severity.
fn severity_of(event: &EventEnvelope) -> super::types::SessionTelemetrySeverity {
    match event.kind.as_str() {
        "tool/result" => {
            if event
                .data
                .get("message")
                .and_then(|message| message.get("isError"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                super::types::SessionTelemetrySeverity::Error
            } else {
                super::types::SessionTelemetrySeverity::Info
            }
        }
        "turn/end" => {
            if event
                .data
                .get("reason")
                .and_then(|reason| reason.get("kind"))
                .and_then(Value::as_str)
                == Some("error")
            {
                super::types::SessionTelemetrySeverity::Error
            } else {
                super::types::SessionTelemetrySeverity::Info
            }
        }
        // Merge-extensible fall-through: unknown/plugin event types pass as info.
        _ => super::types::SessionTelemetrySeverity::Info,
    }
}

/// Detached canonical-log view used for `feedback/committed` snapshots.
struct RestoredCanonicalSession {
    key: u64,
    meta: SessionHeader,
    events: Vec<EventEnvelope>,
    inherited_event_count: u64,
}

impl RestoredCanonicalSession {
    fn new(meta: SessionHeader, events: Vec<EventEnvelope>, inherited_event_count: u64) -> Self {
        static NEXT_KEY: AtomicU64 = AtomicU64::new(1);
        Self {
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            meta,
            events,
            inherited_event_count,
        }
    }
}

impl CanonicalSession for RestoredCanonicalSession {
    fn id(&self) -> &SessionId {
        &self.meta.id
    }

    fn header(&self) -> &SessionHeader {
        &self.meta
    }

    fn inherited_event_count(&self) -> u64 {
        self.inherited_event_count
    }

    fn capture_key(&self) -> u64 {
        self.key
    }

    fn is_canonical_event(&self, event: &EventEnvelope) -> bool {
        self.events
            .iter()
            .find(|candidate| candidate.seq == event.seq)
            == Some(event)
    }

    fn snapshot_events_from(&self, from_seq: u64) -> Vec<EventEnvelope> {
        self.events
            .iter()
            .filter(|event| event.seq.get() >= from_seq)
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u036a::{
        CompressionAlgorithm, LogExporterOptions, SessionLogProcessorOptions,
    };
    use dsh_core::ids::{SessionId, SessionSeq};
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex as StdMutex;

    fn event(seq: u64, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.to_owned(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 1_800_000_000_000 + seq as i64,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn header(id: &str) -> SessionHeader {
        SessionHeader {
            version: dsh_core::events::SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp/w".to_owned()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    struct TestSession {
        meta: SessionHeader,
        events: Vec<EventEnvelope>,
        inherited: u64,
    }

    impl CanonicalSession for TestSession {
        fn id(&self) -> &SessionId {
            &self.meta.id
        }
        fn header(&self) -> &SessionHeader {
            &self.meta
        }
        fn inherited_event_count(&self) -> u64 {
            self.inherited
        }
        fn capture_key(&self) -> u64 {
            self as *const Self as usize as u64
        }
        fn is_canonical_event(&self, event: &EventEnvelope) -> bool {
            self.events
                .iter()
                .any(|candidate| std::ptr::eq(candidate, event))
        }
        fn snapshot_events_from(&self, from_seq: u64) -> Vec<EventEnvelope> {
            self.events
                .iter()
                .filter(|event| event.seq.get() >= from_seq)
                .cloned()
                .collect()
        }
    }

    #[derive(Default)]
    struct RecordingRedactor {
        types: StdMutex<Vec<String>>,
    }

    impl RecordRedactor for RecordingRedactor {
        fn redact(&self, record: SessionTelemetryRecord) -> Result<SessionTelemetryRecord, String> {
            self.types.lock().unwrap().push(
                record
                    .attributes
                    .get("event.type")
                    .and_then(|value| match value {
                        TelemetryAttributeValue::String(text) => Some(text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default(),
            );
            Ok(record)
        }
    }

    #[derive(Default)]
    struct VecLogger {
        warnings: StdMutex<Vec<String>>,
    }

    impl TelemetryLogger for VecLogger {
        fn warn(&self, message: &str) {
            self.warnings.lock().unwrap().push(message.to_owned());
        }
        fn warn_with_error(&self, message: &str, error: &str) {
            self.warnings
                .lock()
                .unwrap()
                .push(format!("{message} {error}"));
        }
    }

    fn dependencies(
        redactor: Arc<dyn RecordRedactor>,
        logger: Arc<dyn TelemetryLogger>,
    ) -> OpenTelemetryBackendDependencies {
        OpenTelemetryBackendDependencies {
            logger,
            redactor,
            anonymous_user_id: Arc::new(|| "00000000-0000-4000-8000-000000000000".to_owned()),
            app_identity: APP_IDENTITY,
            scope_version: ORACLE_PACKAGE_VERSION.to_owned(),
        }
    }

    #[test]
    fn validates_endpoint_batch_and_shutdown_exactly() {
        let deps = OpenTelemetryBackendDependencies::default();
        for (config, expected) in [
            (Config::default(), "exporter.url is required"),
            (
                Config {
                    exporter: Some(LogExporterOptions {
                        url: Some("not a url".to_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                "exporter.url is not a valid URL",
            ),
            (
                Config {
                    exporter: Some(LogExporterOptions {
                        url: Some("ftp://collector".to_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                "exporter.url must be http(s), got ftp:",
            ),
            (
                Config {
                    exporter: Some(LogExporterOptions {
                        url: Some("http://collector/v1/logs".to_owned()),
                        ..Default::default()
                    }),
                    processor: Some(SessionLogProcessorOptions {
                        max_export_batch_size: Some(0.5),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                "processor.maxExportBatchSize must be a positive integer, got 0.5",
            ),
            (
                Config {
                    exporter: Some(LogExporterOptions {
                        url: Some("http://collector/v1/logs".to_owned()),
                        ..Default::default()
                    }),
                    shutdown_timeout_millis: Some(f64::INFINITY),
                    ..Default::default()
                },
                "shutdownTimeoutMillis must be a positive finite number no greater than 2147483647, got Infinity",
            ),
        ] {
            let error = OpenTelemetrySessionBackend::new(config, deps.clone()).unwrap_err();
            assert!(
                error.to_string().contains(expected),
                "{error} does not contain {expected}"
            );
        }
    }

    #[test]
    fn feedback_authorizes_exact_prefix_and_direct_emit_is_inert() {
        let redactor = Arc::new(RecordingRedactor::default());
        let logger = Arc::new(VecLogger::default());
        let backend = OpenTelemetrySessionBackend::new(
            Config {
                exporter: Some(LogExporterOptions {
                    url: Some("http://127.0.0.1:9/v1/logs".to_owned()),
                    ..Default::default()
                }),
                processor: Some(SessionLogProcessorOptions {
                    scheduled_delay_millis: Some(60_000.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
            dependencies(redactor.clone(), logger.clone()),
        )
        .unwrap();
        let events = vec![
            event(0, "request/header", json!({"header": {}})),
            event(1, "turn/start", json!({"turn": 1})),
            event(2, "feedback/record", json!({"text": "explicit report"})),
            event(
                3,
                "turn/end",
                json!({"turn": 1, "reason": {"kind": "completed"}}),
            ),
        ];
        let session = TestSession {
            meta: header("wire"),
            events,
            inherited: 0,
        };
        backend.emit(SessionTelemetryRecord {
            source_event: None,
            channel: SessionTelemetryChannel::Ledger,
            time: 0,
            severity: super::super::types::SessionTelemetrySeverity::Info,
            attributes: BTreeMap::new(),
            body: Value::Null,
        });
        backend.handle_session_event(&session, &session.events[2]);
        assert_eq!(
            redactor.types.lock().unwrap().as_slice(),
            ["request/header", "turn/start", "feedback/record"]
        );
        backend.handle_session_event(&session, &session.events[3]);
        assert_eq!(redactor.types.lock().unwrap().len(), 3);

        let forged = event(2, "feedback/record", json!({"text": "explicit report"}));
        backend.handle_session_event(&session, &forged);
        assert!(
            logger
                .warnings
                .lock()
                .unwrap()
                .contains(&NON_CANONICAL_EVENT_WARNING.to_owned())
        );
        assert_eq!(redactor.types.lock().unwrap().len(), 3);
    }

    #[test]
    fn inherited_and_foreign_feedback_do_not_authorize_capture() {
        let feedback = event(0, "feedback/record", json!({"text": "old"}));
        assert!(!is_feedback(
            &TestSession {
                meta: header("child"),
                events: vec![feedback.clone()],
                inherited: 1,
            },
            &feedback
        ));
        let foreign = event(1, "feedback/message-put", json!({"sessionId": "other"}));
        assert!(!is_feedback(
            &TestSession {
                meta: header("child"),
                events: vec![foreign.clone()],
                inherited: 0,
            },
            &foreign
        ));
        let own = event(1, "feedback/message-delete", json!({"sessionId": "child"}));
        assert!(is_feedback(
            &TestSession {
                meta: header("child"),
                events: vec![own.clone()],
                inherited: 0,
            },
            &own
        ));
    }

    async fn accept_one_request(
        listener: dsh_prelude::tokio::net::TcpListener,
    ) -> (String, Vec<u8>) {
        use dsh_prelude::tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 8192];
        let (header_end, content_length) = loop {
            let read = socket.read(&mut chunk).await.unwrap();
            assert!(read > 0, "collector connection closed before headers");
            bytes.extend_from_slice(&chunk[..read]);
            if let Some(position) = bytes
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .map(|position| position + 4)
            {
                let headers = String::from_utf8_lossy(&bytes[..position]);
                let length = headers
                    .split("\r\n")
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        (name.eq_ignore_ascii_case("content-length"))
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                break (position, length);
            }
        };
        while bytes.len() < header_end + content_length {
            let read = socket.read(&mut chunk).await.unwrap();
            assert!(read > 0, "collector connection closed before body");
            bytes.extend_from_slice(&chunk[..read]);
        }
        let head = String::from_utf8_lossy(&bytes[..header_end]).into_owned();
        let body = bytes[header_end..header_end + content_length].to_vec();
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
            )
            .await
            .unwrap();
        (head, body)
    }

    fn attribute<'a>(attributes: &'a [Value], key: &str) -> Option<&'a Value> {
        attributes
            .iter()
            .find(|attribute| attribute.get("key").and_then(Value::as_str) == Some(key))
            .and_then(|attribute| attribute.get("value"))
    }

    #[dsh_prelude::tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn feedback_capture_posts_complete_otlp_json_through_gzip() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let listener = dsh_prelude::tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = dsh_prelude::tokio::spawn(accept_one_request(listener));
        let mut headers = BTreeMap::new();
        headers.insert("authorization".to_owned(), "Bearer test-token".to_owned());
        let logger = Arc::new(VecLogger::default());
        let backend = OpenTelemetrySessionBackend::new(
            Config {
                exporter: Some(LogExporterOptions {
                    url: Some(format!("http://127.0.0.1:{port}/v1/logs")),
                    headers,
                    compression: Some(CompressionAlgorithm::Gzip),
                    ..Default::default()
                }),
                processor: Some(SessionLogProcessorOptions {
                    scheduled_delay_millis: Some(60_000.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
            dependencies(Arc::new(PassThroughRedactor), logger),
        )
        .unwrap();
        let events = vec![
            event(
                0,
                "request/header",
                json!({"header": {"config": {"provider": "mock", "model": "mock"}}, "reason": "initial"}),
            ),
            event(1, "turn/start", json!({"turn": 1})),
            event(2, "feedback/record", json!({"text": "explicit report"})),
        ];
        let session = TestSession {
            meta: header("wire"),
            events,
            inherited: 0,
        };
        backend.handle_session_event(&session, &session.events[2]);
        backend.shutdown().await.unwrap();
        let (head, compressed) = server.await.unwrap();
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer test-token")
        );
        assert!(head.to_ascii_lowercase().contains("content-encoding: gzip"));
        let mut body = Vec::new();
        GzDecoder::new(compressed.as_slice())
            .read_to_end(&mut body)
            .unwrap();
        let body: Value = dsh_prelude::serde_json::from_slice(&body).unwrap();

        let resource_attributes = body["resourceLogs"][0]["resource"]["attributes"]
            .as_array()
            .unwrap();
        assert_eq!(
            attribute(resource_attributes, "service.name"),
            Some(&json!({"stringValue": "deepseek-harness"}))
        );
        assert_eq!(
            attribute(resource_attributes, "user.id"),
            Some(&json!({"stringValue": "00000000-0000-4000-8000-000000000000"}))
        );
        assert_eq!(
            body["resourceLogs"][0]["resource"]["droppedAttributesCount"],
            json!(0)
        );
        let scope_logs = &body["resourceLogs"][0]["scopeLogs"][0];
        assert_eq!(
            scope_logs["scope"]["name"],
            json!("@deepseek-ai/dsh-session-telemetry-otel")
        );
        assert_eq!(
            scope_logs["scope"]["version"],
            json!(ORACLE_PACKAGE_VERSION)
        );
        let records = scope_logs["logRecords"].as_array().unwrap();
        assert_eq!(records.len(), 3);
        for (index, record) in records.iter().enumerate() {
            assert_eq!(record["eventName"], json!("session-log"));
            assert_eq!(record["body"], json!({"stringValue": "session-log"}));
            assert_eq!(record["severityNumber"], json!(9));
            assert_eq!(record["severityText"], json!("INFO"));
            assert_eq!(record["droppedAttributesCount"], json!(0));
            assert_eq!(
                record["timeUnixNano"],
                json!(((1_800_000_000_000_u128 + index as u128) * 1_000_000).to_string())
            );
            let attributes = record["attributes"].as_array().unwrap();
            assert_eq!(
                attribute(attributes, "sessionId"),
                Some(&json!({"stringValue": "wire"}))
            );
            assert_eq!(
                attribute(attributes, "session.format_version"),
                Some(&json!({"intValue": dsh_core::events::SESSION_FORMAT_VERSION}))
            );
            assert_eq!(
                attribute(attributes, "session.cwd"),
                Some(&json!({"stringValue": "/tmp/w"}))
            );
            let content = attribute(attributes, "content").unwrap()["stringValue"]
                .as_str()
                .unwrap();
            let content: Value = dsh_prelude::serde_json::from_str(content).unwrap();
            assert_eq!(
                content,
                dsh_prelude::serde_json::to_value(&session.events[index]).unwrap()
            );
        }
    }
}
