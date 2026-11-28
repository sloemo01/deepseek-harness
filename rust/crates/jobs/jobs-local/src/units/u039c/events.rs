//! Scope-aware job event routing.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use super::types::SessionId;

use super::types::{JobEvent, JobEventFilter};

/// An opaque, identity-compared scope key. This mirrors the core scope lane's
/// routing primitive while keeping this independently owned unit compilable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeKey(u64);

impl ScopeKey {
    pub fn new() -> Self {
        static NEXT_SCOPE_KEY: AtomicU64 = AtomicU64::new(1);
        Self(NEXT_SCOPE_KEY.fetch_add(1, Ordering::Relaxed))
    }

    pub fn id(self) -> u64 {
        self.0
    }
}

impl Default for ScopeKey {
    fn default() -> Self {
        Self::new()
    }
}

/// Owned scope-parent graph. The chain is nearest-first internally and is
/// reversed by registry reads that need farthest-ancestor-first ordering.
#[derive(Debug, Default, Clone)]
pub struct ScopeGraph {
    parents: Arc<Mutex<HashMap<ScopeKey, ScopeKey>>>,
}

impl ScopeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `parent` as `key`'s enclosing scope. Rebinding or cycles are
    /// rejected loudly because either would corrupt routing.
    pub fn bind_scope_parent(&self, key: ScopeKey, parent: ScopeKey) -> Result<(), String> {
        let mut parents = self.parents.lock().expect("scope graph lock poisoned");
        if parents.contains_key(&key) {
            return Err(
                "dsh-scope: scope key is already bound to a parent; re-linking requires the binding returned by the original bind"
                    .to_owned(),
            );
        }
        let mut cursor = Some(parent);
        while let Some(current) = cursor {
            if current == key {
                return Err("dsh-scope: scope parent link would form a cycle".to_owned());
            }
            cursor = parents.get(&current).copied();
        }
        parents.insert(key, parent);
        Ok(())
    }

    /// Re-link an already bound key after cycle checking. This is the binding
    /// operation the core scope package exposes through its privileged handle.
    pub fn rebind_scope_parent(&self, key: ScopeKey, parent: ScopeKey) -> Result<(), String> {
        let mut parents = self.parents.lock().expect("scope graph lock poisoned");
        let mut cursor = Some(parent);
        while let Some(current) = cursor {
            if current == key {
                return Err("dsh-scope: scope parent link would form a cycle".to_owned());
            }
            cursor = parents.get(&current).copied();
        }
        parents.insert(key, parent);
        Ok(())
    }

    pub fn scope_parent_of(&self, key: ScopeKey) -> Option<ScopeKey> {
        self.parents
            .lock()
            .expect("scope graph lock poisoned")
            .get(&key)
            .copied()
    }

    /// Nearest-first chain `[key, parent, grandparent, ...]`.
    pub fn scope_chain_of(&self, scope: Option<ScopeKey>) -> Vec<ScopeKey> {
        let parents = self.parents.lock().expect("scope graph lock poisoned");
        let mut chain = Vec::new();
        let mut cursor = scope;
        while let Some(current) = cursor {
            chain.push(current);
            cursor = parents.get(&current).copied();
        }
        chain
    }
}

/// Event callback; contained by the registry and never awaited.
pub type JobEventListener = Arc<dyn Fn(JobEvent) + Send + Sync>;
/// Warning sink used for contained listener failures.
pub type WarnSink = Arc<dyn Fn(String) + Send + Sync>;

/// One registered listener and the filter it declared.
#[derive(Clone)]
struct Subscription {
    filter: JobEventFilter,
    listener: JobEventListener,
}

/// One scope's contributions: attached controllers and scoped subscriptions.
#[derive(Default)]
pub struct JobLayer {
    controllers: BTreeMap<u64, String>,
    scoped: BTreeMap<u64, Subscription>,
}

impl JobLayer {
    pub fn is_empty(&self) -> bool {
        self.controllers.is_empty() && self.scoped.is_empty()
    }
}

struct LayersState {
    next_entry: u64,
    global: JobLayer,
    scoped: HashMap<ScopeKey, JobLayer>,
}

impl LayersState {
    fn new() -> Self {
        Self {
            next_entry: 1,
            global: JobLayer::default(),
            scoped: HashMap::new(),
        }
    }

    fn allocate(&mut self) -> u64 {
        let id = self.next_entry;
        self.next_entry += 1;
        id
    }

    fn layer_mut(&mut self, scope: Option<ScopeKey>) -> &mut JobLayer {
        match scope {
            None => &mut self.global,
            Some(key) => self.scoped.entry(key).or_default(),
        }
    }

    fn prune(&mut self, scope: Option<ScopeKey>) {
        if let Some(key) = scope
            && self.scoped.get(&key).is_some_and(JobLayer::is_empty)
        {
            self.scoped.remove(&key);
        }
    }
}

/// Shared insertion-ordered layer table used by both the controller handshake
/// and scoped event subscriptions.
#[derive(Clone)]
pub struct JobScopeLayers {
    graph: ScopeGraph,
    state: Arc<Mutex<LayersState>>,
}

impl JobScopeLayers {
    pub fn new(graph: ScopeGraph) -> Self {
        Self {
            graph,
            state: Arc::new(Mutex::new(LayersState::new())),
        }
    }

    pub fn graph(&self) -> ScopeGraph {
        self.graph.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LayersState> {
        self.state.lock().expect("job scope layers lock poisoned")
    }

    fn add_controller(&self, scope: Option<ScopeKey>, name: String) -> u64 {
        let mut state = self.lock();
        let id = state.allocate();
        state.layer_mut(scope).controllers.insert(id, name);
        id
    }

    fn remove_controller(&self, scope: Option<ScopeKey>, id: u64) {
        let mut state = self.lock();
        match scope {
            None => {
                state.global.controllers.remove(&id);
            }
            Some(key) => {
                if let Some(layer) = state.scoped.get_mut(&key) {
                    layer.controllers.remove(&id);
                }
            }
        }
        state.prune(scope);
    }

    /// Whether a controller in the global layer or the owner's chain serves it.
    pub fn serves(&self, owner_scope: Option<ScopeKey>) -> bool {
        let state = self.lock();
        if !state.global.controllers.is_empty() {
            return true;
        }
        let mut chain = self.graph.scope_chain_of(owner_scope);
        chain.reverse();
        chain.into_iter().any(|key| {
            state
                .scoped
                .get(&key)
                .is_some_and(|layer| !layer.controllers.is_empty())
        })
    }

    fn add_scoped_subscription(&self, scope: Option<ScopeKey>, subscription: Subscription) -> u64 {
        let mut state = self.lock();
        let id = state.allocate();
        state.layer_mut(scope).scoped.insert(id, subscription);
        id
    }

    fn remove_scoped_subscription(&self, scope: Option<ScopeKey>, id: u64) {
        let mut state = self.lock();
        match scope {
            None => {
                state.global.scoped.remove(&id);
            }
            Some(key) => {
                if let Some(layer) = state.scoped.get_mut(&key) {
                    layer.scoped.remove(&id);
                }
            }
        }
        state.prune(scope);
    }

    /// Snapshot global scoped subscriptions followed by chain subscriptions,
    /// farthest ancestor first, without retaining the lock during delivery.
    fn scoped_subscriptions_for(&self, owner_scope: Option<ScopeKey>) -> Vec<Subscription> {
        let state = self.lock();
        let mut result: Vec<Subscription> = state.global.scoped.values().cloned().collect();
        if owner_scope.is_some() {
            let mut chain = self.graph.scope_chain_of(owner_scope);
            chain.reverse();
            for key in chain {
                if let Some(layer) = state.scoped.get(&key) {
                    result.extend(layer.scoped.values().cloned());
                }
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubscriptionLocation {
    Unscoped,
    Scoped(Option<ScopeKey>),
}

/// Explicit disposer returned for one event subscription.
pub struct EventSubscription {
    hub: Weak<Mutex<HubState>>,
    layers: JobScopeLayers,
    id: u64,
    location: SubscriptionLocation,
    active: AtomicBool,
}

impl EventSubscription {
    /// Unregister the listener. Repeated disposal is idempotent.
    pub fn dispose(&self) {
        if self.active.swap(false, Ordering::SeqCst)
            && let Some(hub) = self.hub.upgrade()
        {
            match self.location {
                SubscriptionLocation::Unscoped => {
                    hub.lock()
                        .expect("job event hub lock poisoned")
                        .unscoped
                        .remove(&self.id);
                }
                SubscriptionLocation::Scoped(scope) => {
                    self.layers.remove_scoped_subscription(scope, self.id);
                }
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

struct HubState {
    next_subscription: u64,
    unscoped: BTreeMap<u64, Subscription>,
}

/// Routes events to subscriptions with listener containment.
#[derive(Clone)]
pub struct JobEventHub {
    state: Arc<Mutex<HubState>>,
    layers: JobScopeLayers,
    warn: WarnSink,
}

impl JobEventHub {
    pub fn new(layers: JobScopeLayers, warn: WarnSink) -> Self {
        Self {
            state: Arc::new(Mutex::new(HubState {
                next_subscription: 1,
                unscoped: BTreeMap::new(),
            })),
            layers,
            warn,
        }
    }

    /// Register one listener. `scope` is the subscribing context's scope;
    /// `None` is the unscoped/global layer. Disposal is explicit through the
    /// returned handle until the Cordis integration lane binds it to effects.
    pub fn subscribe(
        &self,
        scope: Option<ScopeKey>,
        filter: JobEventFilter,
        listener: JobEventListener,
    ) -> EventSubscription {
        let subscription = Subscription { filter, listener };
        if matches!(subscription.filter, JobEventFilter::OwnersScope) {
            let id = self.layers.add_scoped_subscription(scope, subscription);
            EventSubscription {
                hub: Arc::downgrade(&self.state),
                layers: self.layers.clone(),
                id,
                location: SubscriptionLocation::Scoped(scope),
                active: AtomicBool::new(true),
            }
        } else {
            let mut state = self.state.lock().expect("job event hub lock poisoned");
            let id = state.next_subscription;
            state.next_subscription += 1;
            state.unscoped.insert(id, subscription);
            EventSubscription {
                hub: Arc::downgrade(&self.state),
                layers: self.layers.clone(),
                id,
                location: SubscriptionLocation::Unscoped,
                active: AtomicBool::new(true),
            }
        }
    }

    /// Deliver one event to every matching subscription. Listener panics are
    /// contained so an observer cannot break the commit already made.
    pub fn emit(
        &self,
        event: JobEvent,
        owner_id: Option<&SessionId>,
        owner_scope: Option<ScopeKey>,
    ) {
        let unscoped: Vec<Subscription> = self
            .state
            .lock()
            .expect("job event hub lock poisoned")
            .unscoped
            .values()
            .cloned()
            .collect();
        for subscription in unscoped {
            if let JobEventFilter::Owner(wanted) = &subscription.filter
                && let Some(actual) = owner_id
                && actual != wanted
            {
                continue;
            }
            self.deliver(&subscription, &event);
        }
        for subscription in self.layers.scoped_subscriptions_for(owner_scope) {
            self.deliver(&subscription, &event);
        }
    }

    fn deliver(&self, subscription: &Subscription, event: &JobEvent) {
        let listener = subscription.listener.clone();
        let result = catch_unwind(AssertUnwindSafe(|| listener(event.clone())));
        if let Err(payload) = result {
            let detail = if let Some(text) = payload.downcast_ref::<&str>() {
                (*text).to_owned()
            } else if let Some(text) = payload.downcast_ref::<String>() {
                text.clone()
            } else {
                "unknown panic".to_owned()
            };
            (self.warn)(format!(
                "jobs: event listener threw on {}: {detail}",
                event.event_type()
            ));
        }
    }
}

/// Explicit disposer for an attached controller token.
pub struct ControllerRegistration {
    layers: JobScopeLayers,
    scope: Option<ScopeKey>,
    id: u64,
    active: AtomicBool,
}

impl ControllerRegistration {
    pub fn dispose(&self) {
        if self.active.swap(false, Ordering::SeqCst) {
            self.layers.remove_controller(self.scope, self.id);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

/// Attach one controller token in `scope` (`None` for the global layer).
pub fn attach_controller(
    layers: &JobScopeLayers,
    scope: Option<ScopeKey>,
    name: impl Into<String>,
) -> ControllerRegistration {
    let id = layers.add_controller(scope, name.into());
    ControllerRegistration {
        layers: layers.clone(),
        scope,
        id,
        active: AtomicBool::new(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u039c::types::{JobOutputCoordinates, JobStatus, JobView};

    fn view(owner: Option<&str>) -> JobView {
        JobView {
            id: "bash-1".into(),
            kind: "bash".into(),
            label: "x".into(),
            owner: owner.map(SessionId::from),
            output_limit_bytes: None,
            status: JobStatus::Running,
            progress: None,
            detail: None,
            exit_code: None,
            started_at: 0,
            finished_at: None,
            output: JobOutputCoordinates {
                total: 0,
                earliest: 0,
                spill_paths: None,
            },
        }
    }

    #[test]
    fn owner_filter_hears_owner_and_unowned_never_foreign() {
        let graph = ScopeGraph::new();
        let layers = JobScopeLayers::new(graph);
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let hub = JobEventHub::new(
            layers,
            Arc::new({
                let warnings = warnings.clone();
                move |message| warnings.lock().unwrap().push(message)
            }),
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_writer = seen.clone();
        let _subscription = hub.subscribe(
            None,
            JobEventFilter::Owner(SessionId::from("alice")),
            Arc::new(move |event| {
                seen_writer
                    .lock()
                    .unwrap()
                    .push(event.owner().cloned().map(|id| id.as_str().to_owned()));
            }),
        );
        hub.emit(
            JobEvent::Registered {
                job: view(Some("alice")),
            },
            Some(&SessionId::from("alice")),
            None,
        );
        hub.emit(
            JobEvent::Registered {
                job: view(Some("bob")),
            },
            Some(&SessionId::from("bob")),
            None,
        );
        hub.emit(JobEvent::Registered { job: view(None) }, None, None);
        assert_eq!(*seen.lock().unwrap(), vec![Some("alice".to_owned()), None]);
    }
}
