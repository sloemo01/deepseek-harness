//! Connection generation readiness, cancellation, and continuous recovery.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::trust::ConnectionRecoveryConfig;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionHostInfo {
    /// Host account home used only to abbreviate displayed filesystem paths.
    pub home: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    Connected,
    Disconnected,
    Connecting,
}

#[derive(Clone, Debug)]
pub struct ConnectionGeneration {
    pub id: u64,
    pub host: ConnectionHostInfo,
}

#[derive(Default)]
pub struct ConnectionSinks {
    pub on_connected: Option<Box<dyn Fn(ConnectionHostInfo) + Send + Sync>>,
    pub on_state_change: Option<Box<dyn Fn(ConnectionState) + Send + Sync>>,
    pub on_reconnect_requested: Option<Box<dyn Fn() + Send + Sync>>,
}

/// Opens the registered generation source, reconnecting with bounded exponential backoff.
pub struct ConnectionController {
    generation: AtomicU64,
    attempt: AtomicU64,
    running: AtomicBool,
    network_available: AtomicBool,
    immediate_retry: AtomicBool,
    wake: Notify,
    last_state: Mutex<Option<ConnectionState>>,
    config: ConnectionRecoveryConfig,
    sinks: Arc<ConnectionSinks>,
}

impl ConnectionController {
    pub fn new(
        config: ConnectionRecoveryConfig,
        sinks: Arc<ConnectionSinks>,
    ) -> Result<Arc<Self>, String> {
        Ok(Arc::new(Self {
            generation: AtomicU64::new(0),
            attempt: AtomicU64::new(0),
            running: AtomicBool::new(false),
            network_available: AtomicBool::new(true),
            immediate_retry: AtomicBool::new(false),
            wake: Notify::new(),
            last_state: Mutex::new(None),
            config: config.validate()?,
            sinks,
        }))
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.wake.notify_waiters();
    }
    pub fn reconnect(&self) {
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        self.attempt.store(0, Ordering::SeqCst);
        self.immediate_retry.store(true, Ordering::SeqCst);
        self.emit_state(ConnectionState::Connecting);
        self.wake.notify_waiters();
    }
    pub fn set_network_available(&self, available: bool) {
        if self.network_available.swap(available, Ordering::SeqCst) == available {
            return;
        }
        self.attempt.store(0, Ordering::SeqCst);
        self.immediate_retry.store(false, Ordering::SeqCst);
        self.emit_state(if available {
            ConnectionState::Connecting
        } else {
            ConnectionState::Disconnected
        });
        self.wake.notify_waiters();
    }

    /// Run one externally supplied generation attempt. The future must attach its
    /// incremental listeners before returning `Ok(host)` and is cancelled by the caller.
    pub async fn run_generation<F>(
        &self,
        attempt: impl FnOnce() -> F,
    ) -> Result<ConnectionGeneration, String>
    where
        F: std::future::Future<Output = Result<ConnectionHostInfo, String>>,
    {
        self.running.store(true, Ordering::SeqCst);
        self.emit_state(ConnectionState::Connecting);
        let timeout = Duration::from_millis(self.config.generation_ready_timeout_ms);
        let warn = Duration::from_millis(self.config.generation_ready_warn_ms);
        let warning = tokio::spawn(async move {
            tokio::time::sleep(warn).await;
            dsh_ui_prelude::tracing::warn!(
                "[connection] generation is still not ready after {}ms",
                warn.as_millis()
            );
        });
        let host = match tokio::time::timeout(timeout, attempt()).await {
            Ok(result) => result?,
            Err(_) => {
                warning.abort();
                return Err(format!(
                    "connection generation was not ready within {}ms",
                    self.config.generation_ready_timeout_ms
                ));
            }
        };
        warning.abort();
        if host.home.is_empty() {
            return Err("connection generation host home must not be empty".into());
        }
        self.attempt.store(0, Ordering::SeqCst);
        let id = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.emit_state(ConnectionState::Connected);
        if let Some(sink) = &self.sinks.on_connected {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(host.clone())));
            if result.is_err() {
                dsh_ui_prelude::tracing::error!("[connection] connection sink threw");
            }
        }
        Ok(ConnectionGeneration { id, host })
    }

    /// Calculate a randomized 50–100% capped retry delay for one failed attempt.
    pub fn backoff_delay(&self, attempt: u32, random_unit_interval: f64) -> Duration {
        let cap = self.config.backoff_cap(attempt) as f64;
        Duration::from_millis(
            (cap / 2.0 + random_unit_interval.clamp(0.0, 1.0) * (cap / 2.0)) as u64,
        )
    }

    pub fn next_retry(&self) -> u32 {
        let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) as u32 + 1;
        self.emit_state(ConnectionState::Connecting);
        if let Some(sink) = &self.sinks.on_reconnect_requested {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink()));
        }
        attempt
    }

    pub async fn wait_retry_interrupted(&self) {
        self.wake.notified().await;
    }

    fn emit_state(&self, state: ConnectionState) {
        {
            let mut last = self.last_state.lock().expect("connection state poisoned");
            if *last == Some(state) {
                return;
            }
            *last = Some(state);
        }
        if let Some(sink) = &self.sinks.on_state_change {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(state)));
            if result.is_err() {
                dsh_ui_prelude::tracing::error!("[connection] connection sink threw");
            }
        }
    }
}
