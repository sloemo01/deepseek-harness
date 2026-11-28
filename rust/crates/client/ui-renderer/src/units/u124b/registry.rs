use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use dsh_client_ui_slots::units::u143b::{
    self as core_slots, ChainSelect, ComponentHandle, FactoryRegistration, LiveCompositionNode,
    SlotCore, SlotError, SlotKind, SlotRegistration, SlotScope, StoredEntry, StoredFactory,
    StoredRegistration, Subscription,
};

use super::bind::{ErasedSelectorHook, KeyedStandardSource, ObservableAny};
use super::errors::SlotAssemblyError;

/// Type-erased owner share supplied by the renderSlot call site.
pub type OwnerProps = Rc<dyn Any>;
/// Type-erased plain prop value.
pub type PropValue = Rc<dyn Any>;
/// Component-facing property map after all framework shares are composed.
pub type InjectedProps = BTreeMap<String, PropValue>;

/// A source published by an entry/factory inject face before hook binding.
#[derive(Clone)]
pub enum InjectHookSource {
    Observable(Rc<dyn ObservableAny>),
    Keyed(KeyedStandardSource),
    /// Deferred contextual hook factory supplied by a slot-level inject face.
    /// It receives the materialized standard props and the occurrence's opaque
    /// hookContext, exactly as the browser dispatcher contract specifies.
    Factory(Rc<dyn Fn(&InjectedProps, Option<&dyn Any>) -> PropValue>),
}

/// Business inject face. `props` are copied verbatim; `hooks` are bound into
/// `use<Name>` selector props by the renderer, never exposed as raw sources.
#[derive(Clone, Default)]
pub struct InjectFace {
    pub props: InjectedProps,
    pub hooks: BTreeMap<String, InjectHookSource>,
}

impl InjectFace {
    pub fn plain(props: InjectedProps) -> Self {
        Self {
            props,
            ..Self::default()
        }
    }
}

/// Positional inputs corresponding to the TypeScript inject call matrix.
#[derive(Clone, Default)]
pub struct InjectInvocation {
    pub scope_key: Option<String>,
    pub actions: Option<Rc<dyn Any>>,
}

pub type InjectFactory = Rc<dyn Fn(&InjectInvocation) -> InjectFace>;

/// Type-erased store instance face. Implementations are object-layer stores;
/// actions are already draft-stripped by their owner.
pub trait StoreInstance {
    fn snapshot_any(&self) -> Rc<dyn Any>;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
    fn actions(&self) -> Rc<dyn Any>;
    fn as_any(&self) -> &dyn Any;
}

impl<T> ObservableAny for T
where
    T: StoreInstance + 'static,
{
    fn snapshot_any(&self) -> Rc<dyn Any> {
        StoreInstance::snapshot_any(self)
    }

    fn subscribe_any(&self, listener: Rc<dyn Fn()>) -> Subscription {
        StoreInstance::subscribe(self, listener)
    }

    fn as_any(&self) -> &dyn Any {
        StoreInstance::as_any(self)
    }
}

/// Store constructor registered through slot declarations.
pub trait StoreHandle {
    /// Whether the declaration carries persistence. Exclusive factory
    /// occurrence stores are forbidden from declaring it.
    fn has_persistence(&self) -> bool;
    /// Create one instance. Non-root scopes pass their durable scope key.
    fn create(&self, scope_key: Option<&str>) -> Rc<dyn StoreInstance>;
}

fn handle_id(handle: &Rc<dyn StoreHandle>) -> u64 {
    Rc::as_ptr(handle) as *const () as usize as u64
}

/// Store declaration accepted by the service. `Exclusive` corresponds to the
/// TypeScript function-as-store form: ordinary entries mint once at register;
/// factory definitions mint once per committed occurrence.
#[derive(Clone)]
pub enum StoreDeclaration {
    Shared(Rc<dyn StoreHandle>),
    Exclusive(Rc<dyn Fn() -> Rc<dyn StoreHandle>>),
}

/// Slot declaration details absent from the first-wave pure core. This unit
/// keeps them in the service ledger while the core owns topology/shadowing.
#[derive(Clone)]
pub struct RuntimeSlotSpec {
    pub kind: SlotKind,
    pub scope: SlotScope,
    pub inline: bool,
    pub inject: Option<InjectFace>,
}

impl RuntimeSlotSpec {
    pub fn new(kind: SlotKind, scope: SlotScope) -> Self {
        Self {
            kind,
            scope,
            inline: false,
            inject: None,
        }
    }

    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }

    pub fn with_inject(mut self, inject: InjectFace) -> Self {
        self.inject = Some(inject);
        self
    }

    pub fn core_spec(&self) -> core_slots::SlotSpec {
        core_slots::SlotSpec::new(self.kind, self.scope)
    }
}

/// Full ordinary registration inputs after type erasure.
#[derive(Clone)]
pub struct EntryOptions {
    pub name: String,
    pub children: BTreeMap<String, RuntimeSlotSpec>,
    pub key: Option<String>,
    pub id: Option<String>,
    pub order: Option<i32>,
    pub label: Option<String>,
    pub priority: Option<i32>,
    pub select: Option<ChainSelect>,
    pub locale: Option<String>,
    pub inject: Option<InjectFactory>,
    pub store: Option<StoreDeclaration>,
    pub registrant: Option<String>,
    pub module: Option<String>,
}

impl EntryOptions {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            children: BTreeMap::new(),
            key: None,
            id: None,
            order: None,
            label: None,
            priority: None,
            select: None,
            locale: None,
            inject: None,
            store: None,
            registrant: None,
            module: None,
        }
    }

    pub fn child(mut self, key: impl Into<String>, spec: RuntimeSlotSpec) -> Self {
        self.children.insert(key.into(), spec);
        self
    }
}

/// Full reusable-factory registration inputs after type erasure.
#[derive(Clone)]
pub struct FactoryOptions {
    pub name: String,
    pub scope: SlotScope,
    pub children: BTreeMap<String, RuntimeSlotSpec>,
    pub locale: Option<String>,
    pub inject: Option<InjectFactory>,
    pub store: Option<StoreDeclaration>,
    pub slots: BTreeMap<String, SlotScope>,
    pub registrant: Option<String>,
}

impl FactoryOptions {
    pub fn new(name: impl Into<String>, scope: SlotScope) -> Self {
        Self {
            name: name.into(),
            scope,
            children: BTreeMap::new(),
            locale: None,
            inject: None,
            store: None,
            slots: BTreeMap::new(),
            registrant: None,
        }
    }
}

/// Standard-source binding material. This is intentionally separate from the
/// first-wave pure core type: sources here carry the bare observable face the
/// renderer must bind, rather than opaque `Any` values.
#[derive(Clone, Default)]
pub struct StandardSourceBinding {
    pub key: Option<String>,
    pub hooks: BTreeMap<String, Rc<dyn ObservableAny>>,
    pub keyed_hooks: BTreeMap<String, KeyedStandardSource>,
    pub props: InjectedProps,
}

/// Materialized strict scope binding. `generation` is the native equivalent
/// of the TS Context object identity used for session-generation cleanup.
#[derive(Clone)]
pub struct ScopedStandardSourceBinding {
    pub key: String,
    pub generation: u64,
    pub binding: StandardSourceBinding,
}

/// Root data contribution from one domain adapter.
#[derive(Clone)]
pub struct RootContribution {
    identity: u64,
    pub hooks: BTreeMap<String, Rc<dyn ObservableAny>>,
    pub keyed_hooks: BTreeMap<String, KeyedStandardSource>,
    pub props: InjectedProps,
}

static NEXT_ROOT_CONTRIBUTION: AtomicU64 = AtomicU64::new(1);

impl Default for RootContribution {
    fn default() -> Self {
        Self {
            identity: NEXT_ROOT_CONTRIBUTION.fetch_add(1, Ordering::Relaxed),
            hooks: BTreeMap::new(),
            keyed_hooks: BTreeMap::new(),
            props: BTreeMap::new(),
        }
    }
}

/// Scope adapter installed by the session/workspace owner. Render-area behavior
/// is native-renderer specific and lives in the adapter implementation.
pub trait SlotScopeAdapter {
    fn current(&self) -> Rc<dyn ScopeBindingSource>;
    fn binding_source(&self, target: Option<Rc<dyn Any>>) -> Rc<dyn ScopeBindingSource>;
    fn as_any(&self) -> &dyn Any;
}

/// Observable source of scope bindings.
pub trait ScopeBindingSource {
    fn snapshot(&self) -> StandardSourceBinding;
    fn generation(&self) -> Option<u64>;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

/// Internal synchronous value source used for root binding and scope revision.
pub struct ValueSource<T: Clone + 'static> {
    value: Rc<RefCell<T>>,
    listeners: Rc<RefCell<BTreeMap<u64, Rc<dyn Fn()>>>>,
    next_listener: Rc<Cell<u64>>,
}

impl<T: Clone + 'static> Clone for ValueSource<T> {
    fn clone(&self) -> Self {
        Self {
            value: Rc::clone(&self.value),
            listeners: Rc::clone(&self.listeners),
            next_listener: Rc::clone(&self.next_listener),
        }
    }
}

impl<T: Clone + 'static> ValueSource<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Rc::new(RefCell::new(value)),
            listeners: Rc::new(RefCell::new(BTreeMap::new())),
            next_listener: Rc::new(Cell::new(0)),
        }
    }

    pub fn snapshot(&self) -> T {
        self.value.borrow().clone()
    }

    pub fn set(&self, value: T) {
        *self.value.borrow_mut() = value;
        let listeners: Vec<_> = self.listeners.borrow().values().cloned().collect();
        for listener in listeners {
            listener();
        }
    }

    pub fn replace(&self, update: impl FnOnce(&T) -> T) {
        let next = update(&self.value.borrow());
        self.set(next);
    }

    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        let id = self.next_listener.get();
        self.next_listener.set(id + 1);
        self.listeners.borrow_mut().insert(id, listener);
        let listeners = Rc::clone(&self.listeners);
        Subscription::new(move || {
            listeners.borrow_mut().remove(&id);
        })
    }
}

/// Renderer object installed once by the shell. Output is type-erased here so
/// this service layer stays presentation-neutral; u124c supplies the GPUI
/// implementation and downcasts at the mount edge.
pub trait InstalledRenderer {
    fn render_root(
        &self,
        host: SlotRendererHost,
        owner: OwnerProps,
    ) -> Result<Rc<dyn Any>, RendererFailure>;
}

/// Renderer failure with assembly/category preservation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RendererFailure(pub String);

impl std::fmt::Display for RendererFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RendererFailure {}

/// Locale face used to synthesize `t` seats. Kept in this unit because the
/// first-wave ui-slots port does not yet expose a Rust object-safe translation face.
pub trait LocaleFace {
    fn revision(&self) -> u64;
    fn bind(
        &self,
        namespace: &str,
    ) -> Rc<dyn Fn(&str, Option<&BTreeMap<String, String>>) -> String>;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

struct EntryRuntime {
    entry: StoredEntry,
    inject: Option<InjectFactory>,
    store_handle: Option<Rc<dyn StoreHandle>>,
    children: BTreeMap<String, RuntimeSlotSpec>,
}

struct FactoryRuntime {
    inject: Option<InjectFactory>,
    store: Option<StoreDeclaration>,
    children: BTreeMap<String, RuntimeSlotSpec>,
}

struct StoreAxisRecord {
    scope: SlotScope,
    refs: usize,
    handle: Rc<dyn StoreHandle>,
    instances: HashMap<String, Rc<dyn StoreInstance>>,
}

struct FactoryStoreOccurrence {
    handle: Rc<dyn StoreHandle>,
    instances: HashMap<String, Rc<dyn StoreInstance>>,
    retainers: usize,
}

#[derive(Default)]
struct FactoryStoreAxis {
    occurrences: HashMap<u64, FactoryStoreOccurrence>,
    mounted: HashMap<u64, ()>,
}

struct Inner {
    core: SlotCore,
    entries: HashMap<u64, EntryRuntime>,
    factories: HashMap<u64, FactoryRuntime>,
    stores: HashMap<u64, StoreAxisRecord>,
    factory_stores: HashMap<u64, FactoryStoreAxis>,
    store_scope_owners: HashMap<String, u64>,
    renderer: Option<Rc<dyn InstalledRenderer>>,
    locale: Option<Rc<dyn LocaleFace>>,
    root_contributions: Vec<RootContribution>,
    scopes: HashMap<&'static str, Rc<dyn SlotScopeAdapter>>,
}

impl Inner {
    fn new(change_sink: Option<Rc<dyn Fn(&str)>>) -> Self {
        let mut core = SlotCore::new();
        if let Some(sink) = change_sink {
            let _subscription = core.on_mutate(sink);
            // SlotCore currently exposes no owner-retained mutation guard; the
            // listener intentionally lives for the core lifetime, matching the
            // service constructor's permanent ctx.emit bridge.
            std::mem::forget(_subscription);
        }
        Self {
            core,
            entries: HashMap::new(),
            factories: HashMap::new(),
            stores: HashMap::new(),
            factory_stores: HashMap::new(),
            store_scope_owners: HashMap::new(),
            renderer: None,
            locale: None,
            root_contributions: Vec::new(),
            scopes: HashMap::new(),
        }
    }
}

fn next_factory_store_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Cordis-service layer of the slot system. It owns renderer/locale/scope
/// installation, root contribution assembly, and the store-instance axis while
/// delegating declaration topology and shadowing to `SlotCore`.
#[derive(Clone)]
pub struct SlotRegistry {
    inner: Rc<RefCell<Inner>>,
    root_binding: ValueSource<StandardSourceBinding>,
    scope_revision: ValueSource<u64>,
}

impl Default for SlotRegistry {
    fn default() -> Self {
        Self::new(None)
    }
}

impl SlotRegistry {
    pub fn new(change_sink: Option<Rc<dyn Fn(&str)>>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner::new(change_sink))),
            root_binding: ValueSource::new(StandardSourceBinding::default()),
            scope_revision: ValueSource::new(0),
        }
    }

    pub fn host(&self) -> SlotRendererHost {
        SlotRendererHost {
            registry: self.clone(),
        }
    }

    /// Flush coalesced slot mutation notifications. Native hosts call this at
    /// the end of the event turn that applied registration mutations.
    pub fn flush(&self) {
        self.inner.borrow_mut().core.flush();
    }

    /// Register an ordinary entry atomically. A validation failure commits no
    /// declaration, metadata, or store-axis reference.
    pub fn register(
        &self,
        options: EntryOptions,
        component: ComponentHandle,
    ) -> Result<RegistrationHandle, SlotError> {
        let minted;
        let (store_handle, core_store) = match &options.store {
            None => (None, None),
            Some(StoreDeclaration::Shared(handle)) => {
                let id = handle_id(handle);
                (
                    Some(handle.clone()),
                    Some(core_slots::StoreDecl::Shared(id)),
                )
            }
            Some(StoreDeclaration::Exclusive(factory)) => {
                minted = factory();
                let id = handle_id(&minted);
                (
                    Some(minted.clone()),
                    Some(core_slots::StoreDecl::Shared(id)),
                )
            }
        };
        let mut core_options = core_slots::RegistrationOptions::new(options.name.clone());
        core_options.entry.key = options.key.clone();
        core_options.entry.id = options.id.clone();
        core_options.entry.order = options.order;
        core_options.entry.label = options.label.clone();
        core_options.entry.priority = options.priority;
        core_options.select = options.select.clone();
        core_options.store = core_store;
        core_options.locale = options.locale.clone();
        core_options.registrant = options.registrant.clone();
        core_options.module = options.module.clone();
        for (key, spec) in &options.children {
            core_options.children.insert(key.clone(), spec.core_spec());
        }

        let registration = {
            let mut inner = self.inner.borrow_mut();
            let registration = inner.core.register(core_options, component)?;
            if let Some(handle) = &store_handle {
                let scope = inner
                    .core
                    .spec(&options.name)
                    .map(|spec| spec.scope)
                    .unwrap_or(SlotScope::Root);
                acquire_store(&mut inner.stores, handle.clone(), scope);
            }
            let stored_entry = inner
                .core
                .entries(&registration.slot)
                .into_iter()
                .find(|entry| entry.id == registration.entry_id)
                .expect("newly registered entry must be in the ledger");
            inner.entries.insert(
                registration.entry_id,
                EntryRuntime {
                    entry: stored_entry,
                    inject: options.inject.clone(),
                    store_handle: store_handle.clone(),
                    children: options.children.clone(),
                },
            );
            registration
        };
        Ok(RegistrationHandle {
            registry: self.clone(),
            registration,
            disposed: false,
        })
    }

    /// Register a reusable component factory definition.
    pub fn register_factory(
        &self,
        options: FactoryOptions,
        component: ComponentHandle,
    ) -> Result<FactoryRegistrationHandle, SlotError> {
        let (shared_handle, core_store) = match &options.store {
            None => (None, None),
            Some(StoreDeclaration::Shared(handle)) => {
                let id = handle_id(handle);
                (
                    Some(handle.clone()),
                    Some(core_slots::StoreDecl::Shared(id)),
                )
            }
            Some(StoreDeclaration::Exclusive(_)) => (
                None,
                Some(core_slots::StoreDecl::Factory(next_factory_store_id())),
            ),
        };
        let core_options = core_slots::FactoryOptions {
            name: options.name.clone(),
            scope: options.scope,
            children: options
                .children
                .iter()
                .map(|(key, spec)| (key.clone(), spec.core_spec()))
                .collect(),
            store: core_store,
            locale: options.locale.clone(),
            slots: options.slots.clone(),
            registrant: options.registrant.clone(),
        };
        let registration = {
            let mut inner = self.inner.borrow_mut();
            let registration = inner.core.register_factory(core_options, component)?;
            let definition = inner
                .core
                .factory(&options.name)
                .expect("newly registered factory must be in the ledger");
            if let Some(handle) = &shared_handle {
                acquire_store(&mut inner.stores, handle.clone(), options.scope);
            }
            if matches!(options.store, Some(StoreDeclaration::Exclusive(_))) {
                inner
                    .factory_stores
                    .insert(definition.id, FactoryStoreAxis::default());
            }
            inner.factories.insert(
                definition.id,
                FactoryRuntime {
                    inject: options.inject.clone(),
                    store: options.store.clone(),
                    children: options.children.clone(),
                },
            );
            registration
        };
        Ok(FactoryRegistrationHandle {
            registry: self.clone(),
            registration,
            disposed: false,
        })
    }

    /// Install the shell renderer. The returned handle owns uninstallation;
    /// installing is boot-once while a live installation exists.
    pub fn install(
        &self,
        renderer: Rc<dyn InstalledRenderer>,
    ) -> Result<RendererInstallHandle, SlotAssemblyError> {
        {
            let mut inner = self.inner.borrow_mut();
            if inner.renderer.is_some() {
                return Err(SlotAssemblyError::new(
                    "slot renderer already installed (install() is boot-once)",
                ));
            }
            inner.renderer = Some(renderer.clone());
        }
        Ok(RendererInstallHandle {
            registry: self.clone(),
            renderer,
            released: false,
        })
    }

    /// Install the locale face backing `t` seats.
    pub fn install_locale(
        &self,
        face: Rc<dyn LocaleFace>,
    ) -> Result<LocaleInstallHandle, SlotAssemblyError> {
        {
            let mut inner = self.inner.borrow_mut();
            if inner.locale.is_some() {
                return Err(SlotAssemblyError::new(
                    "locale face already installed (installLocale() is boot-once)",
                ));
            }
            inner.locale = Some(face.clone());
        }
        Ok(LocaleInstallHandle {
            registry: self.clone(),
            face,
            released: false,
        })
    }

    /// Install the owner adapter for one strict non-root scope.
    pub fn install_scope(
        &self,
        scope: &'static str,
        adapter: Rc<dyn SlotScopeAdapter>,
    ) -> Result<ScopeInstallHandle, SlotAssemblyError> {
        if matches!(scope, "root" | "session-maybe") {
            return Err(SlotAssemblyError::new(format!(
                "slot scope '{scope}' cannot have an adapter installed directly"
            )));
        }
        {
            let mut inner = self.inner.borrow_mut();
            if inner.scopes.contains_key(scope) {
                return Err(SlotAssemblyError::new(format!(
                    "slot scope '{scope}' already has an adapter"
                )));
            }
            inner.scopes.insert(scope, adapter.clone());
        }
        self.scope_revision.replace(|revision| revision + 1);
        Ok(ScopeInstallHandle {
            registry: self.clone(),
            scope,
            adapter,
            released: false,
        })
    }

    /// Contribute domain-owned root data and atomically republish the roster.
    pub fn provide_root(
        &self,
        contribution: RootContribution,
    ) -> Result<RootContributionHandle, String> {
        {
            let mut inner = self.inner.borrow_mut();
            inner.root_contributions.push(contribution.clone());
            match rebuild_root_binding(&inner.root_contributions) {
                Ok(binding) => self.root_binding.set(binding),
                Err(error) => {
                    inner.root_contributions.pop();
                    return Err(error);
                }
            }
        }
        Ok(RootContributionHandle {
            registry: self.clone(),
            contribution,
            released: false,
        })
    }

    /// Bind scoped store instances to one live generation. Rebinding the key
    /// first drops every memory instance of the previous generation. Native
    /// scope owners must call [`release_store_scope`](Self::release_store_scope)
    /// when their generation ends; this is the explicit native equivalent of
    /// the TS Context effect.
    pub fn bind_store_scope(&self, key: &str, generation: u64) {
        let mut inner = self.inner.borrow_mut();
        if inner.store_scope_owners.get(key).copied() == Some(generation) {
            return;
        }
        if inner.store_scope_owners.contains_key(key) {
            release_store_scope_inner(&mut inner, key);
        }
        inner.store_scope_owners.insert(key.to_owned(), generation);
    }

    pub fn release_store_scope(&self, key: &str, generation: u64) {
        let mut inner = self.inner.borrow_mut();
        if inner.store_scope_owners.get(key).copied() != Some(generation) {
            return;
        }
        inner.store_scope_owners.remove(key);
        release_store_scope_inner(&mut inner, key);
    }

    /// The single ctx-level render entry. Only the built-in root may render here.
    pub fn render_slot(
        &self,
        key: &str,
        owner: OwnerProps,
    ) -> Result<Rc<dyn Any>, RendererFailure> {
        if key != "root" {
            return Err(RendererFailure(format!(
                "ctx-level renderSlot only renders 'root' (got \"{key}\"); child slots render through the component props face"
            )));
        }
        let (renderer, root_count) = {
            let inner = self.inner.borrow();
            (inner.renderer.clone(), inner.core.entries("root").len())
        };
        let Some(renderer) = renderer else {
            return Err(RendererFailure(
                "slot renderer not installed — boot must call ctx.slots.install(createSlotRenderer()) before rendering 'root'"
                    .to_owned(),
            ));
        };
        if root_count == 0 {
            return Err(RendererFailure(
                "'root' has no registration — a layout entry must register into 'root' before the shell renders it"
                    .to_owned(),
            ));
        }
        renderer.render_root(self.host(), owner)
    }

    pub fn entries(&self, key: &str) -> Vec<StoredEntry> {
        self.inner.borrow().core.entries(key)
    }

    pub fn entries_of_slot(&self, key: &str) -> Vec<StoredEntry> {
        self.inner.borrow().core.entries_of_slot(key)
    }

    pub fn spec(&self, key: &str) -> Option<core_slots::SlotSpec> {
        self.inner.borrow().core.spec(key)
    }

    pub fn runtime_spec(&self, key: &str) -> Option<RuntimeSlotSpec> {
        let inner = self.inner.borrow();
        for runtime in inner.entries.values() {
            if let Some(spec) = runtime.children.get(key) {
                return Some(spec.clone());
            }
        }
        for runtime in inner.factories.values() {
            if let Some(spec) = runtime.children.get(key) {
                return Some(spec.clone());
            }
        }
        if key == "root" {
            return Some(RuntimeSlotSpec::new(SlotKind::Single, SlotScope::Root));
        }
        None
    }

    pub fn snapshot(&self, root: Option<&str>) -> Vec<LiveCompositionNode> {
        self.inner.borrow().core.snapshot(root)
    }

    pub fn subscribe(&self, key: &str, listener: Rc<dyn Fn()>) -> Subscription {
        self.inner.borrow_mut().core.subscribe(key, listener)
    }

    pub fn version(&self, key: &str) -> u64 {
        self.inner.borrow().core.version(key)
    }

    pub fn subscribe_factory(&self, name: &str, listener: Rc<dyn Fn()>) -> Subscription {
        self.inner
            .borrow_mut()
            .core
            .subscribe_factory(name, listener)
    }

    pub fn factory_version(&self, name: &str) -> u64 {
        self.inner.borrow().core.factory_version(name)
    }

    pub fn factory(&self, name: &str) -> Option<StoredFactory> {
        self.inner.borrow().core.factory(name)
    }

    pub fn is_live(&self, entry: &StoredEntry) -> bool {
        self.inner.borrow().core.is_live(entry)
    }

    pub fn is_factory_live(&self, definition: &StoredFactory) -> bool {
        self.inner.borrow().core.is_factory_live(definition)
    }

    pub fn on_entry_error(
        &self,
        listener: Rc<dyn Fn(&str, StoredRegistration, Rc<dyn Any>, bool)>,
    ) -> u64 {
        self.inner.borrow_mut().core.on_entry_error(listener)
    }

    pub fn unsubscribe_entry_error(&self, listener: u64) {
        self.inner
            .borrow_mut()
            .core
            .unsubscribe_entry_error(listener);
    }

    /// Install an effect tied to one declaration lifetime. The callback runs
    /// synchronously when the declaration already exists and is re-run after a
    /// collapse/redeclaration, matching `slots.inject` without depending on a
    /// Cordis fiber.
    pub fn inject(
        &self,
        key: impl Into<String>,
        callback: Rc<dyn Fn() -> InjectionEffect>,
    ) -> InjectionHandle {
        let key = key.into();
        let stopped = Rc::new(Cell::new(false));
        let active = Rc::new(RefCell::new(None::<InjectionEffect>));
        let active_epoch = Rc::new(Cell::new(0_u64));
        let registry = self.clone();
        let reconcile_key = key.clone();
        let reconcile = Rc::new({
            let active = Rc::clone(&active);
            let active_epoch = Rc::clone(&active_epoch);
            let stopped = Rc::clone(&stopped);
            move || {
                if stopped.get() {
                    return;
                }
                let epoch = registry
                    .inner
                    .borrow()
                    .core
                    .declaration_epoch(&reconcile_key);
                let declared = registry.inner.borrow().core.spec(&reconcile_key).is_some();
                if active.borrow().is_some() && active_epoch.get() == epoch {
                    return;
                }
                if let Some(effect) = active.borrow_mut().take() {
                    effect.dispose();
                }
                if !declared {
                    active_epoch.set(0);
                    return;
                }
                let effect = callback();
                *active.borrow_mut() = Some(effect);
                active_epoch.set(epoch);
            }
        });
        let listener_key = key.clone();
        let reconcile_listener = Rc::clone(&reconcile);
        let subscription = self
            .inner
            .borrow_mut()
            .core
            .subscribe_declaration(&listener_key, Rc::new(move || reconcile_listener()));
        reconcile();
        InjectionHandle {
            key,
            stopped,
            active,
            subscription: Some(subscription),
        }
    }

    pub(crate) fn entry_runtime(
        &self,
        entry_id: u64,
    ) -> Option<(Option<InjectFactory>, BTreeMap<String, RuntimeSlotSpec>)> {
        self.inner
            .borrow()
            .entries
            .get(&entry_id)
            .map(|runtime| (runtime.inject.clone(), runtime.children.clone()))
    }

    pub(crate) fn factory_runtime(
        &self,
        factory_id: u64,
    ) -> Option<(
        Option<InjectFactory>,
        Option<StoreDeclaration>,
        BTreeMap<String, RuntimeSlotSpec>,
    )> {
        self.inner
            .borrow()
            .factories
            .get(&factory_id)
            .map(|runtime| {
                (
                    runtime.inject.clone(),
                    runtime.store.clone(),
                    runtime.children.clone(),
                )
            })
    }

    pub(crate) fn locale(&self) -> Option<Rc<dyn LocaleFace>> {
        self.inner.borrow().locale.clone()
    }

    pub(crate) fn root_source(&self) -> ValueSource<StandardSourceBinding> {
        self.root_binding.clone()
    }

    pub(crate) fn scope_revision_source(&self) -> ValueSource<u64> {
        self.scope_revision.clone()
    }

    pub(crate) fn scope_adapter(&self, scope: &str) -> Option<Rc<dyn SlotScopeAdapter>> {
        let lookup = if scope == "session-maybe" {
            "session"
        } else {
            scope
        };
        self.inner.borrow().scopes.get(lookup).cloned()
    }

    fn reap_dead_entries(&self) {
        let mut inner = self.inner.borrow_mut();
        let dead = inner
            .entries
            .iter()
            .filter_map(|(id, runtime)| {
                (!inner.core.is_live(&runtime.entry)).then_some((*id, runtime.store_handle.clone()))
            })
            .collect::<Vec<_>>();
        for (id, handle) in dead {
            inner.entries.remove(&id);
            if let Some(handle) = handle {
                release_store(&mut inner.stores, &handle);
            }
        }
    }
}

fn acquire_store(
    stores: &mut HashMap<u64, StoreAxisRecord>,
    handle: Rc<dyn StoreHandle>,
    scope: SlotScope,
) {
    let id = handle_id(&handle);
    match stores.get_mut(&id) {
        Some(record) => record.refs += 1,
        None => {
            stores.insert(
                id,
                StoreAxisRecord {
                    scope,
                    refs: 1,
                    handle,
                    instances: HashMap::new(),
                },
            );
        }
    };
}

fn release_store(stores: &mut HashMap<u64, StoreAxisRecord>, handle: &Rc<dyn StoreHandle>) {
    let id = handle_id(handle);
    let Some(record) = stores.get_mut(&id) else {
        return;
    };
    record.refs = record.refs.saturating_sub(1);
    if record.refs == 0 {
        stores.remove(&id);
    }
}

fn release_store_scope_inner(inner: &mut Inner, key: &str) {
    for record in inner.stores.values_mut() {
        if record.scope != SlotScope::Root {
            record.instances.remove(key);
        }
    }
    for axis in inner.factory_stores.values_mut() {
        for occurrence in axis.occurrences.values_mut() {
            occurrence.instances.remove(key);
        }
    }
}

fn rebuild_root_binding(
    contributions: &[RootContribution],
) -> Result<StandardSourceBinding, String> {
    let mut binding = StandardSourceBinding::default();
    let mut final_props = HashSet::new();
    for contribution in contributions {
        copy_unique(
            "hook",
            &mut binding.hooks,
            &contribution.hooks,
            &mut final_props,
            true,
        )?;
        copy_unique(
            "keyed hook",
            &mut binding.keyed_hooks,
            &contribution.keyed_hooks,
            &mut final_props,
            true,
        )?;
        copy_unique(
            "prop",
            &mut binding.props,
            &contribution.props,
            &mut final_props,
            false,
        )?;
    }
    Ok(binding)
}

fn copy_unique<T: Clone>(
    kind: &str,
    target: &mut BTreeMap<String, T>,
    values: &BTreeMap<String, T>,
    final_props: &mut HashSet<String>,
    hook_name: bool,
) -> Result<(), String> {
    for (name, value) in values {
        let prop_name = if hook_name {
            core_slots::standard_hook_prop_name(name)
        } else {
            name.clone()
        };
        if !final_props.insert(prop_name.clone()) {
            return Err(format!(
                "duplicate root standard {kind} '{name}' at prop '{prop_name}'"
            ));
        }
        target.insert(name.clone(), value.clone());
    }
    Ok(())
}

/// Host face passed to the installed renderer. Methods mirror the TS
/// `SlotRendererHost` contract but use explicit native ownership handles.
#[derive(Clone)]
pub struct SlotRendererHost {
    registry: SlotRegistry,
}

impl SlotRendererHost {
    pub fn subscribe(&self, key: &str, listener: Rc<dyn Fn()>) -> Subscription {
        self.registry.subscribe(key, listener)
    }

    pub fn version(&self, key: &str) -> u64 {
        self.registry.version(key)
    }

    pub fn entries(&self, key: &str) -> Vec<StoredEntry> {
        self.registry.entries(key)
    }

    pub fn entries_of_slot(&self, key: &str) -> Vec<StoredEntry> {
        self.registry.entries_of_slot(key)
    }

    pub fn report_entry_error(
        &self,
        key: &str,
        entry: &StoredEntry,
        error: Rc<dyn Any>,
        abdicate: bool,
    ) {
        self.registry
            .inner
            .borrow_mut()
            .core
            .report_entry_error(key, entry, error, abdicate);
    }

    pub fn report_factory_error(
        &self,
        name: &str,
        registration: StoredFactory,
        error: Rc<dyn Any>,
    ) {
        self.registry
            .inner
            .borrow_mut()
            .core
            .report_factory_error(name, registration, error);
    }

    pub fn spec_of(&self, key: &str) -> Option<core_slots::SlotSpec> {
        self.registry.spec(key)
    }

    pub fn runtime_spec_of(&self, key: &str) -> Option<RuntimeSlotSpec> {
        self.registry.runtime_spec(key)
    }

    pub fn is_live(&self, entry: &StoredEntry) -> bool {
        self.registry.is_live(entry)
    }

    pub fn is_factory_live(&self, definition: &StoredFactory) -> bool {
        self.registry.is_factory_live(definition)
    }

    pub fn root(&self) -> ValueSource<StandardSourceBinding> {
        self.registry.root_source()
    }

    pub fn scope_revision(&self) -> ValueSource<u64> {
        self.registry.scope_revision_source()
    }

    pub fn scope(&self, scope: &str) -> Option<Rc<dyn SlotScopeAdapter>> {
        self.registry.scope_adapter(scope)
    }

    pub fn locale(&self) -> Option<Rc<dyn LocaleFace>> {
        self.registry.locale()
    }

    pub fn entry_inject(&self, entry: &StoredEntry) -> Option<InjectFactory> {
        self.registry
            .entry_runtime(entry.id)
            .and_then(|runtime| runtime.0)
    }

    pub fn entry_children(&self, entry: &StoredEntry) -> BTreeMap<String, RuntimeSlotSpec> {
        self.registry
            .entry_runtime(entry.id)
            .map(|runtime| runtime.1)
            .unwrap_or_default()
    }

    pub fn factory_inject(&self, definition: &StoredFactory) -> Option<InjectFactory> {
        self.registry
            .factory_runtime(definition.id)
            .and_then(|runtime| runtime.0)
    }

    pub fn factory_children(
        &self,
        definition: &StoredFactory,
    ) -> BTreeMap<String, RuntimeSlotSpec> {
        self.registry
            .factory_runtime(definition.id)
            .map(|runtime| runtime.2)
            .unwrap_or_default()
    }

    pub fn subscribe_factory(&self, name: &str, listener: Rc<dyn Fn()>) -> Subscription {
        self.registry.subscribe_factory(name, listener)
    }

    pub fn factory_version(&self, name: &str) -> u64 {
        self.registry.factory_version(name)
    }

    pub fn factory_of(&self, name: &str) -> Option<StoredFactory> {
        self.registry.factory(name)
    }

    /// Resolve the store instance attached to one ordinary entry. The exact
    /// handle must currently be registered; unloaded handles are loud stale state.
    pub fn store_of(
        &self,
        entry: &StoredEntry,
        scope_binding: Option<&ScopedStandardSourceBinding>,
    ) -> Result<Option<Rc<dyn StoreInstance>>, RendererFailure> {
        let Some(store) = entry.store else {
            return Ok(None);
        };
        let core_slots::StoreDecl::Shared(id) = store else {
            return Err(RendererFailure(
                "ordinary entry carried an occurrence store declaration".to_owned(),
            ));
        };
        resolve_shared_store(&self.registry, id, scope_binding).map(Some)
    }

    /// Resolve or create the occurrence-local store for a factory.
    pub fn factory_store_of(
        &self,
        definition: &StoredFactory,
        scope_binding: Option<&ScopedStandardSourceBinding>,
        occurrence: u64,
    ) -> Result<Option<Rc<dyn StoreInstance>>, RendererFailure> {
        if !self.is_factory_live(definition) {
            return Err(RendererFailure(format!(
                "slot factory \"{}\" is not registered",
                definition.name
            )));
        }
        let Some((_, store, _)) = self.registry.factory_runtime(definition.id) else {
            return Err(RendererFailure(format!(
                "slot factory \"{}\" is not registered",
                definition.name
            )));
        };
        let Some(store) = store else { return Ok(None) };
        match store {
            StoreDeclaration::Shared(handle) => {
                resolve_shared_store(&self.registry, handle_id(&handle), scope_binding).map(Some)
            }
            StoreDeclaration::Exclusive(factory) => {
                let scope_key = if definition.scope == SlotScope::Root {
                    "root".to_owned()
                } else {
                    let Some(binding) = scope_binding else {
                        return Err(RendererFailure(format!(
                            "{:?} factory store resolution requires a session id",
                            definition.scope
                        )));
                    };
                    self.registry
                        .bind_store_scope(&binding.key, binding.generation);
                    binding.key.clone()
                };
                let mut inner = self.registry.inner.borrow_mut();
                let axis = inner
                    .factory_stores
                    .entry(definition.id)
                    .or_insert_with(FactoryStoreAxis::default);
                let record = match axis.occurrences.entry(occurrence) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let handle = factory();
                        if handle.has_persistence() {
                            return Err(RendererFailure(format!(
                                "exclusive store for factory \"{}\" cannot declare persistence",
                                definition.name
                            )));
                        }
                        entry.insert(FactoryStoreOccurrence {
                            handle,
                            instances: HashMap::new(),
                            retainers: 0,
                        })
                    }
                };
                if let Some(instance) = record.instances.get(&scope_key) {
                    return Ok(Some(instance.clone()));
                }
                let instance = if definition.scope == SlotScope::Root {
                    record.handle.create(None)
                } else {
                    record.handle.create(Some(&scope_key))
                };
                record.instances.insert(scope_key, instance.clone());
                Ok(Some(instance))
            }
        }
    }

    /// Commit retention of a factory occurrence. Dropping the returned lease is
    /// the native equivalent of the occurrence effect cleanup.
    pub fn retain_factory_occurrence(
        &self,
        definition: &StoredFactory,
        occurrence: u64,
    ) -> FactoryOccurrenceLease {
        let mut active = false;
        if self.is_factory_live(definition)
            && let Some((_, Some(StoreDeclaration::Exclusive(_)), _)) =
                self.registry.factory_runtime(definition.id)
        {
            let mut inner = self.registry.inner.borrow_mut();
            if let Some(axis) = inner.factory_stores.get_mut(&definition.id)
                && let Some(record) = axis.occurrences.get_mut(&occurrence)
            {
                record.retainers += 1;
                axis.mounted.insert(occurrence, ());
                active = true;
            }
        }
        FactoryOccurrenceLease {
            registry: self.registry.clone(),
            definition_id: definition.id,
            occurrence,
            active,
            released: false,
        }
    }

    /// Flush coalesced core notifications at the host event boundary.
    pub fn flush(&self) {
        self.registry.flush();
    }

    /// Reap metadata for entries removed by declaration cascade.
    pub fn reap_dead_entries(&self) {
        self.registry.reap_dead_entries();
    }

    /// Materialize a store instance as the `useStore` selector prop.
    pub fn store_hook(store: &Rc<dyn StoreInstance>) -> ErasedSelectorHook {
        ErasedSelectorHook::new(Rc::new(StoreObservableAdapter {
            store: store.clone(),
        }))
    }
}

struct StoreObservableAdapter {
    store: Rc<dyn StoreInstance>,
}

impl ObservableAny for StoreObservableAdapter {
    fn snapshot_any(&self) -> Rc<dyn Any> {
        self.store.snapshot_any()
    }

    fn subscribe_any(&self, listener: Rc<dyn Fn()>) -> Subscription {
        self.store.subscribe(listener)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn resolve_shared_store(
    registry: &SlotRegistry,
    id: u64,
    scope_binding: Option<&ScopedStandardSourceBinding>,
) -> Result<Rc<dyn StoreInstance>, RendererFailure> {
    let mut inner = registry.inner.borrow_mut();
    let Some(record) = inner.stores.get_mut(&id) else {
        return Err(RendererFailure(
            "store handle is not registered (entry unloaded, or the handle never went through register)"
                .to_owned(),
        ));
    };
    let key = if record.scope == SlotScope::Root {
        "root".to_owned()
    } else {
        let Some(binding) = scope_binding else {
            return Err(RendererFailure(format!(
                "{:?} store resolution requires a session id",
                record.scope
            )));
        };
        binding.key.clone()
    };
    if record.scope != SlotScope::Root
        && let Some(binding) = scope_binding
    {
        // Drop the borrow before recursively entering the registry facade.
        let key = binding.key.clone();
        let generation = binding.generation;
        drop(inner);
        registry.bind_store_scope(&key, generation);
        inner = registry.inner.borrow_mut();
    }
    let Some(record) = inner.stores.get_mut(&id) else {
        return Err(RendererFailure(
            "store handle is not registered (entry unloaded, or the handle never went through register)"
                .to_owned(),
        ));
    };
    if let Some(instance) = record.instances.get(&key) {
        return Ok(instance.clone());
    }
    let instance = if record.scope == SlotScope::Root {
        record.handle.create(None)
    } else {
        record.handle.create(Some(&key))
    };
    record.instances.insert(key, instance.clone());
    Ok(instance)
}

/// One-shot injection effect collection.
pub struct InjectionEffect {
    disposers: Vec<Box<dyn FnOnce()>>,
}

impl InjectionEffect {
    pub fn none() -> Self {
        Self { disposers: vec![] }
    }

    pub fn one(disposer: impl FnOnce() + 'static) -> Self {
        Self {
            disposers: vec![Box::new(disposer)],
        }
    }

    pub fn many(disposers: Vec<Box<dyn FnOnce()>>) -> Self {
        Self { disposers }
    }

    pub fn dispose(self) {
        for disposer in self.disposers.into_iter().rev() {
            disposer();
        }
    }
}

/// Active declaration-injection controller.
pub struct InjectionHandle {
    key: String,
    stopped: Rc<Cell<bool>>,
    active: Rc<RefCell<Option<InjectionEffect>>>,
    subscription: Option<Subscription>,
}

impl InjectionHandle {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn dispose(&mut self) {
        if self.stopped.replace(true) {
            return;
        }
        self.subscription.take();
        if let Some(effect) = self.active.borrow_mut().take() {
            effect.dispose();
        }
    }
}

impl Drop for InjectionHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct RegistrationHandle {
    registry: SlotRegistry,
    registration: SlotRegistration,
    disposed: bool,
}

impl RegistrationHandle {
    pub fn registration(&self) -> &SlotRegistration {
        &self.registration
    }

    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        let handle = {
            let mut inner = self.registry.inner.borrow_mut();
            inner.core.dispose(&self.registration);
            inner
                .entries
                .get(&self.registration.entry_id)
                .and_then(|runtime| runtime.store_handle.clone())
        };
        {
            let mut inner = self.registry.inner.borrow_mut();
            inner.entries.remove(&self.registration.entry_id);
            if let Some(handle) = handle {
                release_store(&mut inner.stores, &handle);
            }
        }
        self.registry.reap_dead_entries();
    }
}

impl Drop for RegistrationHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct FactoryRegistrationHandle {
    registry: SlotRegistry,
    registration: FactoryRegistration,
    disposed: bool,
}

impl FactoryRegistrationHandle {
    pub fn registration(&self) -> &FactoryRegistration {
        &self.registration
    }

    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        let (definition_id, shared) = {
            let mut inner = self.registry.inner.borrow_mut();
            let definition = inner.core.factory(&self.registration.name);
            let runtime = definition
                .as_ref()
                .and_then(|definition| inner.factories.get(&definition.id));
            let shared = runtime.and_then(|runtime| match runtime.store.as_ref() {
                Some(StoreDeclaration::Shared(handle)) => Some(handle.clone()),
                _ => None,
            });
            inner.core.dispose_factory(&self.registration);
            (definition.map(|definition| definition.id), shared)
        };
        {
            let mut inner = self.registry.inner.borrow_mut();
            if let Some(id) = definition_id {
                inner.factories.remove(&id);
                inner.factory_stores.remove(&id);
            }
            if let Some(handle) = shared {
                release_store(&mut inner.stores, &handle);
            }
        }
        self.registry.reap_dead_entries();
    }
}

impl Drop for FactoryRegistrationHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct RendererInstallHandle {
    registry: SlotRegistry,
    renderer: Rc<dyn InstalledRenderer>,
    released: bool,
}

impl RendererInstallHandle {
    pub fn dispose(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let mut inner = self.registry.inner.borrow_mut();
        if inner
            .renderer
            .as_ref()
            .is_some_and(|installed| Rc::ptr_eq(installed, &self.renderer))
        {
            inner.renderer = None;
        }
    }
}

impl Drop for RendererInstallHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct LocaleInstallHandle {
    registry: SlotRegistry,
    face: Rc<dyn LocaleFace>,
    released: bool,
}

impl LocaleInstallHandle {
    pub fn dispose(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let mut inner = self.registry.inner.borrow_mut();
        if inner
            .locale
            .as_ref()
            .is_some_and(|installed| Rc::ptr_eq(installed, &self.face))
        {
            inner.locale = None;
        }
    }
}

impl Drop for LocaleInstallHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct ScopeInstallHandle {
    registry: SlotRegistry,
    scope: &'static str,
    adapter: Rc<dyn SlotScopeAdapter>,
    released: bool,
}

impl ScopeInstallHandle {
    pub fn dispose(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let remove = {
            let mut inner = self.registry.inner.borrow_mut();
            if inner
                .scopes
                .get(self.scope)
                .is_some_and(|installed| Rc::ptr_eq(installed, &self.adapter))
            {
                inner.scopes.remove(self.scope);
                true
            } else {
                false
            }
        };
        if remove {
            self.registry
                .scope_revision
                .replace(|revision| revision + 1);
        }
    }
}

impl Drop for ScopeInstallHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct RootContributionHandle {
    registry: SlotRegistry,
    contribution: RootContribution,
    released: bool,
}

impl RootContributionHandle {
    pub fn dispose(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let binding = {
            let mut inner = self.registry.inner.borrow_mut();
            if let Some(index) = inner
                .root_contributions
                .iter()
                .position(|candidate| root_contribution_eq(candidate, &self.contribution))
            {
                inner.root_contributions.remove(index);
            }
            rebuild_root_binding(&inner.root_contributions)
        };
        if let Ok(binding) = binding {
            self.registry.root_binding.set(binding);
        }
    }
}

impl Drop for RootContributionHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn root_contribution_eq(left: &RootContribution, right: &RootContribution) -> bool {
    left.identity == right.identity
}

pub struct FactoryOccurrenceLease {
    registry: SlotRegistry,
    definition_id: u64,
    occurrence: u64,
    active: bool,
    released: bool,
}

impl FactoryOccurrenceLease {
    pub fn dispose(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if !self.active {
            return;
        }
        let mut inner = self.registry.inner.borrow_mut();
        if let Some(axis) = inner.factory_stores.get_mut(&self.definition_id)
            && let Some(record) = axis.occurrences.get_mut(&self.occurrence)
        {
            record.retainers = record.retainers.saturating_sub(1);
            if record.retainers == 0 {
                axis.mounted.remove(&self.occurrence);
            }
        }
    }
}

impl Drop for FactoryOccurrenceLease {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestStoreHandle;
    impl StoreHandle for TestStoreHandle {
        fn has_persistence(&self) -> bool {
            false
        }
        fn create(&self, _scope_key: Option<&str>) -> Rc<dyn StoreInstance> {
            Rc::new(TestStoreInstance)
        }
    }

    struct TestStoreInstance;
    impl StoreInstance for TestStoreInstance {
        fn snapshot_any(&self) -> Rc<dyn Any> {
            Rc::new(())
        }
        fn subscribe(&self, _listener: Rc<dyn Fn()>) -> Subscription {
            Subscription::new(|| {})
        }
        fn actions(&self) -> Rc<dyn Any> {
            Rc::new(())
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn duplicate_root_hook_fails_atomically() {
        let registry = SlotRegistry::default();
        let mut contribution = RootContribution::default();
        contribution
            .hooks
            .insert("session".into(), Rc::new(TestStoreInstance));
        contribution.props.insert("useSession".into(), Rc::new(()));
        assert!(registry.provide_root(contribution).is_err());
        assert!(registry.root_binding.snapshot().hooks.is_empty());
    }

    #[test]
    fn store_instances_are_per_scope_and_released_on_rebind() {
        let registry = SlotRegistry::default();
        let mut parent = EntryOptions::new("root");
        parent.children.insert(
            "test.store".into(),
            RuntimeSlotSpec::new(SlotKind::Single, SlotScope::Session),
        );
        let _parent = registry.register(parent, Rc::new("parent")).unwrap();
        let mut entry = EntryOptions::new("test.store");
        entry.store = Some(StoreDeclaration::Shared(Rc::new(TestStoreHandle)));
        let handle = registry.register(entry, Rc::new("entry")).unwrap();
        let entry = registry.entries("test.store")[0].clone();
        let host = registry.host();
        let binding = ScopedStandardSourceBinding {
            key: "s1".into(),
            generation: 1,
            binding: StandardSourceBinding::default(),
        };
        let first = host.store_of(&entry, Some(&binding)).unwrap().unwrap();
        let again = host.store_of(&entry, Some(&binding)).unwrap().unwrap();
        assert!(Rc::ptr_eq(&first, &again));
        registry.bind_store_scope("s1", 2);
        let rebound = host.store_of(&entry, Some(&binding)).unwrap().unwrap();
        assert!(!Rc::ptr_eq(&first, &rebound));
        drop(handle);
    }
}
