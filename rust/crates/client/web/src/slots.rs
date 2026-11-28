//! Browser slot-composition seam.
//!
//! The shell owns the only dependency on the native slot ledger. Feature
//! composition uses the platform-neutral specifications in this file; renderer
//! adapters resolve [`BrowserComponentKey`] values into GPUI or another host
//! element implementation. Registration and injection lifetimes are explicit
//! owned objects rather than global state.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

use dsh_client_ui_slots::units::u143b::{
    self as core, LiveCompositionNode, SlotError, SlotRegistration,
};

/// Identity of one platform-neutral component contribution.
///
/// The registry deliberately stores this key as an opaque component handle.
/// A renderer adapter downcasts it and resolves the named component in its own
/// host framework, keeping feature composition independent of GPUI.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrowserComponentKey {
    pub package: String,
    pub component: String,
}

impl BrowserComponentKey {
    pub fn new(package: impl Into<String>, component: impl Into<String>) -> Self {
        Self {
            package: package.into(),
            component: component.into(),
        }
    }

    pub fn handle(&self) -> Rc<dyn Any> {
        Rc::new(self.clone())
    }
}

/// Slot cardinality supported by the browser composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BrowserSlotKind {
    Single,
    Keyed,
    List,
    Chain,
    Hoc,
}

/// Slot data scope supported by the browser composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BrowserSlotScope {
    Root,
    SessionMaybe,
    Session,
}

fn core_kind(kind: BrowserSlotKind) -> core::SlotKind {
    match kind {
        BrowserSlotKind::Single => core::SlotKind::Single,
        BrowserSlotKind::Keyed => core::SlotKind::Keyed,
        BrowserSlotKind::List => core::SlotKind::List,
        BrowserSlotKind::Chain => core::SlotKind::Chain,
        BrowserSlotKind::Hoc => core::SlotKind::Hoc,
    }
}

fn core_scope(scope: BrowserSlotScope) -> core::SlotScope {
    match scope {
        BrowserSlotScope::Root => core::SlotScope::Root,
        BrowserSlotScope::SessionMaybe => core::SlotScope::SessionMaybe,
        BrowserSlotScope::Session => core::SlotScope::Session,
    }
}

/// Child declaration owned by one entry or factory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserSlotChildSpec {
    pub kind: BrowserSlotKind,
    pub scope: BrowserSlotScope,
}

impl BrowserSlotChildSpec {
    pub fn new(kind: BrowserSlotKind, scope: BrowserSlotScope) -> Self {
        Self { kind, scope }
    }
}

/// Registration data for one ordinary slot entry.
#[derive(Clone, Debug, Default)]
pub struct BrowserSlotEntrySpec {
    pub name: String,
    pub scope: Option<BrowserSlotScope>,
    pub key: Option<String>,
    pub id: Option<String>,
    pub order: Option<i32>,
    pub priority: Option<i32>,
    pub label: Option<String>,
    pub locale: Option<String>,
    pub registrant: Option<String>,
    pub module: Option<String>,
    pub shared_store: Option<String>,
    pub children: BTreeMap<String, BrowserSlotChildSpec>,
}

impl BrowserSlotEntrySpec {
    pub fn new(name: impl Into<String>, scope: BrowserSlotScope) -> Self {
        Self {
            name: name.into(),
            scope: Some(scope),
            ..Self::default()
        }
    }

    pub fn child(
        mut self,
        name: impl Into<String>,
        kind: BrowserSlotKind,
        scope: BrowserSlotScope,
    ) -> Self {
        self.children
            .insert(name.into(), BrowserSlotChildSpec::new(kind, scope));
        self
    }
}

/// Registration data for one reusable component factory.
#[derive(Clone, Debug)]
pub struct BrowserSlotFactorySpec {
    pub name: String,
    pub scope: BrowserSlotScope,
    pub locale: Option<String>,
    pub registrant: Option<String>,
    pub shared_store: Option<String>,
    pub children: BTreeMap<String, BrowserSlotChildSpec>,
    pub local_slots: BTreeMap<String, BrowserSlotScope>,
}

impl BrowserSlotFactorySpec {
    pub fn new(name: impl Into<String>, scope: BrowserSlotScope) -> Self {
        Self {
            name: name.into(),
            scope,
            locale: None,
            registrant: None,
            shared_store: None,
            children: BTreeMap::new(),
            local_slots: BTreeMap::new(),
        }
    }
}

/// Shared browser slot registry facade.
///
/// Cloning the facade clones ownership of the same composition. There is no
/// process-global registry; shell boot owns the root value and injects clones
/// into plugin activation contexts.
#[derive(Clone)]
pub struct BrowserSlotComposition {
    core: Rc<RefCell<core::SlotCore>>,
    store_ids: Rc<RefCell<BTreeMap<String, u64>>>,
    next_store_id: Rc<RefCell<u64>>,
    pending_injections: Rc<RefCell<Vec<Weak<BrowserSlotInjection>>>>,
    draining_injections: Rc<RefCell<bool>>,
}

impl Default for BrowserSlotComposition {
    fn default() -> Self {
        Self::new()
    }
}

impl BrowserSlotComposition {
    pub fn new() -> Self {
        Self {
            core: Rc::new(RefCell::new(core::SlotCore::new())),
            store_ids: Rc::new(RefCell::new(BTreeMap::new())),
            next_store_id: Rc::new(RefCell::new(1)),
            pending_injections: Rc::new(RefCell::new(Vec::new())),
            draining_injections: Rc::new(RefCell::new(false)),
        }
    }

    fn store_decl(&self, key: &str) -> Result<core::StoreDecl, String> {
        if let Some(id) = self.store_ids.borrow().get(key) {
            return Ok(core::StoreDecl::Shared(*id));
        }
        if self.store_ids.borrow().len() >= MAX_SLOT_SHARED_STORES {
            return Err(format!(
                "browser slots: shared store budget of {MAX_SLOT_SHARED_STORES} is exhausted"
            ));
        }
        let mut next = self.next_store_id.borrow_mut();
        let id = *next;
        *next += 1;
        self.store_ids.borrow_mut().insert(key.to_owned(), id);
        Ok(core::StoreDecl::Shared(id))
    }

    fn core_children(
        children: &BTreeMap<String, BrowserSlotChildSpec>,
    ) -> BTreeMap<String, core::SlotSpec> {
        children
            .iter()
            .map(|(name, child)| {
                (
                    name.clone(),
                    core::SlotSpec::new(core_kind(child.kind), core_scope(child.scope)),
                )
            })
            .collect()
    }

    /// Register one ordinary entry and return its owned lifetime.
    pub fn register_entry(
        &self,
        spec: BrowserSlotEntrySpec,
        component: Rc<dyn Any>,
    ) -> Result<BrowserSlotLease, String> {
        if let Some(expected_scope) = spec.scope {
            let target = self.core.borrow().spec(&spec.name).ok_or_else(|| {
                format!(
                    "slot \"{}\" is not declared (a parent entry's children table must declare it)",
                    spec.name
                )
            })?;
            let expected = core_scope(expected_scope);
            if target.scope != expected {
                return Err(format!(
                    "slot \"{}\" scope {:?} does not match contribution scope {:?}",
                    spec.name, target.scope, expected
                ));
            }
        }
        let mut options = core::RegistrationOptions::new(spec.name.clone());
        options.children = Self::core_children(&spec.children);
        options.entry.key = spec.key;
        options.entry.id = spec.id;
        options.entry.order = spec.order;
        options.entry.priority = spec.priority;
        options.entry.label = spec.label;
        options.locale = spec.locale;
        options.registrant = spec.registrant;
        options.module = spec.module;
        options.store = spec
            .shared_store
            .as_deref()
            .map(|key| self.store_decl(key))
            .transpose()?;
        let registration = self
            .core
            .borrow_mut()
            .register(options, component)
            .map_err(slot_error_text);
        self.drain_injections();
        let registration = registration?;
        Ok(BrowserSlotLease {
            composition: self.clone(),
            registration: Some(registration),
        })
    }

    /// Register one reusable component factory and return its owned lifetime.
    pub fn register_factory(
        &self,
        spec: BrowserSlotFactorySpec,
        component: Rc<dyn Any>,
    ) -> Result<BrowserSlotFactoryLease, String> {
        let mut options = core::FactoryOptions::new(spec.name.clone());
        options.scope = core_scope(spec.scope);
        options.children = Self::core_children(&spec.children);
        options.slots = spec
            .local_slots
            .into_iter()
            .map(|(name, scope)| (name, core_scope(scope)))
            .collect();
        options.locale = spec.locale;
        options.registrant = spec.registrant;
        options.store = spec
            .shared_store
            .as_deref()
            .map(|key| self.store_decl(key))
            .transpose()?;
        let registration = self
            .core
            .borrow_mut()
            .register_factory(options, component)
            .map_err(slot_error_text);
        self.drain_injections();
        let registration = registration?;
        Ok(BrowserSlotFactoryLease {
            composition: self.clone(),
            registration: Some(registration),
        })
    }

    /// Whether a slot declaration is currently live.
    pub fn is_declared(&self, name: &str) -> bool {
        self.core.borrow().spec(name).is_some()
    }

    /// Declaration spec read through the platform-neutral facade.
    pub fn spec(&self, name: &str) -> Option<BrowserSlotChildSpec> {
        self.core
            .borrow()
            .spec(name)
            .map(|spec| BrowserSlotChildSpec {
                kind: match spec.kind {
                    core::SlotKind::Single => BrowserSlotKind::Single,
                    core::SlotKind::Keyed => BrowserSlotKind::Keyed,
                    core::SlotKind::List => BrowserSlotKind::List,
                    core::SlotKind::Chain => BrowserSlotKind::Chain,
                    core::SlotKind::Hoc => BrowserSlotKind::Hoc,
                },
                scope: match spec.scope {
                    core::SlotScope::Root => BrowserSlotScope::Root,
                    core::SlotScope::SessionMaybe => BrowserSlotScope::SessionMaybe,
                    core::SlotScope::Session => BrowserSlotScope::Session,
                },
            })
    }

    /// Number of live occupants projected for a slot after shadowing.
    pub fn occupant_count(&self, name: &str) -> usize {
        self.core.borrow().entries_of_slot(name).len()
    }

    /// Active entries projected for one slot after cardinality shadowing.
    /// Renderer adapters downcast their component handles at the host edge.
    pub fn entries_of_slot(&self, name: &str) -> Vec<core::StoredEntry> {
        self.core.borrow().entries_of_slot(name)
    }

    /// Export the executable-free live composition topology for diagnostics.
    pub fn snapshot(&self, root: Option<&str>) -> Vec<LiveCompositionNode> {
        self.core.borrow().snapshot(root)
    }

    /// Flush coalesced registry notifications at the host event-loop boundary.
    pub fn flush(&self) {
        self.core.borrow_mut().flush();
        self.drain_injections();
    }

    /// Materialize declaration injections queued while the ledger was mutating.
    ///
    /// The underlying ledger delivers declaration listeners before releasing
    /// its mutable state. The listener therefore only queues the injection;
    /// this drain runs after the outer registration operation and iterates
    /// until nested child declarations have also been materialized.
    pub fn drain_injections(&self) {
        {
            let mut draining = self.draining_injections.borrow_mut();
            if *draining {
                return;
            }
            *draining = true;
        }
        loop {
            let pending = std::mem::take(&mut *self.pending_injections.borrow_mut());
            if pending.is_empty() {
                break;
            }
            for weak in pending {
                if let Some(injection) = weak.upgrade() {
                    injection.refresh();
                }
            }
        }
        *self.draining_injections.borrow_mut() = false;
    }

    fn queue_injection(&self, injection: &Rc<BrowserSlotInjection>) {
        self.pending_injections
            .borrow_mut()
            .push(Rc::downgrade(injection));
    }

    /// Subscribe a contribution producer to one target declaration lifetime.
    ///
    /// The callback runs immediately when the target is already declared. It
    /// runs again after every later declaration, and its leases are dropped
    /// when the owner collapses. Errors are retained in declaration order on
    /// the returned injection for activation diagnostics.
    pub fn inject(
        &self,
        target: impl Into<String>,
        callback: BrowserSlotInjectionCallback,
    ) -> Rc<BrowserSlotInjection> {
        let injection = Rc::new(BrowserSlotInjection {
            composition: self.clone(),
            target: target.into(),
            callback,
            active: RefCell::new(Vec::new()),
            errors: RefCell::new(VecDeque::new()),
            subscription: RefCell::new(None),
        });
        let weak = Rc::downgrade(&injection);
        let key = injection.target.clone();
        let queue = self.clone();
        let subscription = self.core.borrow_mut().subscribe_declaration(
            &key,
            Rc::new(move || {
                if let Some(injection) = weak.upgrade() {
                    queue.queue_injection(&injection);
                }
            }),
        );
        *injection.subscription.borrow_mut() = Some(subscription);
        injection.refresh();
        self.drain_injections();
        injection
    }
}

fn slot_error_text(error: SlotError) -> String {
    error.to_string()
}

/// Owned ordinary-entry registration lifetime.
pub struct BrowserSlotLease {
    composition: BrowserSlotComposition,
    registration: Option<SlotRegistration>,
}

impl BrowserSlotLease {
    pub fn is_live(&self) -> bool {
        self.registration.is_some()
    }

    pub fn slot(&self) -> Option<&str> {
        self.registration
            .as_ref()
            .map(|registration| registration.slot.as_str())
    }
}

impl Drop for BrowserSlotLease {
    fn drop(&mut self) {
        if let Some(registration) = self.registration.take() {
            self.composition.core.borrow_mut().dispose(&registration);
            self.composition.drain_injections();
        }
    }
}

/// Owned factory-registration lifetime.
pub struct BrowserSlotFactoryLease {
    composition: BrowserSlotComposition,
    registration: Option<core::FactoryRegistration>,
}

impl BrowserSlotFactoryLease {
    pub fn name(&self) -> Option<&str> {
        self.registration
            .as_ref()
            .map(|registration| registration.name.as_str())
    }
}

impl Drop for BrowserSlotFactoryLease {
    fn drop(&mut self) {
        if let Some(registration) = self.registration.take() {
            self.composition
                .core
                .borrow_mut()
                .dispose_factory(&registration);
            self.composition.drain_injections();
        }
    }
}

/// Callback producing the entry leases installed for one declaration lifetime.
pub type BrowserSlotInjectionCallback = Rc<dyn Fn() -> Result<Vec<BrowserSlotLease>, String>>;

/// Maximum retained injection diagnostics. The live composition itself is
/// declaration-bounded; this cap keeps repeated broken remounts from growing memory.
pub const MAX_SLOT_INJECTION_ERRORS: usize = 32;

/// Maximum distinct shared-store identities retained by one composition.
pub const MAX_SLOT_SHARED_STORES: usize = 256;

/// Diagnostic produced while materializing one deferred injection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserSlotInjectionError {
    pub target: String,
    pub message: String,
}

/// Owned declaration-lifetime injection.
pub struct BrowserSlotInjection {
    composition: BrowserSlotComposition,
    target: String,
    callback: BrowserSlotInjectionCallback,
    active: RefCell<Vec<BrowserSlotLease>>,
    errors: RefCell<VecDeque<BrowserSlotInjectionError>>,
    subscription: RefCell<Option<core::Subscription>>,
}

impl BrowserSlotInjection {
    fn refresh(&self) {
        self.active.borrow_mut().clear();
        if !self.composition.is_declared(&self.target) {
            return;
        }
        match (self.callback)() {
            Ok(leases) => *self.active.borrow_mut() = leases,
            Err(message) => {
                let mut errors = self.errors.borrow_mut();
                while errors.len() >= MAX_SLOT_INJECTION_ERRORS {
                    errors.pop_front();
                }
                errors.push_back(BrowserSlotInjectionError {
                    target: self.target.clone(),
                    message,
                });
            }
        }
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn active_len(&self) -> usize {
        self.active.borrow().len()
    }

    pub fn errors(&self) -> Vec<BrowserSlotInjectionError> {
        self.errors.borrow().iter().cloned().collect()
    }
}

impl Drop for BrowserSlotInjection {
    fn drop(&mut self) {
        self.subscription.borrow_mut().take();
        self.active.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(name: &str) -> Rc<dyn Any> {
        BrowserComponentKey::new("@test/pkg", name).handle()
    }

    fn root_declaring(child: &str) -> BrowserSlotEntrySpec {
        BrowserSlotEntrySpec::new("root", BrowserSlotScope::Root).child(
            child,
            BrowserSlotKind::Single,
            BrowserSlotScope::Root,
        )
    }

    #[test]
    fn injected_entry_follows_declaration_lifetime() {
        let slots = BrowserSlotComposition::new();
        let registration_slots = slots.clone();
        let injection = slots.inject(
            "test.target",
            Rc::new(move || {
                registration_slots
                    .register_entry(
                        BrowserSlotEntrySpec::new("test.target", BrowserSlotScope::Root),
                        component("target-entry"),
                    )
                    .map(|lease| vec![lease])
            }),
        );
        assert_eq!(injection.active_len(), 0);
        assert_eq!(slots.occupant_count("test.target"), 0);

        let parent = slots
            .register_entry(root_declaring("test.target"), component("parent"))
            .unwrap();
        assert_eq!(injection.active_len(), 1);
        assert_eq!(slots.occupant_count("test.target"), 1);

        drop(parent);
        assert!(!slots.is_declared("test.target"));
        assert_eq!(slots.occupant_count("test.target"), 0);

        let parent = slots
            .register_entry(root_declaring("test.target"), component("parent"))
            .unwrap();
        assert_eq!(injection.active_len(), 1);
        assert_eq!(slots.occupant_count("test.target"), 1);
        drop(parent);
    }

    #[test]
    fn injection_records_registration_errors_loudly() {
        let slots = BrowserSlotComposition::new();
        let _parent = slots
            .register_entry(root_declaring("test.target"), component("parent"))
            .unwrap();
        let injection = slots.inject("test.target", Rc::new(|| Err("boom".to_owned())));
        assert_eq!(
            injection.errors(),
            vec![BrowserSlotInjectionError {
                target: "test.target".to_owned(),
                message: "boom".to_owned(),
            }]
        );
    }

    #[test]
    fn repeated_injection_failures_are_bounded_to_the_diagnostic_budget() {
        let slots = BrowserSlotComposition::new();
        let injection = slots.inject("test.target", Rc::new(|| Err("boom".to_owned())));
        for _ in 0..MAX_SLOT_INJECTION_ERRORS + 8 {
            let parent = slots
                .register_entry(root_declaring("test.target"), component("parent"))
                .unwrap();
            drop(parent);
        }
        assert_eq!(injection.errors().len(), MAX_SLOT_INJECTION_ERRORS);
    }

    #[test]
    fn factories_and_shared_stores_follow_registration_lifetime() {
        let slots = BrowserSlotComposition::new();
        let mut spec = BrowserSlotFactorySpec::new("test.factory", BrowserSlotScope::Root);
        spec.shared_store = Some("store".to_owned());
        let factory = slots.register_factory(spec, component("factory")).unwrap();
        assert_eq!(factory.name(), Some("test.factory"));
        drop(factory);
    }
}
