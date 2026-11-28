//! Desktop-only analytics RPC service and live collection policy.

use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_prelude::{
    futures::{
        FutureExt,
        future::{BoxFuture, join},
        stream::{self, Stream},
    },
    serde::{Deserialize, Deserializer},
    tokio::sync::{OnceCell, watch},
    tracing,
};

use super::{
    AbortController, AbortSignal, EnvironmentAttributes, Event, Identity, ProductEvent,
    QueryOptions, SessionId, Telemetry, TriggerType, collect_environment,
};

pub const DEFAULT_ENVIRONMENT_QUERY_TIMEOUT_MILLIS: u64 = 5000;
pub const DEFAULT_ENVIRONMENT_QUERY_MAX_OUTPUT_BYTES: usize = 16384;
pub const MAX_CONFIG_INTEGER: u64 = 2_147_483_647;
pub const HOST_INJECT: [&str; 2] = ["deepseekAccount", "productTelemetry"];

/// Hidden settings presentation registered by the Host plugin. `auto` is deliberately false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsPresentation {
    pub auto: bool,
}

pub const SETTINGS_PRESENTATION: SettingsPresentation = SettingsPresentation { auto: false };

/// Application-owned collection policy; no user settings surface.
#[derive(Clone)]
pub struct Config {
    enabled: watch::Sender<bool>,
    /// Running Desktop release, absent when unavailable.
    pub app_version: Option<String>,
    /// Maximum execution time per static environment query, in milliseconds.
    pub environment_query_timeout_millis: u64,
    /// Maximum captured bytes per environment query output stream.
    pub environment_query_max_output_bytes: usize,
}

impl fmt::Debug for Config {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Config")
            .field("enabled", &self.enabled())
            .field("app_version", &self.app_version)
            .field(
                "environment_query_timeout_millis",
                &self.environment_query_timeout_millis,
            )
            .field(
                "environment_query_max_output_bytes",
                &self.environment_query_max_output_bytes,
            )
            .finish()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::new(true, None, 5000, 16384).expect("default analytics config is valid")
    }
}

impl Config {
    /// Construct the service configuration with the same integer bounds as the Host schema.
    pub fn new(
        enabled: bool,
        app_version: Option<String>,
        environment_query_timeout_millis: u64,
        environment_query_max_output_bytes: usize,
    ) -> Result<Self, ConfigError> {
        validate_config_integer(
            "environmentQueryTimeoutMillis",
            environment_query_timeout_millis,
        )?;
        validate_config_integer(
            "environmentQueryMaxOutputBytes",
            environment_query_max_output_bytes as u64,
        )?;
        let (sender, _) = watch::channel(enabled);
        Ok(Self {
            enabled: sender,
            app_version,
            environment_query_timeout_millis,
            environment_query_max_output_bytes,
        })
    }

    pub fn enabled(&self) -> bool {
        *self.enabled.borrow()
    }

    /// Commit a live configuration edit. Subscribers are notified even when the value is unchanged,
    /// matching the volatile-update notification behavior of the TypeScript service.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.send_replace(enabled);
    }

    pub fn subscribe_enabled(&self) -> watch::Receiver<bool> {
        self.enabled.subscribe()
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
        struct Wire {
            #[serde(default = "default_enabled")]
            enabled: bool,
            app_version: Option<String>,
            #[serde(default = "default_timeout_millis", deserialize_with = "integer_u64")]
            environment_query_timeout_millis: u64,
            #[serde(
                default = "default_max_output_bytes",
                deserialize_with = "integer_usize"
            )]
            environment_query_max_output_bytes: usize,
        }

        fn integer_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
        where
            D: Deserializer<'de>,
        {
            let number = dsh_prelude::serde_json::Number::deserialize(deserializer)?;
            if let Some(value) = number.as_u64() {
                return Ok(value);
            }
            if let Some(value) = number.as_f64()
                && value.fract() == 0.0
                && value >= 0.0
                && value <= u64::MAX as f64
            {
                return Ok(value as u64);
            }
            Err(dsh_prelude::serde::de::Error::custom("expected an integer"))
        }

        fn integer_usize<'de, D>(deserializer: D) -> Result<usize, D::Error>
        where
            D: Deserializer<'de>,
        {
            let value = integer_u64(deserializer)?;
            usize::try_from(value).map_err(|_| {
                dsh_prelude::serde::de::Error::custom("integer does not fit this platform")
            })
        }

        fn default_enabled() -> bool {
            true
        }
        fn default_timeout_millis() -> u64 {
            DEFAULT_ENVIRONMENT_QUERY_TIMEOUT_MILLIS
        }
        fn default_max_output_bytes() -> usize {
            DEFAULT_ENVIRONMENT_QUERY_MAX_OUTPUT_BYTES
        }

        let wire = Wire::deserialize(deserializer)?;
        Self::new(
            wire.enabled,
            wire.app_version,
            wire.environment_query_timeout_millis,
            wire.environment_query_max_output_bytes,
        )
        .map_err(dsh_prelude::serde::de::Error::custom)
    }
}

fn validate_config_integer(name: &'static str, value: u64) -> Result<(), ConfigError> {
    if (1..=MAX_CONFIG_INTEGER).contains(&value) {
        Ok(())
    } else {
        Err(ConfigError { name, value })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    name: &'static str,
    value: u64,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} must be an integer from 1 through {} (got {})",
            self.name, MAX_CONFIG_INTEGER, self.value
        )
    }
}

impl std::error::Error for ConfigError {}

/// Fresh device identity supplied by the account integration for every accepted event.
pub type IdentityLookup =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Option<Identity>, String>> + Send + Sync>;

/// Synchronous telemetry sink. Returning an error is equivalent to the TypeScript exporter throwing.
pub type TelemetrySink = Arc<dyn Fn(Telemetry) -> Result<(), String> + Send + Sync>;

/// Adapt a typed asynchronous account lookup into the service boundary.
pub fn identity_lookup<F, Fut, E>(lookup: F) -> IdentityLookup
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Option<Identity>, E>> + Send + 'static,
    E: fmt::Display + 'static,
{
    Arc::new(move || {
        let future = lookup();
        Box::pin(async move { future.await.map_err(|error| error.to_string()) })
    })
}

/// Adapt a typed exporter into the service boundary.
pub fn telemetry_sink<F, E>(emit: F) -> TelemetrySink
where
    F: Fn(Telemetry) -> Result<(), E> + Send + Sync + 'static,
    E: fmt::Display + 'static,
{
    Arc::new(move |event| emit(event).map_err(|error| error.to_string()))
}

#[derive(Clone)]
struct EnvironmentCache {
    cell: Arc<OnceCell<EnvironmentAttributes>>,
    started: Arc<AtomicBool>,
    done: watch::Sender<bool>,
}

impl EnvironmentCache {
    fn new() -> Self {
        let (done, _) = watch::channel(false);
        Self {
            cell: Arc::new(OnceCell::new()),
            started: Arc::new(AtomicBool::new(false)),
            done,
        }
    }

    fn start(&self, options: QueryOptions) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let cell = Arc::clone(&self.cell);
        let done = self.done.clone();
        dsh_prelude::tokio::spawn(async move {
            let environment = collect_environment(options).await;
            let _ = cell.set(environment);
            done.send_replace(true);
        });
    }

    fn started(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }

    async fn wait(&self) -> EnvironmentAttributes {
        loop {
            let mut done = self.done.subscribe();
            if let Some(environment) = self.cell.get() {
                return environment.clone();
            }
            if done.changed().await.is_err() {
                // The sender is owned by this cache, so closure is impossible in normal operation.
                // Yield rather than spinning forever if the cache itself was corrupted by a panic.
                dsh_prelude::tokio::task::yield_now().await;
            }
        }
    }
}

/// Authenticated event intake; disabled instances do not inspect identity or accept new events.
pub struct ProductAnalytics {
    config: Config,
    active: AtomicBool,
    active_sender: watch::Sender<bool>,
    environment_lifetime: AbortController,
    environment: EnvironmentCache,
    identity: IdentityLookup,
    telemetry: TelemetrySink,
}

impl ProductAnalytics {
    pub fn new(config: Config, identity: IdentityLookup, telemetry: TelemetrySink) -> Self {
        let (active_sender, _) = watch::channel(true);
        Self {
            config,
            active: AtomicBool::new(true),
            active_sender,
            environment_lifetime: AbortController::new(),
            environment: EnvironmentCache::new(),
            identity,
            telemetry,
        }
    }

    /// Read the collection policy.
    pub fn enabled(&self) -> bool {
        self.active.load(Ordering::SeqCst) && self.config.enabled()
    }

    /// Stream the effective policy initially and after live configuration edits.
    pub fn watch_policy(&self, signal: AbortSignal) -> impl Stream<Item = bool> + Send + 'static {
        let enabled = self.config.subscribe_enabled();
        let active = self.active_sender.subscribe();
        stream::unfold(
            (enabled, active, signal, true),
            |(mut enabled, mut active, signal, first)| async move {
                if first {
                    if signal.is_aborted() || !*active.borrow() {
                        return None;
                    }
                    let value = *enabled.borrow();
                    return Some((value, (enabled, active, signal, false)));
                }
                enum Changed {
                    Enabled,
                    Active,
                    Cancelled,
                }
                let changed = dsh_prelude::tokio::select! {
                    result = enabled.changed() => result.ok().map(|()| Changed::Enabled),
                    result = active.changed() => result.ok().map(|()| Changed::Active),
                    () = signal.cancelled() => Some(Changed::Cancelled),
                };
                match changed {
                    Some(Changed::Enabled) if *active.borrow() && !signal.is_aborted() => {
                        let value = *enabled.borrow_and_update();
                        Some((value, (enabled, active, signal, false)))
                    }
                    _ => None,
                }
            },
        )
    }

    /// Submit selected Desktop fields with cached static environment and fresh identity.
    ///
    /// Returns whether the record reached the telemetry sink. Exporter failure is logged and
    /// swallowed, exactly as the TypeScript `report` Promise resolves without propagating it.
    pub async fn report(&self, event: ProductEvent) -> bool {
        if !self.enabled() {
            return false;
        }
        self.environment.start(QueryOptions {
            timeout_millis: self.config.environment_query_timeout_millis,
            max_output_bytes: self.config.environment_query_max_output_bytes,
            signal: self.environment_lifetime.signal(),
        });
        let environment = self.environment.wait();
        let identity = match catch_unwind(AssertUnwindSafe(|| (self.identity)())) {
            Ok(identity) => identity,
            Err(_) => {
                tracing::warn!("Product analytics submission failed: identity lookup panicked");
                return false;
            }
        };
        let identity = AssertUnwindSafe(identity).catch_unwind();
        let (environment, identity) = join(environment, identity).await;
        if !self.enabled() {
            return false;
        }
        let identity = identity
            .ok()
            .and_then(|identity| identity.ok().flatten())
            .unwrap_or_default();
        let telemetry = match event.telemetry_with_attributes(
            &environment,
            &identity,
            self.config.app_version.as_deref(),
        ) {
            Ok(telemetry) => telemetry,
            Err(error) => {
                tracing::warn!("Product analytics submission failed: {error}");
                return false;
            }
        };
        let emit = catch_unwind(AssertUnwindSafe(|| (self.telemetry)(telemetry)));
        match emit {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!("Product analytics submission failed: {error}");
                false
            }
            Err(_) => {
                tracing::warn!("Product analytics submission failed: telemetry sink panicked");
                false
            }
        }
    }

    /// The automatic session listener's projection of `compaction/start`.
    pub fn compaction_event(session_id: SessionId, turn: Option<u64>) -> ProductEvent {
        ProductEvent {
            event: Event::ContextCompression {
                session_id,
                trigger_type: if turn.is_some() {
                    TriggerType::Auto
                } else {
                    TriggerType::Manual
                },
            },
            timestamp: now_millis(),
        }
    }

    /// Report a compaction lifecycle event. The session-bus integration owns spawning this future.
    pub async fn compaction_started(&self, session_id: SessionId, turn: Option<u64>) -> bool {
        self.report(Self::compaction_event(session_id, turn)).await
    }

    /// Disable future intake, abort in-flight environment commands, and await their close.
    pub async fn dispose(&self) {
        if self.active.swap(false, Ordering::SeqCst) {
            self.active_sender.send_replace(false);
        }
        self.environment_lifetime.abort();
        if self.environment.started() {
            let _ = self.environment.wait().await;
        }
    }
}

/// Milliseconds since the Unix epoch, the numeric representation of JavaScript `Date.now()`.
pub fn now_millis() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64 as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::StreamExt;
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex;

    fn run<F: Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn service(
        enabled: bool,
    ) -> (
        ProductAnalytics,
        Arc<Mutex<Vec<dsh_prelude::serde_json::Value>>>,
    ) {
        let records = Arc::new(Mutex::new(Vec::new()));
        let sink_records = Arc::clone(&records);
        let analytics = ProductAnalytics::new(
            Config::new(enabled, Some("test-version".into()), 5000, 16384).unwrap(),
            identity_lookup(|| async {
                Ok::<_, String>(Some(Identity {
                    device_id: Some("login-device".into()),
                    user_id: Some("user-1".into()),
                }))
            }),
            telemetry_sink(move |event| {
                sink_records
                    .lock()
                    .unwrap()
                    .push(dsh_prelude::serde_json::to_value(event).unwrap());
                Ok::<_, String>(())
            }),
        );
        (analytics, records)
    }

    #[test]
    fn config_deserializes_camel_case_with_schema_defaults_and_bounds() {
        let config: Config = dsh_prelude::serde_json::from_value(json!({
            "appVersion": "desktop-version"
        }))
        .unwrap();
        assert!(config.enabled());
        assert_eq!(config.app_version.as_deref(), Some("desktop-version"));
        assert_eq!(config.environment_query_timeout_millis, 5000);
        assert_eq!(config.environment_query_max_output_bytes, 16384);
        assert!(
            dsh_prelude::serde_json::from_value::<Config>(json!({
                "environmentQueryTimeoutMillis": 0
            }))
            .is_err()
        );
        assert!(
            dsh_prelude::serde_json::from_value::<Config>(json!({
                "environmentQueryMaxOutputBytes": 2_147_483_648i64
            }))
            .is_err()
        );
    }

    #[test]
    fn disabled_collection_does_not_inspect_identity_or_emit() {
        run(async {
            let (analytics, records) = service(false);
            assert!(
                !analytics
                    .report(ProductEvent {
                        event: Event::DesktopAppLaunch {},
                        timestamp: 100.0,
                    })
                    .await
            );
            assert!(records.lock().unwrap().is_empty());
            analytics.dispose().await;
        });
    }

    #[test]
    fn enabled_report_adds_environment_identity_and_version() {
        run(async {
            let (analytics, records) = service(true);
            assert!(
                analytics
                    .report(ProductEvent {
                        event: Event::AuthPageClick {
                            button_name: super::super::AuthButton::SignIn,
                        },
                        timestamp: 100.0,
                    })
                    .await
            );
            let records = records.lock().unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0]["eventName"], json!("auth_page_click"));
            assert_eq!(records[0]["body"], json!("auth_page_click"));
            assert_eq!(records[0]["timestamp"], json!(100));
            assert_eq!(records[0]["attributes"]["device_id"], json!("login-device"));
            assert_eq!(records[0]["attributes"]["user_id"], json!("user-1"));
            assert_eq!(
                records[0]["attributes"]["app_version"],
                json!("test-version")
            );
            assert!(records[0]["attributes"].get("os_name").is_some());
            analytics.dispose().await;
        });
    }

    #[test]
    fn policy_stream_yields_initial_and_live_values_then_closes_on_abort() {
        run(async {
            let (analytics, _) = service(true);
            let controller = AbortController::new();
            let mut stream = Box::pin(analytics.watch_policy(controller.signal()));
            assert_eq!(stream.next().await, Some(true));
            analytics.config.set_enabled(false);
            assert_eq!(stream.next().await, Some(false));
            controller.abort();
            assert_eq!(stream.next().await, None);
            analytics.dispose().await;
        });
    }

    #[test]
    fn disposal_rejects_intake_after_metadata_and_wakes_policy_readers() {
        run(async {
            let (analytics, records) = service(true);
            let controller = AbortController::new();
            let mut stream = Box::pin(analytics.watch_policy(controller.signal()));
            assert_eq!(stream.next().await, Some(true));
            analytics.dispose().await;
            assert_eq!(stream.next().await, None);
            assert!(
                !analytics
                    .report(ProductEvent {
                        event: Event::AuthPageView {},
                        timestamp: 1.0,
                    })
                    .await
            );
            assert!(records.lock().unwrap().is_empty());
        });
    }
}
