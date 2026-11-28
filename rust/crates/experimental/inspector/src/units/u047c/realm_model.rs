//! Worker-owned Host/Client realm lifecycle model and per-connection session sets.
//!
//! The exact orchestration comes from `worker/inspection/realm.ts`, `realm-store.ts`,
//! and `worker/cdp/realm-sessions.ts`. Transport routers are narrow facades because the
//! owning endpoint/RPC units are implemented in parallel lanes.

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::units::u046a::cdp::{
    ClientRuntimeCapability, ClientRuntimeCommand, ClientRuntimeResult,
};
use crate::units::u046a::ids::{
    ClientRuntimeSessionId, ClientSourceSessionId, InspectorRealmId, InspectorSourceGeneration,
    InspectorSourceId,
};
use crate::units::u046a::protocol::InspectorSourceDescriptor;
use crate::units::u047b::debugger_projection::DebuggerRealmFacade;
use crate::units::u047b::debugger_types::RuntimeConsoleBackendEvent;
use crate::units::u047b::realm::{
    BackendDisposer, ConsoleBackend, DebuggerBackend, InspectorConnectionId, NativeDomainBackend,
    RealmBackendResult, RealmCapability, RuntimeBackend, SourceBackend,
};
use crate::units::u047b::sources::{ClientSourceCommand, ClientSourceResult};

/// Runtime operations implemented by a realm backend.
pub const CLIENT_RUNTIME_OPERATIONS: [&str; 7] = [
    "evaluate",
    "get-properties",
    "call-function",
    "await-promise",
    "release-object",
    "release-object-group",
    "global-lexical-scope-names",
];

/// Stable description of one active realm generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorRealmDescriptor {
    pub realm_id: InspectorRealmId,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub kind: crate::units::u046a::cordis::CordisRuntimeSourceKind,
    pub label: String,
}

/// Execution-context ownership for one realm.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum InspectorRealmContext {
    Native,
    Synthetic {
        id: i64,
        #[serde(rename = "uniqueId")]
        unique_id: String,
        origin: String,
    },
}

/// Complete capability declaration for one inspected realm.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorRealmCapabilities {
    pub runtime: Vec<String>,
    pub console: Vec<String>,
    pub sources: Vec<String>,
    pub debugger: Vec<String>,
}

static NEXT_SESSION_INSTANCE: AtomicU64 = AtomicU64::new(1);

type SessionCloseHandler = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// Capabilities bound to one realm and one DevTools connection.
pub struct InspectorRealmSession {
    pub descriptor: InspectorRealmDescriptor,
    pub context: InspectorRealmContext,
    pub runtime: RealmCapability<Box<dyn RuntimeBackend>>,
    pub console: RealmCapability<Box<dyn ConsoleBackend>>,
    pub sources: RealmCapability<Box<dyn SourceBackend>>,
    pub debugger: RealmCapability<Box<dyn DebuggerBackend>>,
    pub native_domains: RealmCapability<Box<dyn NativeDomainBackend>>,
    instance_id: u64,
    close_handler: SessionCloseHandler,
}

impl InspectorRealmSession {
    pub fn new(
        descriptor: InspectorRealmDescriptor,
        context: InspectorRealmContext,
        runtime: RealmCapability<Box<dyn RuntimeBackend>>,
        console: RealmCapability<Box<dyn ConsoleBackend>>,
        sources: RealmCapability<Box<dyn SourceBackend>>,
        debugger: RealmCapability<Box<dyn DebuggerBackend>>,
        native_domains: RealmCapability<Box<dyn NativeDomainBackend>>,
        close: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            descriptor,
            context,
            runtime,
            console,
            sources,
            debugger,
            native_domains,
            instance_id: NEXT_SESSION_INSTANCE.fetch_add(1, Ordering::Relaxed),
            close_handler: Mutex::new(Some(Box::new(close))),
        }
    }

    /// Release every connection-owned backend resource.
    pub fn close(&self) {
        if let Some(close) = self
            .close_handler
            .lock()
            .expect("realm session close handler poisoned")
            .take()
        {
            close();
        }
    }
}

impl DebuggerRealmFacade for InspectorRealmSession {
    fn session_identity(&self) -> u64 {
        self.instance_id
    }

    fn synthetic_context_id(&self) -> Option<i64> {
        match &self.context {
            InspectorRealmContext::Synthetic { id, .. } => Some(*id),
            InspectorRealmContext::Native => None,
        }
    }

    fn debugger_supported(&self) -> bool {
        self.debugger.is_supported()
    }
}

/// Active realm that can create isolated state for each DevTools connection.
pub trait InspectorRealm: Send + Sync {
    fn descriptor(&self) -> &InspectorRealmDescriptor;
    fn context(&self) -> &InspectorRealmContext;
    fn capabilities(&self) -> &InspectorRealmCapabilities;
    fn open_session(&self) -> InspectorRealmSession;
}

/// One connected projection of a Client realm into a synthetic CDP execution context.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientRuntimeTarget {
    pub context_id: i64,
    pub unique_context_id: String,
    pub source: InspectorSourceDescriptor,
    pub capability: ClientRuntimeCapability,
}

/// Runtime target admission or removal.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientRuntimeTargetEvent {
    Opened { target: ClientRuntimeTarget },
    Closed { target: ClientRuntimeTarget },
}

impl ClientRuntimeTargetEvent {
    pub fn target(&self) -> &ClientRuntimeTarget {
        match self {
            Self::Opened { target } | Self::Closed { target } => target,
        }
    }

    pub fn is_opened(&self) -> bool {
        matches!(self, Self::Opened { .. })
    }
}

/// Cross-lane facade for the exact Runtime RPC router contract.
#[async_trait]
pub trait ClientRuntimeRouterFacade: Send + Sync {
    fn targets(&self) -> Vec<ClientRuntimeTarget>;
    fn subscribe_targets(
        &self,
        listener: Arc<dyn Fn(ClientRuntimeTargetEvent) + Send + Sync>,
    ) -> BackendDisposer;
    async fn request(
        &self,
        target: &ClientRuntimeTarget,
        session_id: &ClientRuntimeSessionId,
        command: ClientRuntimeCommand,
    ) -> RealmBackendResult<ClientRuntimeResult>;
    fn close_target_session(
        &self,
        target: &ClientRuntimeTarget,
        session_id: &ClientRuntimeSessionId,
    );
    fn subscribe_console(
        &self,
        target: &ClientRuntimeTarget,
        session_id: &ClientRuntimeSessionId,
        listener: Box<
            dyn Fn(RuntimeConsoleBackendEvent<crate::units::u046a::ids::ClientRemoteObjectHandle>)
                + Send
                + Sync,
        >,
    ) -> RealmBackendResult<BackendDisposer>;
}

/// Cross-lane facade for the exact source-catalog RPC router contract.
#[async_trait]
pub trait ClientSourceRouterFacade: Send + Sync {
    async fn request(
        &self,
        source: &InspectorSourceDescriptor,
        session_id: &ClientSourceSessionId,
        command: ClientSourceCommand,
    ) -> RealmBackendResult<ClientSourceResult>;
    fn close_session(&self, source: &InspectorSourceDescriptor, session_id: &ClientSourceSessionId);
    fn chunk_bytes(&self) -> usize;
    fn max_content_bytes(&self) -> usize;
}

/// Realm admission and removal observed by each DevTools connection.
#[derive(Clone)]
pub enum InspectorRealmEvent {
    Opened { realm: Arc<dyn InspectorRealm> },
    Closed { realm: Arc<dyn InspectorRealm> },
}

impl InspectorRealmEvent {
    pub fn realm(&self) -> &Arc<dyn InspectorRealm> {
        match self {
            Self::Opened { realm } | Self::Closed { realm } => realm,
        }
    }

    pub fn is_opened(&self) -> bool {
        matches!(self, Self::Opened { .. })
    }
}

struct ListenerTable<Event> {
    next: u64,
    order: Vec<u64>,
    listeners: HashMap<u64, Arc<dyn Fn(Event) + Send + Sync>>,
}

impl<Event> Default for ListenerTable<Event> {
    fn default() -> Self {
        Self {
            next: 1,
            order: Vec::new(),
            listeners: HashMap::new(),
        }
    }
}

impl<Event> ListenerTable<Event> {
    fn subscribe(&mut self, listener: Arc<dyn Fn(Event) + Send + Sync>) -> u64 {
        let id = self.next;
        self.next += 1;
        self.order.push(id);
        self.listeners.insert(id, listener);
        id
    }

    fn remove(&mut self, id: u64) {
        self.listeners.remove(&id);
        self.order.retain(|candidate| *candidate != id);
    }

    fn snapshot(&self) -> Vec<Arc<dyn Fn(Event) + Send + Sync>> {
        self.order
            .iter()
            .filter_map(|id| self.listeners.get(id).cloned())
            .collect()
    }

    fn clear(&mut self) {
        self.listeners.clear();
        self.order.clear();
    }
}

fn emit_event<Event: Clone + Send + 'static>(
    listeners: &Mutex<ListenerTable<Event>>,
    event: Event,
) {
    for listener in listeners
        .lock()
        .expect("listener table poisoned")
        .snapshot()
    {
        let event = event.clone();
        let _ = catch_unwind(AssertUnwindSafe(|| listener(event)));
    }
}

struct RealmRegistryInner {
    clients_by_source:
        HashMap<String, Arc<crate::units::u047c::client_realm::ClientInspectorRealm>>,
    client_order: Vec<String>,
}

/// Authoritative collection of all currently executable realms.
pub struct InspectorRealmRegistry {
    pub host: Arc<dyn InspectorRealm>,
    clients: Arc<dyn ClientRuntimeRouterFacade>,
    client_sources: Arc<dyn ClientSourceRouterFacade>,
    inner: Mutex<RealmRegistryInner>,
    listeners: Arc<Mutex<ListenerTable<InspectorRealmEvent>>>,
    unsubscribe_clients: Mutex<Option<BackendDisposer>>,
}

impl InspectorRealmRegistry {
    pub fn new(
        host: Arc<dyn InspectorRealm>,
        clients: Arc<dyn ClientRuntimeRouterFacade>,
        client_sources: Arc<dyn ClientSourceRouterFacade>,
    ) -> Arc<Self> {
        let registry = Arc::new(Self {
            host,
            clients: clients.clone(),
            client_sources,
            inner: Mutex::new(RealmRegistryInner {
                clients_by_source: HashMap::new(),
                client_order: Vec::new(),
            }),
            listeners: Arc::new(Mutex::new(ListenerTable::default())),
            unsubscribe_clients: Mutex::new(None),
        });
        for target in clients.targets() {
            registry.open_client(&target);
        }
        let weak = Arc::downgrade(&registry);
        let unsubscribe = clients.subscribe_targets(Arc::new(move |event| {
            if let Some(registry) = weak.upgrade() {
                registry.receive_client(event);
            }
        }));
        *registry
            .unsubscribe_clients
            .lock()
            .expect("client unsubscribe slot poisoned") = Some(unsubscribe);
        registry
    }

    /// Return the realm admission order used by every connection-local session set.
    pub fn realms(&self) -> Vec<Arc<dyn InspectorRealm>> {
        let inner = self.inner.lock().expect("realm registry poisoned");
        let mut realms: Vec<Arc<dyn InspectorRealm>> = vec![self.host.clone()];
        for key in &inner.client_order {
            if let Some(client) = inner.clients_by_source.get(key) {
                realms.push(client.clone());
            }
        }
        realms
    }

    /// Resolve one synthetic Client execution context.
    pub fn by_context_id(&self, context_id: i64) -> Option<Arc<dyn InspectorRealm>> {
        let inner = self.inner.lock().expect("realm registry poisoned");
        for realm in inner.clients_by_source.values() {
            if matches!(realm.context(), InspectorRealmContext::Synthetic { id, .. } if *id == context_id)
            {
                return Some(realm.clone());
            }
        }
        None
    }

    /// Resolve one globally unique Client execution context.
    pub fn by_unique_context_id(&self, unique_id: &str) -> Option<Arc<dyn InspectorRealm>> {
        let inner = self.inner.lock().expect("realm registry poisoned");
        for realm in inner.clients_by_source.values() {
            if matches!(realm.context(), InspectorRealmContext::Synthetic { unique_id: candidate, .. } if candidate == unique_id)
            {
                return Some(realm.clone());
            }
        }
        None
    }

    /// Resolve the realm for one active source generation.
    pub fn by_source(&self, source: &InspectorSourceDescriptor) -> Option<Arc<dyn InspectorRealm>> {
        if matches!(
            source.kind,
            crate::units::u046a::cordis::CordisRuntimeSourceKind::Host
        ) {
            return Some(self.host.clone());
        }
        let inner = self.inner.lock().expect("realm registry poisoned");
        let realm = inner.clients_by_source.get(source.source_id.as_str())?;
        if realm.descriptor().generation == source.generation {
            Some(realm.clone())
        } else {
            None
        }
    }

    /// Subscribe to Client realm admission and removal.
    pub fn subscribe(
        &self,
        listener: Arc<dyn Fn(InspectorRealmEvent) + Send + Sync>,
    ) -> BackendDisposer {
        let id = self
            .listeners
            .lock()
            .expect("realm listeners poisoned")
            .subscribe(listener);
        let listeners = self.listeners.clone();
        Box::new(move || {
            listeners
                .lock()
                .expect("realm listeners poisoned")
                .remove(id);
        })
    }

    /// Stop observing Client targets and clear registry listeners.
    pub fn close(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe_clients
            .lock()
            .expect("client unsubscribe slot poisoned")
            .take()
        {
            unsubscribe();
        }
        let mut inner = self.inner.lock().expect("realm registry poisoned");
        inner.clients_by_source.clear();
        inner.client_order.clear();
        self.listeners
            .lock()
            .expect("realm listeners poisoned")
            .clear();
    }

    fn receive_client(&self, event: ClientRuntimeTargetEvent) {
        if event.is_opened() {
            let realm = self.open_client(event.target());
            emit_event(&self.listeners, InspectorRealmEvent::Opened { realm });
            return;
        }
        let key = event.target().source.source_id.as_str().to_owned();
        let removed = {
            let mut inner = self.inner.lock().expect("realm registry poisoned");
            let matches_target = inner
                .clients_by_source
                .get(&key)
                .is_some_and(|realm| realm.target() == event.target());
            if matches_target {
                inner.client_order.retain(|candidate| candidate != &key);
                inner.clients_by_source.remove(&key)
            } else {
                None
            }
        };
        if let Some(realm) = removed {
            emit_event(&self.listeners, InspectorRealmEvent::Closed { realm });
        }
    }

    fn open_client(
        &self,
        target: &ClientRuntimeTarget,
    ) -> Arc<crate::units::u047c::client_realm::ClientInspectorRealm> {
        let realm = Arc::new(
            crate::units::u047c::client_realm::ClientInspectorRealm::new(
                target.clone(),
                self.clients.clone(),
                self.client_sources.clone(),
            ),
        );
        let key = target.source.source_id.as_str().to_owned();
        let mut inner = self.inner.lock().expect("realm registry poisoned");
        if !inner.clients_by_source.contains_key(&key) {
            inner.client_order.push(key.clone());
        }
        inner.clients_by_source.insert(key, realm.clone());
        realm
    }
}

/// Realm-session lifecycle observed by connection-local CDP domains.
#[derive(Clone)]
pub enum InspectorRealmSessionEvent {
    Opened { session: Arc<InspectorRealmSession> },
    Closed { session: Arc<InspectorRealmSession> },
}

impl InspectorRealmSessionEvent {
    pub fn session(&self) -> &Arc<InspectorRealmSession> {
        match self {
            Self::Opened { session } | Self::Closed { session } => session,
        }
    }

    pub fn is_opened(&self) -> bool {
        matches!(self, Self::Opened { .. })
    }
}

/// Owns one backend session per visible realm for one DevTools connection.
pub struct InspectorRealmSessionSet {
    /// Opaque identity shared by every domain and object table on this DevTools connection.
    pub connection_id: InspectorConnectionId,
    realms: Arc<InspectorRealmRegistry>,
    client_source_id: Option<InspectorSourceId>,
    sessions: Mutex<HashMap<String, Arc<InspectorRealmSession>>>,
    session_order: Mutex<Vec<String>>,
    listeners: Arc<Mutex<ListenerTable<InspectorRealmSessionEvent>>>,
    unsubscribe_realms: Mutex<Option<BackendDisposer>>,
    closed: Mutex<bool>,
}

impl InspectorRealmSessionSet {
    pub fn new(
        realms: Arc<InspectorRealmRegistry>,
        client_source_id: Option<InspectorSourceId>,
    ) -> Arc<Self> {
        let set = Arc::new(Self {
            connection_id: InspectorConnectionId::new(
                dsh_prelude::uuid::Uuid::new_v4().to_string(),
                "connectionId",
            )
            .expect("UUIDs satisfy the CDP connection id shape"),
            realms: realms.clone(),
            client_source_id,
            sessions: Mutex::new(HashMap::new()),
            session_order: Mutex::new(Vec::new()),
            listeners: Arc::new(Mutex::new(ListenerTable::default())),
            unsubscribe_realms: Mutex::new(None),
            closed: Mutex::new(false),
        });
        for realm in realms.realms() {
            if set.includes(&realm) {
                set.open(&realm);
            }
        }
        let weak = Arc::downgrade(&set);
        let unsubscribe = realms.subscribe(Arc::new(move |event| {
            if let Some(set) = weak.upgrade() {
                set.receive_realm(event);
            }
        }));
        *set.unsubscribe_realms
            .lock()
            .expect("realm session unsubscribe slot poisoned") = Some(unsubscribe);
        set
    }

    /// Return active sessions in the registry's deterministic order.
    pub fn all(&self) -> Vec<Arc<InspectorRealmSession>> {
        let sessions = self.sessions.lock().expect("realm sessions poisoned");
        self.realms
            .realms()
            .iter()
            .filter_map(|realm| sessions.get(realm.descriptor().realm_id.as_str()).cloned())
            .collect()
    }

    /// Return the required Host session.
    pub fn host(&self) -> Result<Arc<InspectorRealmSession>, String> {
        self.sessions
            .lock()
            .expect("realm sessions poisoned")
            .get(self.realms.host.descriptor().realm_id.as_str())
            .cloned()
            .ok_or_else(|| "Host Inspector realm session is unavailable".to_owned())
    }

    pub fn by_context_id(&self, context_id: i64) -> Option<Arc<InspectorRealmSession>> {
        let realm = self.realms.by_context_id(context_id)?;
        self.sessions
            .lock()
            .expect("realm sessions poisoned")
            .get(realm.descriptor().realm_id.as_str())
            .cloned()
    }

    pub fn by_unique_context_id(&self, unique_id: &str) -> Option<Arc<InspectorRealmSession>> {
        let realm = self.realms.by_unique_context_id(unique_id)?;
        self.sessions
            .lock()
            .expect("realm sessions poisoned")
            .get(realm.descriptor().realm_id.as_str())
            .cloned()
    }

    pub fn by_source(
        &self,
        source: &InspectorSourceDescriptor,
    ) -> Option<Arc<InspectorRealmSession>> {
        let realm = self.realms.by_source(source)?;
        self.sessions
            .lock()
            .expect("realm sessions poisoned")
            .get(realm.descriptor().realm_id.as_str())
            .cloned()
    }

    /// Subscribe to connection-local realm session lifecycle.
    pub fn subscribe(
        &self,
        listener: Arc<dyn Fn(InspectorRealmSessionEvent) + Send + Sync>,
    ) -> BackendDisposer {
        let id = self
            .listeners
            .lock()
            .expect("realm session listeners poisoned")
            .subscribe(listener);
        let listeners = self.listeners.clone();
        Box::new(move || {
            listeners
                .lock()
                .expect("realm session listeners poisoned")
                .remove(id);
        })
    }

    /// Close all realm sessions and stop tracking the registry.
    pub fn close(&self) {
        {
            let mut closed = self
                .closed
                .lock()
                .expect("realm session closed flag poisoned");
            if *closed {
                return;
            }
            *closed = true;
        }
        if let Some(unsubscribe) = self
            .unsubscribe_realms
            .lock()
            .expect("realm session unsubscribe slot poisoned")
            .take()
        {
            unsubscribe();
        }
        let sessions: Vec<Arc<InspectorRealmSession>> = {
            let table = self.sessions.lock().expect("realm sessions poisoned");
            self.session_order
                .lock()
                .expect("realm session order poisoned")
                .iter()
                .filter_map(|key| table.get(key).cloned())
                .collect()
        };
        for session in sessions {
            session.close();
        }
        self.sessions
            .lock()
            .expect("realm sessions poisoned")
            .clear();
        self.session_order
            .lock()
            .expect("realm session order poisoned")
            .clear();
        self.listeners
            .lock()
            .expect("realm session listeners poisoned")
            .clear();
    }

    fn receive_realm(&self, event: InspectorRealmEvent) {
        if !self.includes(event.realm()) {
            return;
        }
        if event.is_opened() {
            let session = self.open(event.realm());
            emit_event(
                &self.listeners,
                InspectorRealmSessionEvent::Opened { session },
            );
            return;
        }
        let key = event.realm().descriptor().realm_id.as_str().to_owned();
        let session = self
            .sessions
            .lock()
            .expect("realm sessions poisoned")
            .remove(&key);
        self.session_order
            .lock()
            .expect("realm session order poisoned")
            .retain(|candidate| candidate != &key);
        let Some(session) = session else {
            return;
        };
        session.close();
        emit_event(
            &self.listeners,
            InspectorRealmSessionEvent::Closed { session },
        );
    }

    fn includes(&self, realm: &Arc<dyn InspectorRealm>) -> bool {
        self.client_source_id.is_none()
            || matches!(
                realm.descriptor().kind,
                crate::units::u046a::cordis::CordisRuntimeSourceKind::Host
            )
            || self
                .client_source_id
                .as_ref()
                .is_some_and(|source| *source == realm.descriptor().source_id)
    }

    fn open(&self, realm: &Arc<dyn InspectorRealm>) -> Arc<InspectorRealmSession> {
        let session = Arc::new(realm.open_session());
        let key = realm.descriptor().realm_id.as_str().to_owned();
        let fresh = {
            let mut table = self.sessions.lock().expect("realm sessions poisoned");
            let fresh = !table.contains_key(&key);
            table.insert(key.clone(), session.clone());
            fresh
        };
        if fresh {
            self.session_order
                .lock()
                .expect("realm session order poisoned")
                .push(key);
        }
        session
    }
}
