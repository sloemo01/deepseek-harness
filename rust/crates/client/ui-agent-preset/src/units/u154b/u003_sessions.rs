//! Adapter from the client Session catalog (u003 `ClientSessions`) to the
//! plugin body's [`SessionsService`] / [`SessionBinding`] seam.
//!
//! # Verification verdict: the live Agent object does not satisfy this seam
//!
//! The lane blocker was "u003 `AgentContext` missing effect/disposal
//! registration API". The question raised was whether the new live
//! `dsh_core_agent::live::Agent` object now satisfies it. It does **not**, and
//! the reason is structural rather than missing surface area:
//!
//! * **Wrong tier.** The oracle's `binding.ctx` is the *client-side* Provider
//!   generation scope (`api/session-controller` `client/sessions/service.ts`
//!   `AgentContext`). Its disposal is *generation retirement* — the client
//!   object layer dropping one materialized Session generation when local
//!   retention empties — which happens while the host Agent lives on, and is
//!   unrelated to host agent disposal. The live `Agent` is the host runtime
//!   object; its `dispose`/lifecycle edges model host-scope teardown. Wiring
//!   seat cleanups to host agent disposal would leak them for exactly as long
//!   as the oracle's most common case (a generation replaced or released
//!   under a living session) and would fire them when the oracle does not
//!   (host teardown of a session no client ever retained).
//! * **No effect registration either way.** Even at its own tier the live
//!   `Agent` exposes only registry-wide lifecycle observation
//!   (`LiveAgentRegistry::observe_lifecycle`); it has no per-scope LIFO
//!   `ctx.effect` registration that runs mid-teardown. So nothing about the
//!   u003 gap changes.
//!
//! What the oracle actually needs is generation-retirement observation of
//! u003's `ScopeRecord` (`retire_scope`). That hook does not exist in u003
//! yet, and adding it is the session-controller lane's API decision. This
//! adapter therefore implements the complete oracle semantics over a narrow
//! [`SessionCatalog`] seam, deriving retirement from the two facts u003
//! *does* publish synchronously inside `retire_scope`: the catalog
//! invalidation (`project_list` / `publish_retention` fire before the
//! asynchronous session drop) and the scope's disappearance from `binding()`.
//!
//! # Contract decisions, exactly
//!
//! * **Binding identity is generation identity.** The oracle compares
//!   `SessionBinding` object identity. u003 re-clones its binding struct per
//!   lookup, so object identity is unavailable; the generation string is the
//!   exact same equivalence class (one generation = one scope = one binding),
//!   and this adapter caches one `Rc` per generation, giving callers the
//!   stable-`Rc`-identity contract [`SessionsService::binding`] documents.
//! * **Retirement observation is synchronous in practice.** u003
//!   `retire_scope` removes the scope and publishes the catalog invalidation
//!   in the same synchronous step, so a catalog listener observes retirement
//!   at the same point a cordis `ctx.effect` cleanup would run. The residual
//!   ordering gap: cordis effects run inside the scope teardown in LIFO order
//!   interleaved with other scope effects; here cleanups run LIFO among
//!   themselves but after the catalog publication, outside any teardown
//!   ordering with other consumers. No current consumer observes that
//!   ordering.
//! * **Registering on a retired generation runs the cleanup immediately.**
//!   Cordis `ctx.effect` on an inactive context throws; the
//!   [`SessionBinding::on_dispose`] trait has no failure channel, so the
//!   adapter preserves the no-leak half of the contract (the cleanup always
//!   runs exactly once) and drops the loud-failure half. Callers only ever
//!   hold bindings obtained live from [`SessionsService::binding`], so this
//!   path is defensive.
//! * **Foreground confinement.** Like every controller in this crate, the
//!   adapter is `Rc`-based and must live on the GPUI foreground executor; the
//!   host integration wiring u003's thread-safe listeners into
//!   [`SessionCatalog::subscribe_list`] must pump notifications onto that
//!   executor. That pump is the one integration step this crate cannot own,
//!   because u003 listeners are `Send` and foreground `Rc` closures are not.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::plugin::{SessionBinding, SessionSummary, SessionsService};
use super::store::Subscription;
use super::types::SessionId;

/// One catalog row as u003 `list_snapshot().byId` projects it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogRow {
    pub id: SessionId,
    /// `sessionListMetadata.blank` reconciled with local first-send engagement.
    pub blank: bool,
    /// `retainInfo(id).retainedBy.mainView ?? 0`, already folded into the row.
    pub retained_by_main_view: u32,
    /// `projectionValues.agentPreset` when it is a string.
    pub agent_preset: Option<String>,
}

/// Narrow client-catalog seam this adapter consumes.
///
/// The production implementation is u003 `ClientSessions`; every method
/// forwards verbatim (`list_snapshot` rows in `ids` order,
/// `binding(id).ctx.generation`, `retain_info`). Notifications must arrive on
/// the foreground executor — see the module documentation.
pub trait SessionCatalog {
    /// Catalog rows in list order.
    fn rows(&self) -> Vec<CatalogRow>;
    /// `list.subscribe` — invalidation only, no payload.
    fn subscribe_list(&self, listener: Rc<dyn Fn()>) -> Subscription;
    /// The live scope generation for `id`, or `None` while no generation is
    /// materialized. This is `binding(id).map(|b| b.ctx.generation)` in u003.
    fn binding_generation(&self, id: &SessionId) -> Option<String>;
    /// `retainInfo(id).retainedBy.mainView ?? 0`.
    fn retained_by_main_view(&self, id: &SessionId) -> u32;
}

type Effect = Box<dyn FnOnce()>;

struct EffectStack {
    /// LIFO effect entries; `None` marks one released early by its disposer.
    entries: RefCell<Vec<(u64, Option<Effect>)>>,
    next: Cell<u64>,
    retired: Cell<bool>,
}

impl EffectStack {
    fn new() -> Self {
        Self {
            entries: RefCell::new(Vec::new()),
            next: Cell::new(0),
            retired: Cell::new(false),
        }
    }

    /// Run every pending cleanup in LIFO order, exactly once.
    fn retire(&self) {
        if self.retired.replace(true) {
            return;
        }
        let mut entries = self.entries.borrow_mut();
        while let Some((_, effect)) = entries.pop() {
            if let Some(effect) = effect {
                drop(entries);
                effect();
                entries = self.entries.borrow_mut();
            }
        }
    }
}

/// One generation's binding, handing out effect registration with
/// oracle-equivalent exactly-once cleanup semantics.
pub struct CatalogSessionBinding {
    session_id: SessionId,
    generation: String,
    effects: Rc<EffectStack>,
    catalog: Rc<dyn SessionCatalog>,
}

impl SessionBinding for CatalogSessionBinding {
    fn session_id(&self) -> SessionId {
        self.session_id.clone()
    }

    fn on_dispose(&self, cleanup: Box<dyn FnOnce()>) -> Subscription {
        // Defensive path: a generation already retired cannot deliver the
        // registration, so the cleanup runs now rather than leaking. Cordis
        // throws here; the trait has no failure channel (module docs).
        if self.effects.retired.get()
            || self.catalog.binding_generation(&self.session_id).as_deref()
                != Some(self.generation.as_str())
        {
            self.effects.retired.set(true);
            cleanup();
            return Box::new(|| {});
        }
        let id = self.effects.next.get();
        self.effects.next.set(id + 1);
        self.effects
            .entries
            .borrow_mut()
            .push((id, Some(cleanup)));
        let effects = self.effects.clone();
        Box::new(move || {
            // Early disposal runs the cleanup exactly once and unregisters it:
            // the entry is removed so a later retirement cannot re-run it.
            let effect = {
                let mut entries = effects.entries.borrow_mut();
                entries
                    .iter()
                    .position(|(entry, _)| *entry == id)
                    .and_then(|position| entries.remove(position).1)
            };
            if let Some(effect) = effect {
                effect();
            }
        })
    }
}

struct BindingsInner {
    catalog: Rc<dyn SessionCatalog>,
    /// One entry per live generation: identity cache and retirement watch.
    bindings: RefCell<HashMap<SessionId, (String, Rc<CatalogSessionBinding>)>>,
    _list_watch: RefCell<Option<Subscription>>,
}

/// [`SessionsService`] over the client Session catalog.
///
/// Construct once per plugin `apply`; the instance keeps the catalog
/// subscription that drives generation-retirement effects alive for its own
/// lifetime.
pub struct CatalogSessionsService {
    inner: Rc<BindingsInner>,
}

impl CatalogSessionsService {
    /// Bind the service to one catalog and start the retirement watch.
    pub fn new(catalog: Rc<dyn SessionCatalog>) -> Self {
        let inner = Rc::new(BindingsInner {
            catalog: catalog.clone(),
            bindings: RefCell::new(HashMap::new()),
            _list_watch: RefCell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        let watch = catalog.subscribe_list(Rc::new(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.retire_dead_generations();
        }));
        *inner._list_watch.borrow_mut() = Some(watch);
        Self { inner }
    }
}

impl BindingsInner {
    /// Run the LIFO effects of every binding whose generation retired since
    /// the last publication and drop its identity cache entry.
    fn retire_dead_generations(&self) {
        let dead: Vec<SessionId> = self
            .bindings
            .borrow()
            .iter()
            .filter(|(id, (generation, _))| {
                self.catalog.binding_generation(id).as_deref() != Some(generation.as_str())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in dead {
            if let Some((_, binding)) = self.bindings.borrow_mut().remove(&id) {
                binding.effects.retire();
            }
        }
    }
}

impl SessionsService for CatalogSessionsService {
    fn list(&self) -> Vec<SessionSummary> {
        self.inner
            .catalog
            .rows()
            .into_iter()
            .map(|row| SessionSummary {
                id: row.id,
                blank: row.blank,
                retained_by_main_view: row.retained_by_main_view,
                agent_preset: row.agent_preset,
            })
            .collect()
    }

    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        self.inner.catalog.subscribe_list(listener)
    }

    fn binding(&self, id: &SessionId) -> Option<Rc<dyn SessionBinding>> {
        let generation = self.inner.catalog.binding_generation(id)?;
        if let Some((cached_generation, cached)) = self.inner.bindings.borrow().get(id) {
            if *cached_generation == generation {
                return Some(cached.clone());
            }
        }
        let binding = Rc::new(CatalogSessionBinding {
            session_id: id.clone(),
            generation: generation.clone(),
            effects: Rc::new(EffectStack::new()),
            catalog: self.inner.catalog.clone(),
        });
        self.inner
            .bindings
            .borrow_mut()
            .insert(id.clone(), (generation, binding.clone()));
        Some(binding)
    }

    fn retained_by_main_view(&self, id: &SessionId) -> u32 {
        self.inner.catalog.retained_by_main_view(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeCatalog {
        rows: RefCell<Vec<CatalogRow>>,
        generations: RefCell<HashMap<SessionId, String>>,
        listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    }

    impl FakeCatalog {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                rows: RefCell::new(Vec::new()),
                generations: RefCell::new(HashMap::new()),
                listeners: RefCell::new(Vec::new()),
            })
        }

        fn publish(&self) {
            for listener in self.listeners.borrow().iter() {
                listener();
            }
        }

        fn materialize(&self, id: &str, generation: &str) {
            self.generations
                .borrow_mut()
                .insert(SessionId(id.into()), generation.into());
            self.publish();
        }

        fn retire(&self, id: &str) {
            self.generations.borrow_mut().remove(&SessionId(id.into()));
            self.publish();
        }
    }

    impl SessionCatalog for FakeCatalog {
        fn rows(&self) -> Vec<CatalogRow> {
            self.rows.borrow().clone()
        }
        fn subscribe_list(&self, listener: Rc<dyn Fn()>) -> Subscription {
            self.listeners.borrow_mut().push(listener);
            Box::new(|| {})
        }
        fn binding_generation(&self, id: &SessionId) -> Option<String> {
            self.generations.borrow().get(id).cloned()
        }
        fn retained_by_main_view(&self, _id: &SessionId) -> u32 {
            1
        }
    }

    #[test]
    fn binding_identity_is_stable_per_generation() {
        let catalog = FakeCatalog::new();
        catalog.materialize("s1", "g1");
        let service = CatalogSessionsService::new(catalog.clone());
        let first = service.binding(&SessionId("s1".into())).expect("live");
        let second = service.binding(&SessionId("s1".into())).expect("live");
        assert!(Rc::ptr_eq(
            &first,
            &second,
        ));
    }

    #[test]
    fn generation_replacement_yields_a_new_identity() {
        let catalog = FakeCatalog::new();
        catalog.materialize("s1", "g1");
        let service = CatalogSessionsService::new(catalog.clone());
        let first = service.binding(&SessionId("s1".into())).expect("live");
        catalog.materialize("s1", "g2");
        let second = service.binding(&SessionId("s1".into())).expect("live");
        assert!(!Rc::ptr_eq(&first, &second));
    }

    #[test]
    fn retirement_runs_effects_lifo_exactly_once() {
        let catalog = FakeCatalog::new();
        catalog.materialize("s1", "g1");
        let service = CatalogSessionsService::new(catalog.clone());
        let binding = service.binding(&SessionId("s1".into())).expect("live");
        let log = Rc::new(RefCell::new(Vec::new()));
        for name in ["first", "second"] {
            let log = log.clone();
            // Dropping the disposer does not unsubscribe (store contract); the
            // cleanups stay registered for the retirement below.
            drop(binding.on_dispose(Box::new(move || log.borrow_mut().push(name))));
        }
        catalog.retire("s1");
        // LIFO: the last registered cleanup runs first.
        assert_eq!(*log.borrow(), vec!["second", "first"]);
        // The binding is gone from the catalog and effects never re-run.
        assert!(service.binding(&SessionId("s1".into())).is_none());
        catalog.publish();
        assert_eq!(log.borrow().len(), 2);
    }

    #[test]
    fn early_disposal_runs_once_and_unregisters() {
        let catalog = FakeCatalog::new();
        catalog.materialize("s1", "g1");
        let service = CatalogSessionsService::new(catalog.clone());
        let binding = service.binding(&SessionId("s1".into())).expect("live");
        let count = Rc::new(Cell::new(0u32));
        let counted = count.clone();
        let dispose = binding.on_dispose(Box::new(move || counted.set(counted.get() + 1)));
        dispose();
        assert_eq!(count.get(), 1);
        catalog.retire("s1");
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn registering_on_a_dead_generation_runs_immediately() {
        let catalog = FakeCatalog::new();
        catalog.materialize("s1", "g1");
        let service = CatalogSessionsService::new(catalog.clone());
        let binding = service.binding(&SessionId("s1".into())).expect("live");
        catalog.retire("s1");
        let ran = Rc::new(Cell::new(false));
        let flagged = ran.clone();
        drop(binding.on_dispose(Box::new(move || flagged.set(true))));
        assert!(ran.get());
    }

    #[test]
    fn summaries_project_the_catalog_rows() {
        let catalog = FakeCatalog::new();
        catalog.rows.borrow_mut().push(CatalogRow {
            id: SessionId("s1".into()),
            blank: true,
            retained_by_main_view: 2,
            agent_preset: Some("cordic".into()),
        });
        let service = CatalogSessionsService::new(catalog);
        let list = service.list();
        assert_eq!(list.len(), 1);
        assert!(list[0].blank);
        assert_eq!(list[0].retained_by_main_view, 2);
        assert_eq!(list[0].agent_preset.as_deref(), Some("cordic"));
    }
}
