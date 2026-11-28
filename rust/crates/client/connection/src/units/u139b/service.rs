//! Context-owned Connection service composition and observable lifecycle state.

use std::collections::BTreeMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::units::u139a::{
    ConnectionHostInfo, ConnectionRecoveryConfig, ConnectionState, is_loopback_hostname,
};

use super::connection::{
    ConnectionController, ConnectionGeneration, ConnectionGenerationSource, ConnectionSinks,
};
use super::rpc::{
    ClientConnectionRpc, ReqwestRpcFetch, RpcFetch, RpcStreamOpen, create_web_connection_rpc,
};
use super::socket::{ConnectionWebSocket, ConnectionWebSocketFactory, open_connection_web_socket};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionInteractions {
    Answer,
    #[default]
    None,
}

/// Partial recovery input preserving JavaScript's omitted-field distinction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConnectionRecoveryInput {
    pub backoff_base_ms: Option<u64>,
    pub backoff_factor: Option<f64>,
    pub backoff_max_ms: Option<u64>,
    pub generation_ready_warn_ms: Option<u64>,
    pub generation_ready_timeout_ms: Option<u64>,
}

impl ConnectionRecoveryInput {
    pub fn complete(config: ConnectionRecoveryConfig) -> Self {
        Self {
            backoff_base_ms: Some(config.backoff_base_ms),
            backoff_factor: Some(config.backoff_factor),
            backoff_max_ms: Some(config.backoff_max_ms),
            generation_ready_warn_ms: Some(config.generation_ready_warn_ms),
            generation_ready_timeout_ms: Some(config.generation_ready_timeout_ms),
        }
    }

    fn apply_to(self, mut base: ConnectionRecoveryConfig) -> ConnectionRecoveryConfig {
        if let Some(value) = self.backoff_base_ms {
            base.backoff_base_ms = value;
        }
        if let Some(value) = self.backoff_factor {
            base.backoff_factor = value;
        }
        if let Some(value) = self.backoff_max_ms {
            base.backoff_max_ms = value;
        }
        if let Some(value) = self.generation_ready_warn_ms {
            base.generation_ready_warn_ms = value;
        }
        if let Some(value) = self.generation_ready_timeout_ms {
            base.generation_ready_timeout_ms = value;
        }
        base
    }
}

fn resolve_recovery(
    installation: Option<ConnectionRecoveryInput>,
    start: Option<ConnectionRecoveryInput>,
) -> Result<ConnectionRecoveryConfig, String> {
    let mut config = ConnectionRecoveryConfig::default();
    if let Some(input) = installation {
        config = input.apply_to(config);
    }
    if let Some(input) = start {
        config = input.apply_to(config);
    }
    if !config.backoff_factor.is_finite() {
        return Err("connection recovery backoffFactor must be finite".to_owned());
    }
    config.validate()
}

/// Physical carrier selected when the Connection service is installed.
#[derive(Default)]
pub struct ClientTransportHooks {
    /// Already decoded logical RPC carrier; replaces HTTP outright.
    pub rpc: Option<Arc<dyn ClientConnectionRpc>>,
    pub fetch: Option<Arc<dyn RpcFetch>>,
    pub open_stream: Option<Arc<dyn RpcStreamOpen>>,
    pub load_bundle: Option<Arc<dyn Fn(String) -> BoxFuture<Result<(), String>> + Send + Sync>>,
    pub resolve_asset: Option<Arc<dyn Fn(String) -> String + Send + Sync>>,
    pub owns_host: bool,
    pub create_web_socket: Option<ConnectionWebSocketFactory>,
    /// Host base URL for desktop/native sockets and the reqwest RPC carrier.
    pub stream_base_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionLocation {
    pub hostname: String,
}

/// Native facade for the browser `window.navigator.onLine` plus online/offline
/// events. Shells that can observe OS network state supply this explicitly;
/// absence means "no network watcher", exactly like a non-browser global.
pub trait BrowserNetworkTarget: Send + Sync {
    fn on_line(&self) -> Option<bool>;
    fn add_network_listener(&self, online: bool, listener: Arc<dyn Fn() + Send + Sync>) -> u64;
    fn remove_network_listener(&self, id: u64);
}

type StopNetworkWatch = Box<dyn FnOnce() + Send>;

fn watch_browser_network(
    controller: &Arc<ConnectionController>,
    browser: Option<Arc<dyn BrowserNetworkTarget>>,
) -> Option<StopNetworkWatch> {
    let initially_available = browser.as_ref().and_then(|browser| browser.on_line())?;
    let browser = browser?;
    let online_controller = controller.clone();
    let online = Arc::new(move || online_controller.set_network_available(true));
    let offline_controller = controller.clone();
    let offline = Arc::new(move || offline_controller.set_network_available(false));
    controller.set_network_available(initially_available);
    let online_id = browser.add_network_listener(true, online);
    let offline_id = browser.add_network_listener(false, offline);
    Some(Box::new(move || {
        browser.remove_network_listener(online_id);
        browser.remove_network_listener(offline_id);
    }))
}

#[derive(Default)]
pub struct ConnectionInstallOptions {
    pub interactions: Option<ConnectionInteractions>,
    pub transport: Option<ClientTransportHooks>,
    pub recovery: Option<ConnectionRecoveryInput>,
    pub location: Option<ConnectionLocation>,
    /// Explicit native replacement for the browser-global network event source.
    pub network: Option<Arc<dyn BrowserNetworkTarget>>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct Observable<T> {
    label: &'static str,
    value: Mutex<T>,
    listeners: Mutex<BTreeMap<u64, Listener>>,
    next_listener: AtomicU64,
}

impl<T: Clone + Send + 'static> Observable<T> {
    fn new(value: T, label: &'static str) -> Self {
        Self {
            label,
            value: Mutex::new(value),
            listeners: Mutex::new(BTreeMap::new()),
            next_listener: AtomicU64::new(0),
        }
    }

    fn snapshot(&self) -> T {
        self.value.lock().expect("observable poisoned").clone()
    }

    fn subscribe(self: &Arc<Self>, listener: Listener) -> ConnectionSubscription {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst) + 1;
        self.listeners
            .lock()
            .expect("observable listeners poisoned")
            .insert(id, listener);
        ConnectionSubscription {
            remove: Mutex::new(Some(Box::new({
                let observable = Arc::downgrade(self);
                move || {
                    if let Some(observable) = observable.upgrade() {
                        observable
                            .listeners
                            .lock()
                            .expect("observable listeners poisoned")
                            .remove(&id);
                    }
                }
            }))),
        }
    }

    fn publish(&self, value: T) {
        *self.value.lock().expect("observable poisoned") = value;
        let listeners: Vec<_> = self
            .listeners
            .lock()
            .expect("observable listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| listener())) {
                let message = if let Some(message) = payload.downcast_ref::<&str>() {
                    (*message).to_owned()
                } else if let Some(message) = payload.downcast_ref::<String>() {
                    message.clone()
                } else {
                    "unknown panic".to_owned()
                };
                tracing::error!("[connection] {} listener threw: {}", self.label, message);
            }
        }
    }
}

/// Subscription returned by generation/state observables. Explicitly calling
/// `unsubscribe` is idempotent; dropping also unsubscribes as native RAII.
pub struct ConnectionSubscription {
    remove: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ConnectionSubscription {
    pub fn unsubscribe(self) {
        // Drop performs the removal exactly once.
    }
}

impl Drop for ConnectionSubscription {
    fn drop(&mut self) {
        if let Some(remove) = self.remove.lock().expect("subscription poisoned").take() {
            remove();
        }
    }
}

/// Observable identity and Host facts for the active connection generation.
pub struct ConnectionGenerationState {
    observable: Arc<Observable<Option<Arc<ConnectionGeneration>>>>,
}

impl ConnectionGenerationState {
    pub fn get_snapshot(&self) -> Option<Arc<ConnectionGeneration>> {
        self.observable.snapshot()
    }
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> ConnectionSubscription {
        self.observable.subscribe(Arc::new(listener))
    }
}

/// Observable recovery lifecycle of the owned Connection loop.
pub struct ConnectionStateSource {
    observable: Arc<Observable<Option<ConnectionState>>>,
}

impl ConnectionStateSource {
    pub fn get_snapshot(&self) -> Option<ConnectionState> {
        self.observable.snapshot()
    }
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> ConnectionSubscription {
        self.observable.subscribe(Arc::new(listener))
    }
}

struct ConnectionOwner {
    token: u64,
    source: ConnectionGenerationSource,
    controller: Arc<ConnectionController>,
    stop_network_watch: Option<StopNetworkWatch>,
}

struct ServiceMutable {
    generation_source: Option<ConnectionGenerationSource>,
    owner: Option<ConnectionOwner>,
    owner_starting: bool,
    generation_id: u64,
    next_token: u64,
}

/// The native `ctx.connection` service API.
pub struct ConnectionHandle {
    mutable: Mutex<ServiceMutable>,
    generation_observable: Arc<Observable<Option<Arc<ConnectionGeneration>>>>,
    state_observable: Arc<Observable<Option<ConnectionState>>>,
    pub interactions: ConnectionInteractions,
    pub is_loopback: bool,
    generation: ConnectionGenerationState,
    state: ConnectionStateSource,
    rpc: Arc<dyn ClientConnectionRpc>,
    installation_recovery: Option<ConnectionRecoveryInput>,
    network: Option<Arc<dyn BrowserNetworkTarget>>,
    create_web_socket: Option<ConnectionWebSocketFactory>,
    stream_base_url: Option<String>,
}

impl ConnectionHandle {
    pub fn generation(&self) -> &ConnectionGenerationState {
        &self.generation
    }
    pub fn state(&self) -> &ConnectionStateSource {
        &self.state
    }
    pub fn rpc(&self) -> Arc<dyn ClientConnectionRpc> {
        Arc::clone(&self.rpc)
    }

    pub fn open_web_socket(&self, path: &str) -> Result<Arc<dyn ConnectionWebSocket>, String> {
        open_connection_web_socket(
            path,
            self.create_web_socket.clone(),
            self.stream_base_url.as_deref(),
        )
    }

    pub fn reconnect(&self) {
        let controller = self
            .mutable
            .lock()
            .expect("connection service poisoned")
            .owner
            .as_ref()
            .map(|owner| Arc::clone(&owner.controller));
        if let Some(controller) = controller {
            controller.reconnect();
        }
    }

    pub fn register_generation_source(
        self: &Arc<Self>,
        source: ConnectionGenerationSource,
    ) -> Result<ConnectionSourceRegistration, String> {
        {
            let mut mutable = self.mutable.lock().expect("connection service poisoned");
            if mutable.generation_source.is_some() {
                return Err("connection: a generation source is already registered".to_owned());
            }
            mutable.generation_source = Some(source.clone());
        }
        Ok(ConnectionSourceRegistration {
            service: Arc::downgrade(self),
            source,
            active: Mutex::new(true),
        })
    }

    pub fn start(
        self: &Arc<Self>,
        sinks: ConnectionSinks,
        config: Option<ConnectionRecoveryInput>,
    ) -> Result<ConnectionLoop, String> {
        let recovery = resolve_recovery(self.installation_recovery, config)?;
        let (source, token) = {
            let mut mutable = self.mutable.lock().expect("connection service poisoned");
            if mutable.owner.is_some() || mutable.owner_starting {
                return Err(
                    "connection: the stream loop is already owned by another consumer".to_owned(),
                );
            }
            let Some(source) = mutable.generation_source.clone() else {
                return Err("connection: no generation source is registered".to_owned());
            };
            mutable.next_token += 1;
            mutable.owner_starting = true;
            (source, mutable.next_token)
        };

        let service = Arc::downgrade(self);
        let state_service = service.clone();
        let user_connected = sinks.on_connected;
        let user_state = sinks.on_state_change;
        let controller_sinks = ConnectionSinks {
            on_reconnect_requested: sinks.on_reconnect_requested,
            on_connected: Some(Box::new(move |host: ConnectionHostInfo| {
                let Some(service) = service.upgrade() else {
                    return;
                };
                let next_generation = {
                    let mut mutable = service.mutable.lock().expect("connection service poisoned");
                    mutable.generation_id += 1;
                    Arc::new(ConnectionGeneration {
                        id: mutable.generation_id,
                        host: host.clone(),
                    })
                };
                service.publish_generation(Some(next_generation.clone()));
                if !service.owns_generation(token)
                    || service
                        .generation_observable
                        .snapshot()
                        .is_none_or(|current| !Arc::ptr_eq(&current, &next_generation))
                {
                    return;
                }
                if let Some(sink) = &user_connected {
                    sink(host);
                }
            })),
            on_state_change: Some(Box::new(move |state: ConnectionState| {
                let Some(service) = state_service.upgrade() else {
                    return;
                };
                if state != ConnectionState::Connected {
                    service.publish_generation(None);
                }
                if !service.owns_generation(token) {
                    return;
                }
                service.publish_state(Some(state));
                if let Some(sink) = &user_state {
                    sink(state);
                }
            })),
        };
        let controller = match ConnectionController::new(source.clone(), controller_sinks, recovery)
        {
            Ok(controller) => controller,
            Err(error) => {
                self.mutable
                    .lock()
                    .expect("connection service poisoned")
                    .owner_starting = false;
                return Err(error);
            }
        };
        let stop_network_watch = watch_browser_network(&controller, self.network.clone());
        self.mutable
            .lock()
            .expect("connection service poisoned")
            .owner = Some(ConnectionOwner {
            token,
            source,
            controller: controller.clone(),
            stop_network_watch,
        });
        self.mutable
            .lock()
            .expect("connection service poisoned")
            .owner_starting = false;
        controller.start();
        Ok(ConnectionLoop {
            service: Arc::downgrade(self),
            token,
            stopped: Mutex::new(false),
        })
    }

    fn owns_generation(&self, token: u64) -> bool {
        self.mutable
            .lock()
            .expect("connection service poisoned")
            .owner
            .as_ref()
            .is_some_and(|owner| owner.token == token)
    }

    fn release_owner(&self, token: u64) -> bool {
        let owner = {
            let mut mutable = self.mutable.lock().expect("connection service poisoned");
            if mutable
                .owner
                .as_ref()
                .is_some_and(|owner| owner.token == token)
            {
                mutable.owner.take()
            } else {
                None
            }
        };
        let Some(mut owner) = owner else {
            return false;
        };
        if let Some(stop_network_watch) = owner.stop_network_watch.take() {
            stop_network_watch();
        }
        owner.controller.stop();
        self.publish_generation(None);
        self.publish_state(None);
        true
    }

    fn unregister_source(&self, source: &ConnectionGenerationSource) {
        let owner_to_release = {
            let mut mutable = self.mutable.lock().expect("connection service poisoned");
            if mutable
                .generation_source
                .as_ref()
                .is_some_and(|registered| Arc::ptr_eq(registered, source))
            {
                mutable.generation_source = None;
            } else {
                return;
            }
            mutable
                .owner
                .as_ref()
                .filter(|owner| Arc::ptr_eq(&owner.source, source))
                .map(|owner| owner.token)
        };
        if let Some(token) = owner_to_release {
            self.release_owner(token);
        }
    }

    fn publish_generation(&self, next: Option<Arc<ConnectionGeneration>>) {
        let same = match (self.generation_observable.snapshot(), next.as_ref()) {
            (Some(current), Some(next)) => Arc::ptr_eq(&current, next),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.generation_observable.publish(next);
    }

    fn publish_state(&self, next: Option<ConnectionState>) {
        if self.state_observable.snapshot() == next {
            return;
        }
        self.state_observable.publish(next);
    }
}

/// Controls retained by the sole owner of a running connection loop.
pub struct ConnectionLoop {
    service: Weak<ConnectionHandle>,
    token: u64,
    stopped: Mutex<bool>,
}

impl ConnectionLoop {
    pub fn stop(&self) {
        let mut stopped = self.stopped.lock().expect("connection loop poisoned");
        if *stopped {
            return;
        }
        *stopped = true;
        if let Some(service) = self.service.upgrade() {
            service.release_owner(self.token);
        }
    }
}

impl Drop for ConnectionLoop {
    fn drop(&mut self) {
        if !*self.stopped.lock().expect("connection loop poisoned") {
            if let Some(service) = self.service.upgrade() {
                service.release_owner(self.token);
            }
        }
    }
}

/// Disposer withdrawing one generation source; stale repeated disposal is ignored.
pub struct ConnectionSourceRegistration {
    service: Weak<ConnectionHandle>,
    source: ConnectionGenerationSource,
    active: Mutex<bool>,
}

impl ConnectionSourceRegistration {
    pub fn dispose(&self) {
        let mut active = self.active.lock().expect("source registration poisoned");
        if !*active {
            return;
        }
        *active = false;
        if let Some(service) = self.service.upgrade() {
            service.unregister_source(&self.source);
        }
    }
}

impl Drop for ConnectionSourceRegistration {
    fn drop(&mut self) {
        if *self.active.lock().expect("source registration poisoned") {
            if let Some(service) = self.service.upgrade() {
                service.unregister_source(&self.source);
            }
        }
    }
}

/// Install one Context-owned Connection service from explicit composition inputs.
pub fn install_connection(
    ctx: &dsh_cordis::Context,
    options: ConnectionInstallOptions,
) -> Result<Arc<ConnectionHandle>, String> {
    let _validated_recovery = resolve_recovery(options.recovery, None)?;
    let transport = options.transport.unwrap_or_default();
    let interactions = options.interactions.unwrap_or(match options.location {
        Some(_) => ConnectionInteractions::Answer,
        None => ConnectionInteractions::None,
    });
    let rpc = transport.rpc.clone().unwrap_or_else(|| {
        let fetch = transport.fetch.clone().or_else(|| {
            transport
                .stream_base_url
                .clone()
                .map(|base| Arc::new(ReqwestRpcFetch::new(Some(base))) as Arc<dyn RpcFetch>)
        });
        create_web_connection_rpc(fetch, transport.open_stream.clone())
    });
    let generation_observable = Arc::new(Observable::new(None, "generation"));
    let state_observable = Arc::new(Observable::new(None, "state"));
    let is_loopback = transport.owns_host
        || options.location.is_none()
        || options
            .location
            .as_ref()
            .is_some_and(|location| is_loopback_hostname(&location.hostname));
    let handle = Arc::new(ConnectionHandle {
        mutable: Mutex::new(ServiceMutable {
            generation_source: None,
            owner: None,
            owner_starting: false,
            generation_id: 0,
            next_token: 0,
        }),
        generation_observable: generation_observable.clone(),
        state_observable: state_observable.clone(),
        interactions,
        is_loopback,
        generation: ConnectionGenerationState {
            observable: generation_observable,
        },
        state: ConnectionStateSource {
            observable: state_observable,
        },
        rpc,
        installation_recovery: options.recovery,
        network: options.network.clone(),
        create_web_socket: transport.create_web_socket.clone(),
        stream_base_url: transport.stream_base_url.clone(),
    });
    ctx.provide("connection", handle.clone())
        .map_err(|error| error.to_string())?;
    Ok(handle)
}

/// Client plugin body for native composition. Browser globals do not exist in
/// GPUI; the caller supplies explicit transport/location through installation
/// options. `recovery` is the already projected Host-synced config field.
pub fn apply(
    ctx: &dsh_cordis::Context,
    recovery: Option<ConnectionRecoveryInput>,
) -> Result<(), String> {
    install_connection(
        ctx,
        ConnectionInstallOptions {
            recovery,
            ..ConnectionInstallOptions::default()
        },
    )
    .map(|_| ())
}

#[allow(dead_code)]
fn assert_send_sync() {
    fn assert<T: Send + Sync>() {}
    assert::<ConnectionHandle>();
    assert::<ConnectionLoop>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn source() -> ConnectionGenerationSource {
        Arc::new(|signal, ready| {
            ready.report(ConnectionHostInfo { home: "/h".into() });
            Box::pin(async move {
                signal.aborted().await;
                Ok(())
            })
        })
    }

    struct InstallPlugin;

    #[async_trait::async_trait]
    impl dsh_cordis::Plugin for InstallPlugin {
        fn name(&self) -> &'static str {
            "connection-test"
        }
        async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
            install_connection(
                ctx,
                ConnectionInstallOptions {
                    location: Some(ConnectionLocation {
                        hostname: "localhost".into(),
                    }),
                    ..ConnectionInstallOptions::default()
                },
            )
            .map(|_| ())
            .map_err(anyhow::Error::msg)
        }
    }

    #[tokio::test]
    async fn publishes_generation_and_retracts_on_loop_stop() {
        let mut runtime = dsh_cordis::Runtime::new();
        runtime.mount(&InstallPlugin).await.unwrap();
        let handle = runtime.get::<ConnectionHandle>("connection").unwrap();
        assert!(handle.is_loopback);
        assert_eq!(handle.interactions, ConnectionInteractions::Answer);
        let registration = handle.register_generation_source(source()).unwrap();
        let loop_owner = handle
            .start(
                ConnectionSinks::default(),
                Some(ConnectionRecoveryInput {
                    backoff_base_ms: Some(1),
                    backoff_max_ms: Some(4),
                    generation_ready_timeout_ms: Some(100),
                    ..ConnectionRecoveryInput::default()
                }),
            )
            .unwrap();
        for _ in 0..100 {
            if handle.generation().get_snapshot().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let generation = handle
            .generation()
            .get_snapshot()
            .expect("generation published");
        assert_eq!(generation.id, 1);
        assert_eq!(generation.host.home, "/h");
        loop_owner.stop();
        assert!(handle.generation().get_snapshot().is_none());
        registration.dispose();
    }

    #[tokio::test]
    async fn recovery_validation_rejects_nan_before_starting() {
        let err = resolve_recovery(
            None,
            Some(ConnectionRecoveryInput {
                backoff_factor: Some(f64::NAN),
                ..ConnectionRecoveryInput::default()
            }),
        )
        .unwrap_err();
        assert!(err.contains("backoffFactor") && err.contains("finite"));
        assert!(Duration::from_millis(1).as_millis() > 0);
    }

    struct NetworkProbe {
        online: Mutex<bool>,
        listeners: Mutex<BTreeMap<u64, (bool, Arc<dyn Fn() + Send + Sync>)>>,
        next: AtomicU64,
    }

    impl NetworkProbe {
        fn set_online(&self, online: bool) {
            *self.online.lock().expect("network probe poisoned") = online;
            for (listener_online, listener) in self
                .listeners
                .lock()
                .expect("network probe poisoned")
                .values()
            {
                if *listener_online == online {
                    listener();
                }
            }
        }
    }

    impl BrowserNetworkTarget for NetworkProbe {
        fn on_line(&self) -> Option<bool> {
            Some(*self.online.lock().expect("network probe poisoned"))
        }
        fn add_network_listener(&self, online: bool, listener: Arc<dyn Fn() + Send + Sync>) -> u64 {
            let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
            self.listeners
                .lock()
                .expect("network probe poisoned")
                .insert(id, (online, listener));
            id
        }
        fn remove_network_listener(&self, id: u64) {
            self.listeners
                .lock()
                .expect("network probe poisoned")
                .remove(&id);
        }
    }

    #[tokio::test]
    async fn network_events_drive_controller_availability() {
        let network = Arc::new(NetworkProbe {
            online: Mutex::new(true),
            listeners: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(0),
        });
        let controller = ConnectionController::new(
            source(),
            ConnectionSinks::default(),
            resolve_recovery(
                None,
                Some(ConnectionRecoveryInput {
                    backoff_base_ms: Some(1),
                    backoff_max_ms: Some(2),
                    generation_ready_timeout_ms: Some(100),
                    ..ConnectionRecoveryInput::default()
                }),
            )
            .unwrap(),
        )
        .unwrap();
        let _watch = watch_browser_network(&controller, Some(network.clone()));
        controller.start();
        network.set_online(false);
        network.set_online(true);
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(1)).await;
            if controller.generation() > 0 {
                break;
            }
        }
        assert!(controller.generation() > 0);
        controller.stop();
    }
}
