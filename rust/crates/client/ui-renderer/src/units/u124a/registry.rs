use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use super::store::SnapshotStore;
use super::types::*;

struct EntryRecord {
    entry: StoredEntry,
    live: Rc<RefCell<bool>>,
}

struct FactoryRecord {
    factory: StoredFactory,
    live: Rc<RefCell<bool>>,
}

#[derive(Default)]
struct Core {
    specs: HashMap<String, (SlotSpec, Option<String>)>,
    entries: HashMap<String, Vec<EntryRecord>>,
    factories: HashMap<String, FactoryRecord>,
    versions: HashMap<String, u64>,
    declaration_epochs: HashMap<String, u64>,
    sequence: u64,
}

/// Idempotent registration/disposal handle. Dropping without `dispose` keeps
/// the registration live, mirroring explicit Cordis effect ownership; callers
/// that want lexical cleanup call `dispose` or `dispose_on_drop`.
pub struct Registration {
    key: String,
    identity: u64,
    factory: bool,
    live: Weak<RefCell<bool>>,
    registry: Weak<RefCell<Core>>,
    listeners: Weak<RefCell<HashMap<String, Vec<Weak<dyn Fn()>>>>>,
    dispose_on_drop: bool,
}

impl Registration {
    pub fn dispose(&mut self) {
        let Some(live) = self.live.upgrade() else {
            return;
        };
        if !*live.borrow() {
            return;
        }
        *live.borrow_mut() = false;
        if let Some(core) = self.registry.upgrade() {
            let mut core = core.borrow_mut();
            if self.factory {
                core.factories.remove(&self.key);
                bump(&mut core, &self.key);
            } else if let Some(entries) = core.entries.get_mut(&self.key) {
                entries.retain(|record| record.entry.sequence != self.identity);
                bump(&mut core, &self.key);
            }
        }
        self.notify();
    }

    pub fn dispose_on_drop(mut self) -> Self {
        self.dispose_on_drop = true;
        self
    }

    pub fn is_live(&self) -> bool {
        self.live.upgrade().is_some_and(|live| *live.borrow())
    }

    fn notify(&self) {
        if let Some(listeners) = self.listeners.upgrade() {
            let callbacks = listeners
                .borrow()
                .get(&self.key)
                .cloned()
                .unwrap_or_default();
            for weak in callbacks {
                if let Some(listener) = weak.upgrade() {
                    listener();
                }
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if self.dispose_on_drop {
            self.dispose();
        }
    }
}

fn bump(core: &mut Core, key: &str) {
    *core.versions.entry(key.to_owned()).or_insert(0) += 1;
    *core.declaration_epochs.entry(key.to_owned()).or_insert(0) += 1;
}

/// Native slot composition registry. It is deliberately storage-only: GPUI
/// view entities subscribe to version snapshots and invoke `SlotRenderer`.
pub struct SlotRegistry {
    core: Rc<RefCell<Core>>,
    listeners: Rc<RefCell<HashMap<String, Vec<Weak<dyn Fn()>>>>>,
    /// Atomic root binding republished after every provide/dispose.
    pub root_binding: SnapshotStore<RootBinding>,
    root_contributions: Rc<RefCell<Vec<RootContribution>>>,
    scope_adapters: Rc<RefCell<HashMap<String, Rc<dyn std::any::Any>>>>,
    scope_revision: SnapshotStore<u64>,
}

impl Default for SlotRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for SlotRegistry {
    fn clone(&self) -> Self {
        Self {
            core: Rc::clone(&self.core),
            listeners: Rc::clone(&self.listeners),
            root_binding: self.root_binding.clone(),
            root_contributions: Rc::clone(&self.root_contributions),
            scope_adapters: Rc::clone(&self.scope_adapters),
            scope_revision: self.scope_revision.clone(),
        }
    }
}

impl SlotRegistry {
    pub fn new() -> Self {
        let mut specs = HashMap::new();
        specs.insert(
            "root".to_owned(),
            (
                SlotSpec::single(SlotScope::Root),
                Some("<builtin>".to_owned()),
            ),
        );
        Self {
            core: Rc::new(RefCell::new(Core {
                specs,
                ..Core::default()
            })),
            listeners: Rc::new(RefCell::new(HashMap::new())),
            root_binding: SnapshotStore::new(RootBinding::default()),
            root_contributions: Rc::new(RefCell::new(Vec::new())),
            scope_adapters: Rc::new(RefCell::new(HashMap::new())),
            scope_revision: SnapshotStore::new(0),
        }
    }

    /// Register an ordinary entry. Validation is atomic: any ownership,
    /// declaration, kind, or selector failure leaves the registry unchanged.
    pub fn register(
        &self,
        options: EntryOptions,
        component: Component,
    ) -> Result<Registration, String> {
        let mut core = self.core.borrow_mut();
        let target = core
            .specs
            .get(&options.name)
            .map(|(spec, _)| spec.clone())
            .ok_or_else(|| format!("slot '{}' is not declared", options.name))?;
        if target.kind == SlotKind::Chain && options.select.is_none() {
            return Err(format!(
                "slot '{}' is a chain slot — registrations require select",
                options.name
            ));
        }
        if target.kind != SlotKind::Chain && options.select.is_some() {
            return Err(format!(
                "slot '{}' is not a chain slot — select is invalid",
                options.name
            ));
        }
        for (child, spec) in &options.children {
            if let Some((_, owner)) = core.specs.get(child) {
                return Err(format!(
                    "slot '{child}' is already declared by {}",
                    owner.as_deref().unwrap_or("another entry")
                ));
            }
            if spec.scope != target.scope && target.scope != SlotScope::Root {
                return Err(format!(
                    "slot '{child}' scope {:?} does not match its declaring entry scope {:?}",
                    spec.scope, target.scope
                ));
            }
        }
        let registration_name = options.name.clone();
        core.sequence += 1;
        let sequence = core.sequence;
        let entry = StoredEntry {
            options: Rc::new(options),
            component,
            sequence,
            abdicated: false,
        };
        let child_names: Vec<String> = entry.options.children.keys().cloned().collect();
        for (child, spec) in &entry.options.children {
            core.specs.insert(
                child.clone(),
                (spec.clone(), Some(entry.options.name.clone())),
            );
        }
        let live = Rc::new(RefCell::new(true));
        core.entries
            .entry(entry.options.name.clone())
            .or_default()
            .push(EntryRecord {
                entry,
                live: live.clone(),
            });
        for key in child_names {
            bump(&mut core, &key);
        }
        bump(&mut core, &registration_name);
        drop(core);
        Ok(Registration {
            key: registration_name,
            identity: sequence,
            factory: false,
            live: Rc::downgrade(&live),
            registry: Rc::downgrade(&self.core),
            listeners: Rc::downgrade(&self.listeners),
            dispose_on_drop: false,
        })
    }

    /// Register one reusable component factory. Names are global and boot-time
    /// duplicates fail loudly rather than shadowing silently.
    pub fn register_factory(
        &self,
        options: FactoryOptions,
        component: Component,
    ) -> Result<Registration, String> {
        let mut core = self.core.borrow_mut();
        if core.factories.contains_key(&options.name) {
            return Err(format!(
                "slot factory '{}' is already registered",
                options.name
            ));
        }
        for (child, _) in &options.children {
            if core.specs.contains_key(child) {
                return Err(format!("slot '{child}' is already declared"));
            }
        }
        core.sequence += 1;
        let sequence = core.sequence;
        for (child, spec) in &options.children {
            core.specs
                .insert(child.clone(), (spec.clone(), Some(options.name.clone())));
        }
        let live = Rc::new(RefCell::new(true));
        let name = options.name.clone();
        core.factories.insert(
            name.clone(),
            FactoryRecord {
                factory: StoredFactory {
                    options: Rc::new(options),
                    component,
                    sequence,
                },
                live: live.clone(),
            },
        );
        drop(core);
        Ok(Registration {
            key: name,
            identity: sequence,
            factory: true,
            live: Rc::downgrade(&live),
            registry: Rc::downgrade(&self.core),
            listeners: Rc::downgrade(&self.listeners),
            dispose_on_drop: false,
        })
    }

    pub fn spec(&self, key: &str) -> Option<SlotSpec> {
        self.core
            .borrow()
            .specs
            .get(key)
            .map(|(spec, _)| spec.clone())
    }

    /// Raw live entries in deterministic registration order.
    pub fn entries(&self, key: &str) -> Vec<StoredEntry> {
        self.core
            .borrow()
            .entries
            .get(key)
            .map(|records| {
                let mut entries = records
                    .iter()
                    .filter(|record| *record.live.borrow())
                    .map(|record| record.entry.clone())
                    .collect::<Vec<_>>();
                entries.sort_by_key(|entry| (entry.options.order.unwrap_or(0), entry.sequence));
                entries
            })
            .unwrap_or_default()
    }

    /// Shadowing winners per cell for a single/ordered slot. The first live
    /// entry in order wins each `key` cell; chain slots pass every entry through.
    pub fn entries_of_slot(&self, key: &str) -> Vec<StoredEntry> {
        let entries = self.entries(key);
        if self
            .spec(key)
            .is_some_and(|spec| spec.kind == SlotKind::Chain)
        {
            return entries;
        }
        let mut occupied = HashSet::new();
        let mut winners = Vec::new();
        for entry in entries {
            let cell = entry.options.key.clone().unwrap_or_default();
            if occupied.insert(cell) {
                winners.push(entry);
            }
        }
        winners
    }

    /// Chain entries routed for owner props, sorted by ascending explicit
    /// priority and then registration order. `None` selectors cannot occur
    /// because registration validates them.
    pub fn chain_matches(&self, key: &str, owner: &OwnerProps) -> Vec<(StoredEntry, Value)> {
        let mut matches = self
            .entries(key)
            .into_iter()
            .filter_map(|entry| {
                let selector = entry.options.select.as_ref()?;
                selector(owner).map(|matched| (entry, matched))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(entry, _)| (entry.options.priority.unwrap_or(0), entry.sequence));
        matches
    }

    pub fn factory(&self, name: &str) -> Option<StoredFactory> {
        self.core
            .borrow()
            .factories
            .get(name)
            .filter(|record| *record.live.borrow())
            .map(|record| record.factory.clone())
    }

    pub fn is_entry_live(&self, entry: &StoredEntry) -> bool {
        self.core
            .borrow()
            .entries
            .values()
            .flat_map(|records| records.iter())
            .any(|record| record.entry.sequence == entry.sequence && *record.live.borrow())
    }

    pub fn is_factory_live(&self, factory: &StoredFactory) -> bool {
        self.core
            .borrow()
            .factories
            .get(&factory.options.name)
            .is_some_and(|record| {
                record.factory.sequence == factory.sequence && *record.live.borrow()
            })
    }

    pub fn version(&self, key: &str) -> u64 {
        self.core.borrow().versions.get(key).copied().unwrap_or(0)
    }

    /// Subscribe to registration mutations for one key. Notification is
    /// synchronous in the native implementation; GPUI observers coalesce it
    /// through their normal entity notification.
    pub fn subscribe(&self, key: &str, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        self.listeners
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
            .push(Rc::downgrade(&listener));
        Box::new(move || {})
    }

    /// Atomically rebuild the root binding from domain contributions. Hook
    /// names are globally unique including their synthesized `useX` prop names.
    pub fn provide_root(
        &self,
        contribution: RootContribution,
    ) -> Result<Box<dyn FnOnce()>, String> {
        self.root_contributions
            .borrow_mut()
            .push(contribution.clone());
        if let Err(error) = self.rebuild_root() {
            self.root_contributions.borrow_mut().pop();
            return Err(error);
        }
        let contributions = Rc::clone(&self.root_contributions);
        let this = self.clone();
        Ok(Box::new(move || {
            let mut values = contributions.borrow_mut();
            if let Some(index) = values.iter().position(|candidate| {
                candidate.hooks.keys().eq(contribution.hooks.keys())
                    && candidate.props.keys().eq(contribution.props.keys())
            }) {
                values.remove(index);
            }
            drop(values);
            let _ = this.rebuild_root();
        }))
    }

    fn rebuild_root(&self) -> Result<(), String> {
        let mut binding = RootBinding::default();
        let mut names = HashSet::new();
        for contribution in self.root_contributions.borrow().iter() {
            for (kind, values, target) in [
                ("hook", &contribution.hooks, &mut binding.hooks),
                (
                    "keyed hook",
                    &contribution.keyed_hooks,
                    &mut binding.keyed_hooks,
                ),
                ("prop", &contribution.props, &mut binding.props),
            ] {
                for (name, value) in values {
                    if !names.insert(format!("{kind}:{name}")) {
                        return Err(format!("slots.provideRoot: duplicate {kind} '{name}'"));
                    }
                    target.insert(name.clone(), value.clone());
                }
            }
        }
        self.root_binding.set(binding);
        Ok(())
    }

    /// Install a scope adapter under its strict scope name. The adapter is
    /// lane-owned and type-erased here; duplicate installation is loud.
    pub fn install_scope(
        &self,
        scope: &str,
        adapter: Rc<dyn std::any::Any>,
    ) -> Result<Box<dyn FnOnce()>, String> {
        if self.scope_adapters.borrow().contains_key(scope) {
            return Err(format!("slot scope '{scope}' already has an adapter"));
        }
        self.scope_adapters
            .borrow_mut()
            .insert(scope.to_owned(), adapter);
        self.scope_revision.replace(|revision| revision + 1);
        let adapters = Rc::clone(&self.scope_adapters);
        let revision = self.scope_revision.clone();
        let scope = scope.to_owned();
        Ok(Box::new(move || {
            adapters.borrow_mut().remove(&scope);
            revision.replace(|value| value + 1);
        }))
    }

    pub fn scope_adapter<T: std::any::Any>(&self, scope: &str) -> Option<Rc<T>> {
        self.scope_adapters
            .borrow()
            .get(scope)
            .and_then(|adapter| adapter.clone().downcast::<T>().ok())
    }

    /// JSON-safe inspection tree shape: names, kinds, scopes, owners and entry counts.
    pub fn snapshot(&self) -> Vec<(String, SlotSpec, usize)> {
        let core = self.core.borrow();
        let mut rows = core
            .specs
            .iter()
            .map(|(name, (spec, _))| {
                (
                    name.clone(),
                    spec.clone(),
                    core.entries.get(name).map_or(0, Vec::len),
                )
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| left.0.cmp(&right.0));
        rows
    }
}
