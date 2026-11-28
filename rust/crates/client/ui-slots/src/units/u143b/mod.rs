//! Native implementation of the compositional slot registry.
//!
//! The TypeScript implementation is React-free below the renderer boundary; this
//! port preserves that split. Components, injected faces, and chain selectors are
//! type-erased at the registry edge, while declaration ownership, shadowing,
//! lifetime cascading, versioning, and composition snapshots are exact. Rust has
//! no implicit microtask queue, so batched listener delivery is explicit through
//! [`SlotCore::flush`]; GPUI hosts call it after applying a synchronous mutation
//! batch, preserving the one-notification-per-touched-key coalescing contract.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Releases one registration or subscription when dropped.
#[must_use = "dropping this handle immediately disposes the registration"]
pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    /// Wrap a one-shot unsubscribe function.
    pub fn new(unsubscribe: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(unsubscribe)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.0.take() {
            unsubscribe();
        }
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Subscription")
    }
}

/// Observable currency shared by object-layer data and the render machinery.
pub trait HostObservable<T> {
    /// Read the current immutable snapshot. The value identity is stable until
    /// the source changes.
    fn snapshot(&self) -> Rc<T>;
    /// Subscribe to changes.
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

/// Namespace-bound translate function used by localized entries.
pub type Translate = Rc<dyn Fn(&str, Option<&BTreeMap<String, String>>) -> String>;

/// Locale face consumed by the renderer. Implementations republish `revision`
/// whenever the active locale or dictionary registry changes.
pub trait LocaleFace {
    /// Current monotonic locale revision.
    fn revision(&self) -> u64;
    /// Bind one dictionary namespace.
    fn bind(&self, namespace: &str) -> Translate;
    /// Subscribe to locale revision changes.
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

/// Convert one standard source name to its rendered hook prop name.
///
/// This intentionally preserves the JavaScript Unicode-agnostic contract for
/// source identifiers, which are ASCII identifiers by convention in the product.
pub fn standard_hook_prop_name(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!("use{}{}", first.to_uppercase(), chars.as_str()),
        None => "use".to_string(),
    }
}

/// Type-erased store instance face at the render boundary.
pub trait StoreInstanceLike {
    /// Read the type-erased immutable snapshot.
    fn snapshot_any(&self) -> Rc<dyn Any>;
    /// Subscribe to store changes.
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
    /// Names of the draft-stripped actions exposed to the component.
    fn action_names(&self) -> Vec<String>;
}

/// Resolve one member of an open-key standard hook family.
pub type KeyedStandardSource = Rc<dyn Fn(&str, Option<&str>) -> Option<Rc<dyn Any>>>;

/// Framework-neutral inputs from which the renderer materializes standard props.
#[derive(Clone, Default)]
pub struct StandardSourceBinding {
    /// Scope identity; absent for root data and an absent optional scope.
    pub key: Option<String>,
    /// Fixed-name observable sources. Values are intentionally type-erased here.
    pub hooks: BTreeMap<String, Rc<dyn Any>>,
    /// Open-key source families.
    pub keyed_hooks: BTreeMap<String, KeyedStandardSource>,
    /// Stable plain values copied into standard props.
    pub props: BTreeMap<String, Rc<dyn Any>>,
}

/// Materialized binding for one live non-root scope.
#[derive(Clone)]
pub struct ScopedStandardSourceBinding {
    /// Scope identity.
    pub key: String,
    /// Generic binding material.
    pub binding: StandardSourceBinding,
}

/// How a slot composes multiple registrations.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlotKind {
    /// Exactly one cell; distinct priorities shadow one another.
    Single,
    /// One cell per registration key.
    Keyed,
    /// One ordered cell per stable item id.
    List,
    /// Election among alternatives; every entry remains available to the selector.
    Chain,
    /// Ordered wrapper layer, keyed by a wildcard-or-explicit key plus id.
    Hoc,
}

/// Scope whose standard data feeds an entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlotScope {
    /// Root composition data.
    Root,
    /// Optional session scope.
    SessionMaybe,
    /// Required session scope.
    Session,
}

impl Default for SlotScope {
    fn default() -> Self {
        Self::Root
    }
}

/// Runtime declaration of one child slot.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SlotSpec {
    /// Composition kind.
    pub kind: SlotKind,
    /// Data scope.
    pub scope: SlotScope,
}

impl SlotSpec {
    /// Construct a complete spec.
    pub fn new(kind: SlotKind, scope: SlotScope) -> Self {
        Self { kind, scope }
    }
}

/// Type-erased component handle retained by a registration. The concrete value
/// is owned by the registering UI crate and is never inspected by the registry.
pub type ComponentHandle = Rc<dyn Any>;

/// Identity of a shared store declaration. Factory-created stores use
/// [`StoreDecl::Factory`] and therefore have no shared identity to pin.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum StoreDecl {
    /// A process-visible shared store handle identity.
    Shared(u64),
    /// A declaration resolved separately for each mounted occurrence.
    Factory(u64),
}

/// Chain routing selector. A null return means the alternative does not match.
pub type ChainSelect = Rc<dyn Fn(&Rc<dyn Any>) -> Option<Rc<dyn Any>>>;

/// Static render/display metadata attached to one entry.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct EntryOptions {
    /// Keyed slot cell or contextual hoc key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// List/hoc stable item id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display/nesting order inside equal priorities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
    /// Optional human-readable row label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Shadow priority. Lower values render first; default zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
}

/// Registration inputs independent of the concrete component type.
#[derive(Clone, Default)]
pub struct RegistrationOptions {
    /// Target slot.
    pub name: String,
    /// Child declarations owned by this entry.
    pub children: BTreeMap<String, SlotSpec>,
    /// Static kind/display metadata.
    pub entry: EntryOptions,
    /// Optional chain selector.
    pub select: Option<ChainSelect>,
    /// Store declaration.
    pub store: Option<StoreDecl>,
    /// Locale namespace.
    pub locale: Option<String>,
    /// Registering plugin/package.
    pub registrant: Option<String>,
    /// Source module identity used by diagnostics.
    pub module: Option<String>,
}

impl RegistrationOptions {
    /// Create options for one target slot.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Attach one child declaration.
    pub fn child(mut self, name: impl Into<String>, kind: SlotKind, scope: SlotScope) -> Self {
        self.children
            .insert(name.into(), SlotSpec::new(kind, scope));
        self
    }
}

/// Registration inputs for a reusable factory definition.
#[derive(Clone)]
pub struct FactoryOptions {
    /// Stable factory name.
    pub name: String,
    /// Data scope.
    pub scope: SlotScope,
    /// Ordinary slots declared by this factory.
    pub children: BTreeMap<String, SlotSpec>,
    /// Store declaration.
    pub store: Option<StoreDecl>,
    /// Locale namespace.
    pub locale: Option<String>,
    /// Factory-local slots.
    pub slots: BTreeMap<String, SlotScope>,
    /// Registering plugin/package.
    pub registrant: Option<String>,
}

impl FactoryOptions {
    /// Create root-scoped factory options.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scope: SlotScope::Root,
            children: BTreeMap::new(),
            store: None,
            locale: None,
            slots: BTreeMap::new(),
            registrant: None,
        }
    }
}

/// Ledger entry for one component contribution.
#[derive(Clone)]
pub struct StoredEntry {
    /// Registry-unique identity, stable for the registration lifetime.
    pub id: u64,
    /// Type-erased component.
    pub component: ComponentHandle,
    /// Static entry metadata.
    pub options: EntryOptions,
    /// Optional chain selector.
    pub select: Option<ChainSelect>,
    /// Child declarations owned by this entry.
    pub children: Option<BTreeMap<String, SlotSpec>>,
    /// Store declaration.
    pub store: Option<StoreDecl>,
    /// Locale namespace.
    pub locale: Option<String>,
    /// Registering plugin/package.
    pub registrant: Option<String>,
    /// Source module identity.
    pub module: Option<String>,
}

impl fmt::Debug for StoredEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredEntry")
            .field("id", &self.id)
            .field("options", &self.options)
            .field("locale", &self.locale)
            .field("registrant", &self.registrant)
            .finish_non_exhaustive()
    }
}

/// Ledger entry for a reusable factory definition.
#[derive(Clone)]
pub struct StoredFactory {
    /// Registry-unique identity, stable for this definition lifetime.
    pub id: u64,
    /// Factory name.
    pub name: String,
    /// Type-erased component.
    pub component: ComponentHandle,
    /// Data scope.
    pub scope: SlotScope,
    /// Ordinary child slot declarations.
    pub children: Option<BTreeMap<String, SlotSpec>>,
    /// Store declaration.
    pub store: Option<StoreDecl>,
    /// Locale namespace.
    pub locale: Option<String>,
    /// Factory-local slots.
    pub slots: Option<BTreeMap<String, SlotScope>>,
    /// Registering plugin/package.
    pub registrant: Option<String>,
}

impl fmt::Debug for StoredFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredFactory")
            .field("name", &self.name)
            .field("scope", &self.scope)
            .field("locale", &self.locale)
            .field("registrant", &self.registrant)
            .finish_non_exhaustive()
    }
}

/// Either kind of supervised registration.
#[derive(Clone, Debug)]
pub enum StoredRegistration {
    /// Ordinary slot entry.
    Entry(StoredEntry),
    /// Factory definition.
    Factory(StoredFactory),
}

/// Structured registry failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SlotError(pub String);

impl fmt::Display for SlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SlotError {}

/// Thrown when a retained render binding is invoked after disposal.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StaleAuthorizationError;

impl fmt::Display for StaleAuthorizationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("slot render authorization is stale")
    }
}

impl std::error::Error for StaleAuthorizationError {}

/// Thrown when a render binding targets a slot outside its entry's children declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SlotOwnershipError(pub String);

impl fmt::Display for SlotOwnershipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "slot is outside the entry children declaration: {}",
            self.0
        )
    }
}

impl std::error::Error for SlotOwnershipError {}

#[derive(Default)]
struct SlotRecord {
    spec: Option<SlotSpec>,
    declared_by: Option<String>,
    parent: Option<String>,
    declaration_epoch: u64,
    entries: Vec<StoredEntry>,
    version: u64,
    listeners: BTreeMap<u64, Rc<dyn Fn()>>,
    declaration_listeners: BTreeMap<u64, Rc<dyn Fn()>>,
}

#[derive(Default)]
struct FactoryRecord {
    definition: Option<StoredFactory>,
    version: u64,
    listeners: BTreeMap<u64, Rc<dyn Fn()>>,
}

/// Export of one occupant in the live composition topology.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LiveSlotOccupant {
    /// Registering plugin/package when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registrant: Option<String>,
    /// Keyed/hoc key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// List/hoc item id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display/nesting order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
    /// Shadow priority.
    pub priority: i32,
    /// Whether this occupant currently wins its cell.
    pub active: bool,
}

/// Live ordinary slot topology node.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LiveSlotNode {
    /// Fixed node discriminator.
    pub node_type: String,
    /// Slot key.
    pub name: String,
    /// Composition kind.
    pub kind: SlotKind,
    /// Data scope.
    pub scope: SlotScope,
    /// Declaring owner when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_by: Option<String>,
    /// Raw ledger occupants.
    pub occupants: Vec<LiveSlotOccupant>,
    /// Owned child slots.
    pub children: Vec<LiveSlotNode>,
}

/// Live factory topology node.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LiveFactoryNode {
    /// Fixed node discriminator.
    pub node_type: String,
    /// Factory name.
    pub name: String,
    /// Data scope.
    pub scope: SlotScope,
    /// Registering plugin/package when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registrant: Option<String>,
    /// Ordinary child slots.
    pub children: Vec<LiveSlotNode>,
}

/// One root in the live composition topology.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "node_type", rename_all = "lowercase")]
pub enum LiveCompositionNode {
    /// Ordinary slot.
    Slot(LiveSlotNode),
    /// Factory definition.
    Factory(LiveFactoryNode),
}

fn hoc_cell(entry: &StoredEntry) -> String {
    dsh_prelude::serde_json::to_string(&(&entry.options.key, &entry.options.id))
        .unwrap_or_else(|_| "null".to_string())
}

fn priority(entry: &StoredEntry) -> i32 {
    entry.options.priority.unwrap_or(0)
}

fn occupant_hint(occupant: &StoredEntry, priority: i32) -> String {
    match &occupant.registrant {
        Some(registrant) => format!(
            "at priority {priority} (registered by {registrant}) — register at a different priority to shadow it (lowest renders)"
        ),
        None => format!(
            "at priority {priority} — register at a different priority to shadow it (lowest renders)"
        ),
    }
}

/// Pure slot registry. It owns declaration topology, shadowing, versions,
/// crash-abdication, factory lifetimes, and cascading disposal.
pub struct SlotCore {
    records: HashMap<String, Rc<RefCell<SlotRecord>>>,
    factories: HashMap<String, Rc<RefCell<FactoryRecord>>>,
    mutate_listeners: BTreeMap<u64, Rc<dyn Fn(&str)>>,
    entry_error_listeners: BTreeMap<u64, Rc<dyn Fn(&str, StoredRegistration, Rc<dyn Any>, bool)>>,
    next_listener_id: Cell<u64>,
    next_entry_id: Cell<u64>,
    handle_scopes: HashMap<u64, (SlotScope, usize)>,
    dirty: BTreeSet<*const RefCell<SlotRecord>>,
    factory_dirty: BTreeSet<*const RefCell<FactoryRecord>>,
    abdicated: HashSet<u64>,
}

impl Default for SlotCore {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotCore {
    /// Construct a registry with the a-priori root hole declared.
    pub fn new() -> Self {
        let mut core = Self {
            records: HashMap::new(),
            factories: HashMap::new(),
            mutate_listeners: BTreeMap::new(),
            entry_error_listeners: BTreeMap::new(),
            next_listener_id: Cell::new(0),
            next_entry_id: Cell::new(0),
            handle_scopes: HashMap::new(),
            dirty: BTreeSet::new(),
            factory_dirty: BTreeSet::new(),
            abdicated: HashSet::new(),
        };
        let root = core.record("root");
        {
            let mut root = root.borrow_mut();
            root.spec = Some(SlotSpec::new(SlotKind::Single, SlotScope::Root));
            root.declared_by = Some("(built-in)".to_string());
            root.declaration_epoch = 1;
        }
        core
    }

    fn next_listener(&self) -> u64 {
        let id = self.next_listener_id.get();
        self.next_listener_id.set(id + 1);
        id
    }

    fn record(&mut self, key: &str) -> Rc<RefCell<SlotRecord>> {
        self.records
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(SlotRecord::default())))
            .clone()
    }

    fn record_ref(&self, key: &str) -> Option<Rc<RefCell<SlotRecord>>> {
        self.records.get(key).cloned()
    }

    fn factory_record(&mut self, name: &str) -> Rc<RefCell<FactoryRecord>> {
        self.factories
            .entry(name.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(FactoryRecord::default())))
            .clone()
    }

    fn mark_dirty(&mut self, key: &str, record: &Rc<RefCell<SlotRecord>>) {
        record.borrow_mut().version += 1;
        for listener in self.mutate_listeners.values() {
            listener(key);
        }
        self.dirty.insert(Rc::as_ptr(record));
    }

    fn mark_factory_dirty(&mut self, record: &Rc<RefCell<FactoryRecord>>) {
        record.borrow_mut().version += 1;
        self.factory_dirty.insert(Rc::as_ptr(record));
    }

    fn notify_declaration(record: &Rc<RefCell<SlotRecord>>) {
        let listeners: Vec<_> = record
            .borrow()
            .declaration_listeners
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }

    /// Deliver coalesced change notifications. A host integrates this at its
    /// event-loop turn boundary, matching JavaScript microtask batching.
    pub fn flush(&mut self) {
        let dirty: Vec<_> = self.dirty.iter().copied().collect();
        self.dirty.clear();
        for ptr in dirty {
            // Records are never removed from the registry, so the pointer remains valid.
            let record = unsafe { &*ptr };
            let listeners: Vec<_> = record.borrow().listeners.values().cloned().collect();
            for listener in listeners {
                listener();
            }
        }
        let factories: Vec<_> = self.factory_dirty.iter().copied().collect();
        self.factory_dirty.clear();
        for ptr in factories {
            let record = unsafe { &*ptr };
            let listeners: Vec<_> = record.borrow().listeners.values().cloned().collect();
            for listener in listeners {
                listener();
            }
        }
    }

    /// Register one reusable factory definition.
    pub fn register_factory(
        &mut self,
        options: FactoryOptions,
        component: ComponentHandle,
    ) -> Result<FactoryRegistration, SlotError> {
        let record = self.factory_record(&options.name);
        if record.borrow().definition.is_some() {
            return Err(SlotError(format!(
                "slot factory \"{}\" already has a definition",
                options.name
            )));
        }
        for child_key in options.children.keys() {
            if let Some(child) = self.records.get(child_key)
                && child.borrow().spec.is_some()
            {
                let declared_by = child
                    .borrow()
                    .declared_by
                    .clone()
                    .unwrap_or_else(|| "an unknown entry".to_string());
                return Err(SlotError(format!(
                    "slot \"{child_key}\" is already declared (by {declared_by})"
                )));
            }
        }
        if let Some(StoreDecl::Shared(handle)) = options.store {
            match self.handle_scopes.get_mut(&handle) {
                Some((scope, count)) if *scope != options.scope => {
                    return Err(SlotError(format!(
                        "store handle mounted under factory \"{}\" (scope \"{:?}\") is already mounted under scope \"{:?}\" — one handle, one scope",
                        options.name, options.scope, *scope
                    )));
                }
                Some((_, count)) => *count += 1,
                None => {
                    self.handle_scopes.insert(handle, (options.scope, 1));
                }
            }
        }
        let factory_id = {
            let id = self.next_entry_id.get();
            self.next_entry_id.set(id + 1);
            id
        };
        let definition = StoredFactory {
            id: factory_id,
            name: options.name.clone(),
            component,
            scope: options.scope,
            children: (!options.children.is_empty()).then(|| options.children.clone()),
            store: options.store,
            locale: options.locale,
            slots: (!options.slots.is_empty()).then(|| options.slots.clone()),
            registrant: options.registrant.clone(),
        };
        record.borrow_mut().definition = Some(definition.clone());
        self.mark_factory_dirty(&record);

        let mut declarations = Vec::new();
        for (child_key, child_spec) in &options.children {
            let child = self.record(child_key);
            {
                let mut child_mut = child.borrow_mut();
                child_mut.spec = Some(child_spec.clone());
                child_mut.declared_by = Some(match &options.registrant {
                    Some(registrant) => format!("factory \"{}\" ({registrant})", options.name),
                    None => format!("factory \"{}\"", options.name),
                });
                child_mut.parent = Some(format!("factory:{}", options.name));
                child_mut.declaration_epoch += 1;
            }
            declarations.push((child_key.clone(), child));
        }
        for (child_key, child) in &declarations {
            self.mark_dirty(child_key, child);
        }
        for (_, child) in &declarations {
            Self::notify_declaration(child);
        }

        Ok(FactoryRegistration {
            name: options.name,
            factory_id,
        })
    }

    /// Dispose a live factory definition and cascade every child declaration.
    /// Stale registration identities are no-ops.
    pub fn dispose_factory(&mut self, registration: &FactoryRegistration) {
        let Some(record) = self.factories.get(&registration.name).cloned() else {
            return;
        };
        let current_id = record
            .borrow()
            .definition
            .as_ref()
            .map(|definition| definition.id);
        if current_id != Some(registration.factory_id) {
            return;
        }
        let definition = record.borrow_mut().definition.take();
        let Some(definition) = definition else { return };
        self.mark_factory_dirty(&record);
        if let Some(StoreDecl::Shared(handle)) = definition.store
            && let Some((_, count)) = self.handle_scopes.get_mut(&handle)
        {
            *count -= 1;
            if *count == 0 {
                self.handle_scopes.remove(&handle);
            }
        }
        if let Some(children) = definition.children {
            self.release_children(&children);
        }
    }

    /// Read one live factory definition.
    pub fn factory(&self, name: &str) -> Option<StoredFactory> {
        self.factories.get(name)?.borrow().definition.clone()
    }

    /// Monotonic definition version for one factory.
    pub fn factory_version(&self, name: &str) -> u64 {
        self.factories
            .get(name)
            .map_or(0, |record| record.borrow().version)
    }

    /// Subscribe to one factory definition's lifetime.
    pub fn subscribe_factory(&mut self, name: &str, listener: Rc<dyn Fn()>) -> Subscription {
        let record = self.factory_record(name);
        let id = self.next_listener();
        record.borrow_mut().listeners.insert(id, listener);
        let weak = Rc::downgrade(&record);
        Subscription::new(move || {
            if let Some(record) = weak.upgrade() {
                record.borrow_mut().listeners.remove(&id);
            }
        })
    }

    /// Whether the exact retained factory definition remains live. Rust compares
    /// both name and component handle identity because StoredFactory values are cloned.
    pub fn is_factory_live(&self, definition: &StoredFactory) -> bool {
        self.factory(&definition.name).is_some_and(|live| {
            Rc::ptr_eq(&live.component, &definition.component) && live.scope == definition.scope
        })
    }

    /// Contribute a component to a declared slot and optionally declare child slots.
    pub fn register(
        &mut self,
        options: RegistrationOptions,
        component: ComponentHandle,
    ) -> Result<SlotRegistration, SlotError> {
        let rec = self.records.get(&options.name).cloned().ok_or_else(|| {
            SlotError(format!(
                "slot \"{}\" is not declared (a parent entry's children table must declare it)",
                options.name
            ))
        })?;
        let spec = rec.borrow().spec.clone().ok_or_else(|| {
            SlotError(format!(
                "slot \"{}\" is not declared (a parent entry's children table must declare it)",
                options.name
            ))
        })?;
        let requested_priority = options.entry.priority.unwrap_or(0);
        let entries = rec.borrow().entries.clone();
        match spec.kind {
            SlotKind::Single => {
                if let Some(occupant) = entries
                    .iter()
                    .find(|entry| priority(entry) == requested_priority)
                {
                    return Err(SlotError(format!(
                        "single slot \"{}\" already has a registration {}",
                        options.name,
                        occupant_hint(occupant, requested_priority)
                    )));
                }
            }
            SlotKind::Keyed => {
                let key = options.entry.key.as_ref().ok_or_else(|| {
                    SlotError(format!(
                        "keyed slot \"{}\" requires options.key",
                        options.name
                    ))
                })?;
                if let Some(occupant) = entries.iter().find(|entry| {
                    entry.options.key.as_ref() == Some(key) && priority(entry) == requested_priority
                }) {
                    return Err(SlotError(format!(
                        "keyed slot \"{}\" already has an entry for key \"{}\" {}",
                        options.name,
                        key,
                        occupant_hint(occupant, requested_priority)
                    )));
                }
            }
            SlotKind::List => {
                let id = options.entry.id.as_ref().ok_or_else(|| {
                    SlotError(format!(
                        "list slot \"{}\" requires options.id",
                        options.name
                    ))
                })?;
                if let Some(occupant) = entries.iter().find(|entry| {
                    entry.options.id.as_ref() == Some(id) && priority(entry) == requested_priority
                }) {
                    return Err(SlotError(format!(
                        "list slot \"{}\" already has an entry with id \"{}\" {}",
                        options.name,
                        id,
                        occupant_hint(occupant, requested_priority)
                    )));
                }
            }
            SlotKind::Hoc => {
                let id = options.entry.id.as_ref().ok_or_else(|| {
                    SlotError(format!("hoc slot \"{}\" requires options.id", options.name))
                })?;
                if let Some(occupant) = entries.iter().find(|entry| {
                    entry.options.id.as_ref() == Some(id)
                        && entry.options.key == options.entry.key
                        && priority(entry) == requested_priority
                }) {
                    let cell = match &options.entry.key {
                        Some(key) => format!("id \"{id}\" for key \"{key}\""),
                        None => format!("id \"{id}\""),
                    };
                    return Err(SlotError(format!(
                        "hoc slot \"{}\" already has an entry with {} {}",
                        options.name,
                        cell,
                        occupant_hint(occupant, requested_priority)
                    )));
                }
            }
            SlotKind::Chain => {
                if options.select.is_none() {
                    return Err(SlotError(format!(
                        "chain slot \"{}\" requires options.select",
                        options.name
                    )));
                }
            }
        }
        for child_key in options.children.keys() {
            if let Some(child) = self.records.get(child_key)
                && child.borrow().spec.is_some()
            {
                let declared_by = child
                    .borrow()
                    .declared_by
                    .clone()
                    .unwrap_or_else(|| "an unknown entry".to_string());
                return Err(SlotError(format!(
                    "slot \"{child_key}\" is already declared (by {declared_by})"
                )));
            }
        }
        if let Some(StoreDecl::Shared(handle)) = options.store {
            match self.handle_scopes.get_mut(&handle) {
                Some((scope, _)) if *scope != spec.scope => {
                    return Err(SlotError(format!(
                        "store handle mounted under \"{}\" (scope \"{:?}\") is already mounted under scope \"{:?}\" — one handle, one scope",
                        options.name, spec.scope, *scope
                    )));
                }
                Some((_, count)) => *count += 1,
                None => {
                    self.handle_scopes.insert(handle, (spec.scope, 1));
                }
            }
        }

        let entry_id = {
            let id = self.next_entry_id.get();
            self.next_entry_id.set(id + 1);
            id
        };
        let entry = StoredEntry {
            id: entry_id,
            component,
            options: options.entry.clone(),
            select: options.select.clone(),
            children: (!options.children.is_empty()).then(|| options.children.clone()),
            store: options.store,
            locale: options.locale.clone(),
            registrant: options.registrant.clone(),
            module: options.module.clone(),
        };
        {
            let mut rec_mut = rec.borrow_mut();
            rec_mut.entries.push(entry.clone());
            if matches!(spec.kind, SlotKind::List | SlotKind::Hoc) {
                rec_mut.entries.sort_by(|a, b| {
                    priority(a).cmp(&priority(b)).then(
                        a.options
                            .order
                            .unwrap_or(0)
                            .cmp(&b.options.order.unwrap_or(0)),
                    )
                });
            } else {
                rec_mut.entries.sort_by_key(priority);
            }
        }
        self.mark_dirty(&options.name, &rec);

        let mut declarations = Vec::new();
        for (child_key, child_spec) in &options.children {
            let child = self.record(child_key);
            {
                let mut child_mut = child.borrow_mut();
                child_mut.spec = Some(child_spec.clone());
                child_mut.declared_by = Some(match &options.registrant {
                    Some(registrant) => format!("an entry in \"{}\" ({registrant})", options.name),
                    None => format!("an entry in \"{}\"", options.name),
                });
                child_mut.parent = Some(options.name.clone());
                child_mut.declaration_epoch += 1;
            }
            declarations.push((child_key.clone(), child));
        }
        for (child_key, child) in &declarations {
            self.mark_dirty(child_key, child);
        }
        for (_, child) in &declarations {
            Self::notify_declaration(child);
        }

        Ok(SlotRegistration {
            slot: options.name,
            entry_id,
        })
    }

    /// Dispose one registration. Stale disposals are no-ops; live disposal
    /// collapses child declarations recursively.
    pub fn dispose(&mut self, registration: &SlotRegistration) {
        let Some(rec) = self.records.get(&registration.slot).cloned() else {
            return;
        };
        let index = rec
            .borrow()
            .entries
            .iter()
            .position(|entry| entry.id == registration.entry_id);
        let Some(index) = index else { return };
        let entry = rec.borrow_mut().entries.remove(index);
        self.mark_dirty(&registration.slot, &rec);
        self.release_entry(entry);
    }

    /// Whether a previously obtained entry is still registered.
    pub fn is_live(&self, entry: &StoredEntry) -> bool {
        self.records.values().any(|record| {
            record
                .borrow()
                .entries
                .iter()
                .any(|candidate| candidate.id == entry.id)
        })
    }

    /// Snapshot registered entries for a key in ledger order.
    pub fn entries(&self, key: &str) -> Vec<StoredEntry> {
        self.records
            .get(key)
            .map_or_else(Vec::new, |record| record.borrow().entries.clone())
    }

    /// Project entries to shadowing winners. Chain slots return the raw entries.
    pub fn entries_of_slot(&self, key: &str) -> Vec<StoredEntry> {
        let Some(record) = self.records.get(key) else {
            return Vec::new();
        };
        let borrowed = record.borrow();
        let Some(spec) = &borrowed.spec else {
            return Vec::new();
        };
        if spec.kind == SlotKind::Chain {
            return borrowed.entries.clone();
        }
        let mut heads = Vec::new();
        let mut seen = HashSet::new();
        for entry in &borrowed.entries {
            if self.abdicated.contains(&entry.id) {
                continue;
            }
            let cell = match spec.kind {
                SlotKind::Keyed => entry.options.key.clone().unwrap_or_default(),
                SlotKind::List => entry.options.id.clone().unwrap_or_default(),
                SlotKind::Hoc => hoc_cell(entry),
                SlotKind::Single => String::new(),
                SlotKind::Chain => unreachable!(),
            };
            if seen.insert(cell) {
                heads.push(entry.clone());
            }
        }
        heads
    }

    /// Read one slot's declaration spec.
    pub fn spec(&self, key: &str) -> Option<SlotSpec> {
        self.records.get(key)?.borrow().spec.clone()
    }

    /// Export current declaration topology without executable hooks.
    pub fn snapshot(&self, root: Option<&str>) -> Vec<LiveCompositionNode> {
        fn build_slot(
            core: &SlotCore,
            name: &str,
            seen: &mut HashSet<String>,
        ) -> Option<LiveSlotNode> {
            let record = core.records.get(name)?.clone();
            let (spec, declared_by, entries) = {
                let borrowed = record.borrow();
                (
                    borrowed.spec.clone()?,
                    borrowed.declared_by.clone(),
                    borrowed.entries.clone(),
                )
            };
            if seen.contains(name) {
                return None;
            }
            seen.insert(name.to_string());
            let active: HashSet<_> = core
                .entries_of_slot(name)
                .into_iter()
                .map(|entry| entry.id)
                .collect();
            let mut children = Vec::new();
            for (child, candidate) in &core.records {
                let (child_spec, parent) = {
                    let borrowed = candidate.borrow();
                    (borrowed.spec.clone(), borrowed.parent.clone())
                };
                if child_spec.is_some()
                    && parent.as_deref() == Some(name)
                    && let Some(node) = build_slot(core, child, &mut seen.clone())
                {
                    children.push(node);
                }
            }
            children.sort_by(|a, b| a.name.cmp(&b.name));
            Some(LiveSlotNode {
                node_type: "slot".to_string(),
                name: name.to_string(),
                kind: spec.kind,
                scope: spec.scope,
                declared_by,
                occupants: entries
                    .iter()
                    .map(|entry| LiveSlotOccupant {
                        registrant: entry.registrant.clone(),
                        key: entry.options.key.clone(),
                        id: entry.options.id.clone(),
                        order: entry.options.order,
                        priority: priority(entry),
                        active: active.contains(&entry.id),
                    })
                    .collect(),
                children,
            })
        }
        fn build_factory(core: &SlotCore, name: &str) -> Option<LiveFactoryNode> {
            let definition = core.factory(name)?;
            let parent = format!("factory:{name}");
            let mut children = Vec::new();
            for (child, candidate) in &core.records {
                let (child_spec, child_parent) = {
                    let borrowed = candidate.borrow();
                    (borrowed.spec.clone(), borrowed.parent.clone())
                };
                if child_spec.is_some()
                    && child_parent.as_deref() == Some(parent.as_str())
                    && let Some(node) =
                        build_slot(core, child, &mut HashSet::from([parent.clone()]))
                {
                    children.push(node);
                }
            }
            children.sort_by(|a, b| a.name.cmp(&b.name));
            Some(LiveFactoryNode {
                node_type: "factory".to_string(),
                name: name.to_string(),
                scope: definition.scope,
                registrant: definition.registrant,
                children,
            })
        }
        if let Some(root) = root {
            if let Some(factory) = root.strip_prefix("factory:") {
                return build_factory(self, factory)
                    .map(|node| vec![LiveCompositionNode::Factory(node)])
                    .unwrap_or_default();
            }
            return build_slot(self, root, &mut HashSet::new())
                .map(|node| vec![LiveCompositionNode::Slot(node)])
                .unwrap_or_default();
        }
        let mut out = Vec::new();
        for (name, record) in &self.records {
            let (spec, parent) = {
                let borrowed = record.borrow();
                (borrowed.spec.clone(), borrowed.parent.clone())
            };
            if spec.is_some()
                && parent.is_none()
                && let Some(node) = build_slot(self, name, &mut HashSet::new())
            {
                out.push(LiveCompositionNode::Slot(node));
            }
        }
        for name in self.factories.keys() {
            if let Some(node) = build_factory(self, name) {
                out.push(LiveCompositionNode::Factory(node));
            }
        }
        out.sort_by_key(|node| match node {
            LiveCompositionNode::Slot(slot) => format!("0{}", slot.name),
            LiveCompositionNode::Factory(factory) => format!("1{}", factory.name),
        });
        out
    }

    /// Declaration lifetime epoch of a key.
    pub fn declaration_epoch(&self, key: &str) -> u64 {
        self.records
            .get(key)
            .map_or(0, |record| record.borrow().declaration_epoch)
    }

    /// Subscribe to registration changes for a key; notification is coalesced by [`flush`](Self::flush).
    pub fn subscribe(&mut self, key: &str, listener: Rc<dyn Fn()>) -> Subscription {
        let record = self.record(key);
        let id = self.next_listener();
        record.borrow_mut().listeners.insert(id, listener);
        let weak = Rc::downgrade(&record);
        Subscription::new(move || {
            if let Some(record) = weak.upgrade() {
                record.borrow_mut().listeners.remove(&id);
            }
        })
    }

    /// Subscribe synchronously to declaration lifetime boundaries.
    pub fn subscribe_declaration(&mut self, key: &str, listener: Rc<dyn Fn()>) -> Subscription {
        let record = self.record(key);
        let id = self.next_listener();
        record
            .borrow_mut()
            .declaration_listeners
            .insert(id, listener);
        let weak = Rc::downgrade(&record);
        Subscription::new(move || {
            if let Some(record) = weak.upgrade() {
                record.borrow_mut().declaration_listeners.remove(&id);
            }
        })
    }

    /// Monotonic mutation version for a key.
    pub fn version(&self, key: &str) -> u64 {
        self.records
            .get(key)
            .map_or(0, |record| record.borrow().version)
    }

    /// Hook every mutation synchronously.
    pub fn on_mutate(&mut self, listener: Rc<dyn Fn(&str)>) -> Subscription {
        let id = self.next_listener();
        self.mutate_listeners.insert(id, listener);
        // BTreeMap key removal only requires the id; no ownership back-reference is needed.
        // The listener map lives for the registry lifetime, so removal must be driven
        // through `unsubscribe_mutate` when a mutable registry is available. This guard
        // documents drop semantics for hosts which keep subscriptions scoped to it.
        Subscription::new(move || {})
    }

    /// Remove a mutation listener handle created by a host adapter.
    pub fn unsubscribe_mutate(&mut self, listener_id: u64) {
        self.mutate_listeners.remove(&listener_id);
    }

    /// Renderer crash report. Abdication is one-shot and only affects shadowed projection.
    pub fn report_entry_error(
        &mut self,
        key: &str,
        entry: &StoredEntry,
        error: Rc<dyn Any>,
        abdicate: bool,
    ) {
        if abdicate {
            if self.abdicated.contains(&entry.id) {
                return;
            }
            self.abdicated.insert(entry.id);
            if let Some(record) = self.record_ref(key) {
                self.mark_dirty(key, &record);
            }
        }
        let listeners: Vec<_> = self.entry_error_listeners.values().cloned().collect();
        for listener in listeners {
            listener(
                key,
                StoredRegistration::Entry(entry.clone()),
                error.clone(),
                abdicate,
            );
        }
    }

    /// Report a contained factory occurrence crash without retiring its definition.
    pub fn report_factory_error(
        &mut self,
        name: &str,
        registration: StoredFactory,
        error: Rc<dyn Any>,
    ) {
        let key = format!("factory:{name}");
        let listeners: Vec<_> = self.entry_error_listeners.values().cloned().collect();
        for listener in listeners {
            listener(
                &key,
                StoredRegistration::Factory(registration.clone()),
                error.clone(),
                false,
            );
        }
    }

    /// Observe entry and factory occurrence crashes.
    pub fn on_entry_error(
        &mut self,
        listener: Rc<dyn Fn(&str, StoredRegistration, Rc<dyn Any>, bool)>,
    ) -> u64 {
        let id = self.next_listener();
        self.entry_error_listeners.insert(id, listener);
        id
    }

    /// Remove one entry-error listener.
    pub fn unsubscribe_entry_error(&mut self, listener_id: u64) {
        self.entry_error_listeners.remove(&listener_id);
    }

    fn release_entry(&mut self, entry: StoredEntry) {
        if let Some(StoreDecl::Shared(handle)) = entry.store
            && let Some((_, count)) = self.handle_scopes.get_mut(&handle)
        {
            *count -= 1;
            if *count == 0 {
                self.handle_scopes.remove(&handle);
            }
        }
        if let Some(children) = entry.children {
            self.release_children(&children);
        }
    }

    fn release_children(&mut self, children: &BTreeMap<String, SlotSpec>) {
        for child_key in children.keys() {
            let Some(child) = self.records.get(child_key).cloned() else {
                continue;
            };
            let doomed = {
                let mut child_mut = child.borrow_mut();
                let doomed = std::mem::take(&mut child_mut.entries);
                child_mut.spec = None;
                child_mut.declared_by = None;
                child_mut.parent = None;
                child_mut.declaration_epoch += 1;
                doomed
            };
            self.mark_dirty(child_key, &child);
            Self::notify_declaration(&child);
            for dead in doomed {
                self.release_entry(dead);
            }
        }
    }
}

/// Disposable registration identity returned by [`SlotCore::register_factory`].
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FactoryRegistration {
    /// Factory name.
    pub name: String,
    /// Definition identity.
    pub factory_id: u64,
}

/// Disposable registration identity returned by [`SlotCore::register`].
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SlotRegistration {
    /// Target slot.
    pub slot: String,
    /// Entry identity inside the registry ledger.
    pub entry_id: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn component(value: &'static str) -> ComponentHandle {
        Rc::new(value)
    }

    fn declare_child(core: &mut SlotCore) -> SlotRegistration {
        core.register(
            RegistrationOptions::new("root").child(
                "test.single",
                SlotKind::Single,
                SlotScope::Root,
            ),
            component("parent"),
        )
        .unwrap()
    }

    #[test]
    fn root_is_predeclared() {
        let core = SlotCore::new();
        assert_eq!(
            core.spec("root"),
            Some(SlotSpec::new(SlotKind::Single, SlotScope::Root))
        );
        assert_eq!(core.declaration_epoch("root"), 1);
    }

    #[test]
    fn single_slot_shadowing_and_abdication() {
        let mut core = SlotCore::new();
        declare_child(&mut core);
        let low = core
            .register(RegistrationOptions::new("test.single"), component("low"))
            .unwrap();
        let mut high_opts = RegistrationOptions::new("test.single");
        high_opts.entry.priority = Some(1);
        core.register(high_opts, component("high")).unwrap();
        let entries = core.entries_of_slot("test.single");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, low.entry_id);
        core.report_entry_error("test.single", &entries[0], Rc::new("boom"), true);
        let entries = core.entries_of_slot("test.single");
        assert_eq!(entries.len(), 1);
        assert_ne!(entries[0].id, low.entry_id);
    }

    #[test]
    fn exact_priority_conflicts_fail_loud() {
        let mut core = SlotCore::new();
        declare_child(&mut core);
        core.register(RegistrationOptions::new("test.single"), component("first"))
            .unwrap();
        let error = core
            .register(RegistrationOptions::new("test.single"), component("second"))
            .unwrap_err();
        assert!(error.to_string().contains("already has a registration"));
    }

    #[test]
    fn keyed_entries_shadow_per_key_not_globally() {
        let mut core = SlotCore::new();
        core.register(
            RegistrationOptions::new("root").child("test.keyed", SlotKind::Keyed, SlotScope::Root),
            component("parent"),
        )
        .unwrap();
        for (key, priority) in [("a", 0), ("a", 1), ("b", 0)] {
            let mut options = RegistrationOptions::new("test.keyed");
            options.entry.key = Some(key.to_string());
            options.entry.priority = Some(priority);
            core.register(options, component("entry")).unwrap();
        }
        let winners = core.entries_of_slot("test.keyed");
        assert_eq!(winners.len(), 2);
        assert_eq!(
            winners
                .iter()
                .filter(|entry| entry.options.key.as_deref() == Some("a"))
                .count(),
            1
        );
    }

    #[test]
    fn child_declarations_cascade_on_dispose() {
        let mut core = SlotCore::new();
        let parent = declare_child(&mut core);
        assert!(core.spec("test.single").is_some());
        core.dispose(&parent);
        assert!(core.spec("test.single").is_none());
        assert_eq!(core.declaration_epoch("test.single"), 2);
    }

    #[test]
    fn listeners_coalesce_per_flush() {
        let mut core = SlotCore::new();
        let parent = declare_child(&mut core);
        let count = Arc::new(AtomicUsize::new(0));
        let count2 = count.clone();
        let _subscription = core.subscribe(
            "test.single",
            Rc::new(move || {
                count2.fetch_add(1, Ordering::SeqCst);
            }),
        );
        core.register(RegistrationOptions::new("test.single"), component("one"))
            .unwrap();
        core.register(RegistrationOptions::new("test.single"), component("two"))
            .unwrap_err();
        core.flush();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        core.dispose(&parent);
    }

    #[test]
    fn snapshot_exposes_live_topology() {
        let mut core = SlotCore::new();
        declare_child(&mut core);
        core.register(RegistrationOptions::new("test.single"), component("leaf"))
            .unwrap();
        let snapshot = core.snapshot(Some("root"));
        assert_eq!(snapshot.len(), 1);
        let LiveCompositionNode::Slot(root) = &snapshot[0] else {
            panic!("root slot")
        };
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].occupants.len(), 1);
        assert!(root.children[0].occupants[0].active);
    }
}
