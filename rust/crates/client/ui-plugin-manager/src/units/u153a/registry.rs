//! Host registry-response comparison for the Plugins installation dialog.

use std::{
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};

use dsh_prelude::{
    futures::{
        FutureExt,
        future::{BoxFuture, Shared},
        stream::{FuturesUnordered, StreamExt},
    },
    serde::Deserialize,
    tokio::{
        self,
        sync::watch,
        time::{self, Instant},
    },
};
use dsh_ui_prelude::gpui::http_client::{AsyncBody, HttpClient};

pub const REGISTRY_SERVICE: &str = "pluginRegistryProbe";
pub const REGISTRY_METHOD: &str = "fastest";
pub const OFFICIAL_REGISTRY: &str = "https://registry.npmjs.org/";
pub const NPMMIRROR_REGISTRY: &str = "https://registry.npmmirror.com/";
const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
const ENDPOINTS: [(&str, &str); 2] = [
    (OFFICIAL_REGISTRY, "https://registry.npmjs.org/-/ping"),
    (NPMMIRROR_REGISTRY, "https://registry.npmmirror.com/-/ping"),
];

/// Host configuration names and defaults match the legacy service.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct RegistryProbeConfig {
    pub registry_probe_enabled: bool,
    pub registry_probe_timeout_ms: u64,
    pub registry_probe_cache_ttl_ms: u64,
}

impl Default for RegistryProbeConfig {
    fn default() -> Self {
        Self {
            registry_probe_enabled: true,
            registry_probe_timeout_ms: 1500,
            registry_probe_cache_ttl_ms: 300_000,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryProbeError {
    InvalidTimeout,
    Disposed,
}

impl fmt::Display for RegistryProbeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "registryProbeTimeoutMs must be between 1 and 2147483647",
            Self::Disposed => "pluginRegistryProbe has been disposed",
        })
    }
}

impl std::error::Error for RegistryProbeError {}

type Winner = Option<&'static str>;
type Flight = Shared<BoxFuture<'static, Winner>>;

#[derive(Default)]
struct State {
    pending: Option<Flight>,
    cache: Option<(Instant, Winner)>,
    disposed: bool,
}

/// One process-local registry comparison service. Supply the Host's configured HTTP client.
pub struct RegistryProbe {
    config: RegistryProbeConfig,
    client: Arc<dyn HttpClient>,
    state: Arc<Mutex<State>>,
    stop: watch::Sender<bool>,
}

impl RegistryProbe {
    pub fn new(
        config: RegistryProbeConfig,
        client: Arc<dyn HttpClient>,
    ) -> Result<Self, RegistryProbeError> {
        if !(1..=MAX_TIMER_DELAY_MS).contains(&config.registry_probe_timeout_ms) {
            return Err(RegistryProbeError::InvalidTimeout);
        }
        Ok(Self {
            config,
            client,
            state: Arc::default(),
            stop: watch::Sender::new(false),
        })
    }

    /// Race the two HTTPS responses. Concurrent readers share a flight, and null is cached too.
    pub async fn fastest(&self) -> Result<Winner, RegistryProbeError> {
        let pending = {
            let mut state = self.state.lock().expect("registry probe state");
            if state.disposed {
                return Err(RegistryProbeError::Disposed);
            }
            if !self.config.registry_probe_enabled {
                return Ok(None);
            }
            let ttl = Duration::from_millis(self.config.registry_probe_cache_ttl_ms);
            if let Some((settled, winner)) = state.cache
                && settled.elapsed() < ttl
            {
                return Ok(winner);
            }
            state.pending.get_or_insert_with(|| {
                let mut stop = self.stop.subscribe();
                    let state = Arc::downgrade(&self.state);
                let client = self.client.clone();
                let timeout = Duration::from_millis(self.config.registry_probe_timeout_ms);
                let flight = async move {
                    let winner = tokio::select! {
                        biased;
                        _ = stop.wait_for(|stopped| *stopped) => None,
                        result = time::timeout(timeout, first_success(client)) => result.unwrap_or(None),
                    };
                        if let Some(state) = state.upgrade() {
                            let mut state = state.lock().expect("registry probe state");
                            if !state.disposed {
                                state.cache = Some((Instant::now(), winner));
                            }
                            state.pending = None;
                        }
                    winner
                }.boxed().shared();
                // Keep the shared comparison alive when the initiating RPC disconnects.
                tokio::spawn(flight.clone());
                flight
            }).clone()
        };
        Ok(pending.await)
    }

    /// Stop new reads, cancel the active comparison and await its cleanup.
    pub async fn dispose(&self) {
        let pending = self.cancel();
        if let Some(pending) = pending {
            pending.await;
        }
    }

    fn cancel(&self) -> Option<Flight> {
        let mut state = self.state.lock().expect("registry probe state");
        state.disposed = true;
        self.stop.send_replace(true);
        state.pending.clone()
    }
}

impl Drop for RegistryProbe {
    fn drop(&mut self) {
        self.cancel();
    }
}

async fn first_success(client: Arc<dyn HttpClient>) -> Winner {
    let mut requests: FuturesUnordered<_> = ENDPOINTS
        .into_iter()
        .map(|(registry, endpoint)| {
            let response = client.get(endpoint, AsyncBody::default(), false);
            async move {
                // GPUI's native HTTP body owns the response stream. Dropping it releases the body
                // without downloading it. Returning drops the pending losing HTTP future as well.
                response
                    .await
                    .ok()
                    .filter(|response| response.status().is_success())
                    .map(|_| registry)
            }
        })
        .collect();
    while let Some(answer) = requests.next().await {
        if answer.is_some() {
            return answer;
        }
    }
    None
}
