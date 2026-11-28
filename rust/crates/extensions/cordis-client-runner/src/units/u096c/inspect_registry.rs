//! Browser registry for read-only Cordis capability providers.

use crate::units::u096c::wire::{
    CordisInspectFailureReason, CordisInspectProviderManifest, CordisInspectQueryRequest,
    CordisInspectQueryResolution, CordisInspectRequestId, SessionId,
};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::sync::watch;

/// Cancellation broadcast by the Host. This mirrors the small AbortSignal
/// surface providers need while staying native and transport-independent.
#[derive(Clone)]
pub struct InspectCancellation {
    state: Arc<InspectCancellationState>,
}

struct InspectCancellationState {
    aborted: AtomicBool,
    sender: watch::Sender<bool>,
}

impl std::fmt::Debug for InspectCancellation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InspectCancellation")
            .field("aborted", &self.is_aborted())
            .finish()
    }
}

impl Default for InspectCancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl InspectCancellation {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(false);
        Self {
            state: Arc::new(InspectCancellationState {
                aborted: AtomicBool::new(false),
                sender,
            }),
        }
    }

    pub fn abort(&self) {
        self.state.aborted.store(true, Ordering::SeqCst);
        self.state.sender.send_replace(true);
    }

    pub fn is_aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        if self.is_aborted() {
            return;
        }
        let mut receiver = self.state.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        while receiver.changed().await.is_ok() {
            if *receiver.borrow() {
                return;
            }
        }
    }
}

/// Context supplied to a Client inspect provider query.
#[derive(Debug, Clone)]
pub struct ClientCordisInspectQueryContext {
    /// Cancellation broadcast by the Host.
    pub signal: InspectCancellation,
    /// Session whose model requested the query.
    pub session_id: SessionId,
}

/// Boxed provider query future.
pub type ClientProviderFuture =
    Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'static>>;

/// Client provider registration retained beside its serializable manifest.
#[derive(Clone)]
pub struct ClientCordisInspectProviderRegistration {
    /// Provider and explicit query directory.
    pub manifest: CordisInspectProviderManifest,
    /// Execute one declared read-only method.
    pub query: Arc<
        dyn Fn(String, Option<Value>, ClientCordisInspectQueryContext) -> ClientProviderFuture
            + Send
            + Sync,
    >,
}

impl std::fmt::Debug for ClientCordisInspectProviderRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientCordisInspectProviderRegistration")
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

/// Remote operations needed by the Client registry.
#[async_trait]
pub trait ClientCordisInspectHost: Send + Sync {
    /// Replace the Host's mirrored Client manifest.
    async fn sync(&self, providers: Vec<CordisInspectProviderManifest>) -> Result<(), String>;

    /// Submit one query result; the first accepted page wins.
    async fn resolve(
        &self,
        session_id: SessionId,
        request_id: CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) -> Result<(), String>;
}

struct StoredProvider {
    token: usize,
    registration: ClientCordisInspectProviderRegistration,
}

struct RegistryState {
    providers: HashMap<String, StoredProvider>,
    provider_order: Vec<String>,
    active: HashMap<CordisInspectRequestId, InspectCancellation>,
    publish_queued: bool,
}

/// Client provider registry, manifest publisher, and live query dispatcher.
pub struct ClientCordisInspectRegistry {
    host: Arc<dyn ClientCordisInspectHost>,
    state: Mutex<RegistryState>,
    sync_lock: tokio::sync::Mutex<()>,
    next_token: AtomicUsize,
}

impl ClientCordisInspectRegistry {
    /// Construct a page-local registry over folded manifest/result transport.
    pub fn new(host: Arc<dyn ClientCordisInspectHost>) -> Self {
        Self {
            host,
            state: Mutex::new(RegistryState {
                providers: HashMap::new(),
                provider_order: Vec::new(),
                active: HashMap::new(),
                publish_queued: false,
            }),
            sync_lock: tokio::sync::Mutex::new(()),
            next_token: AtomicUsize::new(1),
        }
    }

    /// Validate and register one Client provider, then publish a complete manifest.
    /// The returned disposer is idempotent and removes only the exact registration.
    pub fn register(
        self: &Arc<Self>,
        registration: ClientCordisInspectProviderRegistration,
    ) -> Result<impl FnMut() + Send + 'static, String> {
        let manifest = &registration.manifest;
        if manifest.id.trim().is_empty() {
            return Err("Client Cordis inspect provider id must not be empty".to_owned());
        }
        let registration_id = manifest.id.clone();
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        {
            let mut state = self.state.lock().expect("inspect registry poisoned");
            if state.providers.contains_key(&manifest.id) {
                return Err(format!(
                    "Client Cordis inspect provider \"{}\" is already registered",
                    manifest.id
                ));
            }
            let mut names = std::collections::HashSet::new();
            for method in &manifest.methods {
                if !names.insert(method.name.as_str()) {
                    return Err(format!(
                        "Client Cordis inspect provider \"{}\" repeats method \"{}\"",
                        manifest.id, method.name
                    ));
                }
            }
            state.provider_order.push(manifest.id.clone());
            state.providers.insert(
                manifest.id.clone(),
                StoredProvider {
                    token,
                    registration,
                },
            );
        }
        self.publish();
        let registry = Arc::clone(self);
        let id = registration_id;
        let mut disposed = false;
        Ok(move || {
            if disposed {
                return;
            }
            disposed = true;
            let removed = {
                let mut state = registry.state.lock().expect("inspect registry poisoned");
                let removed = if state
                    .providers
                    .get(&id)
                    .is_some_and(|stored| stored.token == token)
                {
                    state.providers.remove(&id).is_some()
                } else {
                    false
                };
                if removed {
                    state
                        .provider_order
                        .retain(|provider_id| provider_id != &id);
                }
                removed
            };
            if removed {
                registry.publish();
            }
        })
    }

    /// Publish the current complete manifest, including after reconnect.
    /// Calls in the same turn coalesce exactly like the oracle's microtask queue.
    pub fn publish(self: &Arc<Self>) {
        {
            let mut state = self.state.lock().expect("inspect registry poisoned");
            if state.publish_queued {
                return;
            }
            state.publish_queued = true;
        }
        let registry = Arc::clone(self);
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            let manifests = {
                let mut state = registry.state.lock().expect("inspect registry poisoned");
                state.publish_queued = false;
                state
                    .provider_order
                    .iter()
                    .filter_map(|id| state.providers.get(id))
                    .map(|stored| stored.registration.manifest.clone())
                    .collect::<Vec<_>>()
            };
            let _guard = registry.sync_lock.lock().await;
            if let Err(error) = registry.host.sync(manifests).await {
                tracing::error!(
                    "[cordis-client-runner] syncing inspect providers failed: {}",
                    error
                );
            }
        });
    }

    /// Execute and answer one Host-broadcast query.
    pub async fn query(&self, request: CordisInspectQueryRequest) -> Result<(), String> {
        let controller = InspectCancellation::new();
        {
            let mut state = self.state.lock().expect("inspect registry poisoned");
            if state.active.contains_key(&request.request_id) {
                return Ok(());
            }
            state
                .active
                .insert(request.request_id.clone(), controller.clone());
        }

        let provider = {
            self.state
                .lock()
                .expect("inspect registry poisoned")
                .providers
                .get(&request.provider)
                .map(|stored| stored.registration.clone())
        };
        let resolution = match provider {
            None => CordisInspectQueryResolution::error(
                CordisInspectFailureReason::ProviderMissing,
                format!(
                    "Client inspect provider \"{}\" is unavailable",
                    request.provider
                ),
            ),
            Some(provider)
                if !provider
                    .manifest
                    .methods
                    .iter()
                    .any(|method| method.name == request.method) =>
            {
                CordisInspectQueryResolution::error(
                    CordisInspectFailureReason::MethodMissing,
                    format!(
                        "Client inspect provider \"{}\" has no method \"{}\"",
                        request.provider, request.method
                    ),
                )
            }
            Some(provider) => {
                let context = ClientCordisInspectQueryContext {
                    signal: controller.clone(),
                    session_id: request.agent_id.clone(),
                };
                match (provider.query)(request.method.clone(), request.input.clone(), context).await
                {
                    Ok(_data) if controller.is_aborted() => CordisInspectQueryResolution::error(
                        CordisInspectFailureReason::Cancelled,
                        "Client inspect query was cancelled",
                    ),
                    Ok(data) => CordisInspectQueryResolution::ok(data),
                    Err(_error) if controller.is_aborted() => CordisInspectQueryResolution::error(
                        CordisInspectFailureReason::Cancelled,
                        "Client inspect query was cancelled",
                    ),
                    Err(error) => CordisInspectQueryResolution::error(
                        CordisInspectFailureReason::ProviderError,
                        error,
                    ),
                }
            }
        };
        {
            self.state
                .lock()
                .expect("inspect registry poisoned")
                .active
                .remove(&request.request_id);
        }
        if controller.is_aborted() {
            return Ok(());
        }
        self.host
            .resolve(request.agent_id, request.request_id, resolution)
            .await
    }

    /// Cancel local work after another page answered or the Tool call ended.
    pub fn close(&self, request_id: &CordisInspectRequestId) {
        let controller = {
            self.state
                .lock()
                .expect("inspect registry poisoned")
                .active
                .remove(request_id)
        };
        if let Some(controller) = controller {
            controller.abort();
        }
    }

    /// Current provider ids in sorted order; useful for integration assertions.
    pub fn provider_ids(&self) -> Vec<String> {
        let mut ids = self
            .state
            .lock()
            .expect("inspect registry poisoned")
            .providers
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;

    struct Host {
        synced: StdMutex<Vec<Vec<String>>>,
        resolved: StdMutex<Vec<CordisInspectQueryResolution>>,
    }

    #[async_trait]
    impl ClientCordisInspectHost for Host {
        async fn sync(&self, providers: Vec<CordisInspectProviderManifest>) -> Result<(), String> {
            self.synced
                .lock()
                .unwrap()
                .push(providers.into_iter().map(|p| p.id).collect());
            Ok(())
        }

        async fn resolve(
            &self,
            _session_id: SessionId,
            _request_id: CordisInspectRequestId,
            resolution: CordisInspectQueryResolution,
        ) -> Result<(), String> {
            self.resolved.lock().unwrap().push(resolution);
            Ok(())
        }
    }

    fn provider(id: &str) -> ClientCordisInspectProviderRegistration {
        ClientCordisInspectProviderRegistration {
            manifest: CordisInspectProviderManifest {
                id: id.to_owned(),
                description: "demo".to_owned(),
                methods: vec![crate::units::u096c::wire::CordisInspectMethodManifest {
                    name: "list".to_owned(),
                    description: "demo".to_owned(),
                    input_schema: json!({}),
                    output_schema: json!({}),
                }],
            },
            query: Arc::new(|_method, _input, _context| Box::pin(async { Ok(json!({"ok":true})) })),
        }
    }

    #[tokio::test]
    async fn register_publish_query_and_close() {
        let host = Arc::new(Host {
            synced: StdMutex::new(vec![]),
            resolved: StdMutex::new(vec![]),
        });
        let registry = Arc::new(ClientCordisInspectRegistry::new(host.clone()));
        let mut dispose = registry.register(provider("A")).unwrap();
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(host.synced.lock().unwrap().len(), 1);
        registry
            .query(CordisInspectQueryRequest {
                request_id: "r1".into(),
                agent_id: "s1".into(),
                provider: "A".to_owned(),
                method: "list".to_owned(),
                input: None,
            })
            .await
            .unwrap();
        assert!(host.resolved.lock().unwrap()[0].is_ok());
        dispose();
        assert_eq!(registry.provider_ids(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn duplicate_registration_and_missing_method_match_oracle() {
        let host = Arc::new(Host {
            synced: StdMutex::new(vec![]),
            resolved: StdMutex::new(vec![]),
        });
        let registry = Arc::new(ClientCordisInspectRegistry::new(host));
        let _dispose = registry.register(provider("A")).unwrap();
        match registry.register(provider("A")) {
            Err(error) => assert!(error.contains("already registered")),
            Ok(_) => panic!("duplicate registration unexpectedly succeeded"),
        }
        registry
            .query(CordisInspectQueryRequest {
                request_id: "r2".into(),
                agent_id: "s1".into(),
                provider: "A".to_owned(),
                method: "missing".to_owned(),
                input: None,
            })
            .await
            .unwrap();
    }
}
