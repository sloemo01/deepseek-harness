//! Ordered asynchronous menu resolution with cancellation and contribution-owned lifetimes.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
    task::{Context as TaskContext, Poll, Waker},
    time::Duration,
};

use dsh_prelude::{
    futures::{
        channel::oneshot,
        future::{self, Future, FutureExt, LocalBoxFuture, Shared},
        select_biased,
    },
    serde_json::Value,
};

use super::{
    store::{Observable, SnapshotStore, Subscription},
    types::{ContextMenuTarget, MenuAction, MenuActionView, encode_uri_component},
};

/// Detached local task executor. In the product this is the GPUI foreground executor.
pub trait LocalSpawner {
    fn spawn(&self, task: LocalBoxFuture<'static, ()>);
}

/// Timer used by resolution deadlines and menu transitions.
pub type Sleep = Rc<dyn Fn(Duration) -> LocalBoxFuture<'static, ()>>;
/// Live preparation-budget reader; `None` disables the deadline.
pub type TimeoutMs = Rc<dyn Fn() -> Option<u64>>;
/// Failure sink. `None` means the localized default failure notice.
pub type FailureSink = Rc<dyn Fn(Option<String>)>;

/// Runtime services the source received implicitly from the browser event loop.
#[derive(Clone)]
pub struct MenuRuntime {
    pub spawner: Rc<dyn LocalSpawner>,
    pub sleep: Sleep,
    pub timeout_ms: TimeoutMs,
    pub failed: FailureSink,
}

struct CancelState {
    cancelled: Cell<bool>,
    callbacks: RefCell<Vec<Box<dyn FnOnce()>>>,
    wakers: RefCell<Vec<Waker>>,
}

/// Cancellation signal passed to metadata resolution. Cancellation is
/// idempotent and wakes both callbacks and asynchronous waiters.
#[derive(Clone)]
pub struct CancelToken {
    state: Rc<CancelState>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            state: Rc::new(CancelState {
                cancelled: Cell::new(false),
                callbacks: RefCell::new(Vec::new()),
                wakers: RefCell::new(Vec::new()),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.get()
    }

    pub(crate) fn cancel(&self) {
        if self.state.cancelled.replace(true) {
            return;
        }
        let callbacks = std::mem::take(&mut *self.state.callbacks.borrow_mut());
        for callback in callbacks {
            callback();
        }
        for waker in std::mem::take(&mut *self.state.wakers.borrow_mut()) {
            waker.wake();
        }
    }

    pub(crate) fn on_cancel(&self, callback: impl FnOnce() + 'static) {
        if self.is_cancelled() {
            callback();
        } else {
            self.state.callbacks.borrow_mut().push(Box::new(callback));
        }
    }

    pub fn wait(&self) -> Cancellation {
        Cancellation {
            token: self.clone(),
        }
    }
}

pub struct Cancellation {
    token: CancelToken,
}

impl Future for Cancellation {
    type Output = ();

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<()> {
        if self.token.is_cancelled() {
            Poll::Ready(())
        } else {
            self.token
                .state
                .wakers
                .borrow_mut()
                .push(cx.waker().clone());
            Poll::Pending
        }
    }
}

/// Resolution returned by a contribution: immediate actions or an asynchronous query.
pub enum MenuResolve {
    Actions(Vec<MenuAction>),
    Future(LocalBoxFuture<'static, Result<Vec<MenuAction>, ()>>),
}

impl From<Vec<MenuAction>> for MenuResolve {
    fn from(actions: Vec<MenuAction>) -> Self {
        Self::Actions(actions)
    }
}

type Observe = Rc<dyn Fn(&Value) -> Vec<Rc<dyn Observable>>>;
type Resolve = Rc<dyn Fn(&Value, CancelToken) -> MenuResolve>;

/// A namespaced contribution, ordered within its target family.
pub struct MenuContribution {
    pub id: String,
    pub target: String,
    pub order: i32,
    /// Reactive inputs that re-resolve actions for the same captured target.
    pub observe: Option<Observe>,
    /// Resolve available actions; the token is cancelled on dismissal, unload, or replacement.
    pub resolve: Resolve,
}

impl MenuContribution {
    pub fn synchronous(
        id: impl Into<String>,
        target: impl Into<String>,
        order: i32,
        resolve: impl Fn(&Value) -> Vec<MenuAction> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            target: target.into(),
            order,
            observe: None,
            resolve: Rc::new(move |value, _| MenuResolve::Actions(resolve(value))),
        }
    }
}

struct Provider {
    id: String,
    kind: String,
    order: i32,
    lifetime: CancelToken,
    observe: Option<Observe>,
    resolve: Resolve,
}

impl Provider {
    fn active(&self) -> bool {
        !self.lifetime.is_cancelled()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    Disposed,
    DuplicateContribution(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disposed => f.write_str("Menu registry is disposed"),
            Self::DuplicateContribution(key) => {
                write!(f, "Duplicate menu contribution: {key}")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

struct RegistryInner {
    kinds: SnapshotStore<Vec<String>>,
    providers: RefCell<BTreeMap<String, Rc<Provider>>>,
    occurrences: RefCell<Vec<Weak<OccurrenceInner>>>,
    disposed: Cell<bool>,
    runtime: MenuRuntime,
}

impl RegistryInner {
    fn publish_kinds(&self) {
        let mut kinds: Vec<_> = self
            .providers
            .borrow()
            .values()
            .map(|provider| provider.kind.clone())
            .collect();
        kinds.sort();
        kinds.dedup();
        if *self.kinds.snapshot() != kinds {
            self.kinds.set(kinds);
        }
    }
}

/// Registration lifetime. Dropping it withdraws the contribution exactly once.
pub struct MenuContributionRegistration {
    registry: Weak<RegistryInner>,
    key: String,
    provider: Rc<Provider>,
    active: Cell<bool>,
}

impl MenuContributionRegistration {
    /// Withdraw now; dropping later is a no-op.
    pub fn unregister(&self) {
        if !self.active.replace(false) {
            return;
        }
        if let Some(registry) = self.registry.upgrade() {
            registry.providers.borrow_mut().remove(&self.key);
            registry.publish_kinds();
        }
        self.provider.lifetime.cancel();
    }
}

impl Drop for MenuContributionRegistration {
    fn drop(&mut self) {
        self.unregister();
    }
}

/// React-free contribution registry. Every occurrence captures the providers registered at opening.
pub struct MenuRegistry {
    inner: Rc<RegistryInner>,
}

impl MenuRegistry {
    pub fn new(runtime: MenuRuntime) -> Self {
        Self {
            inner: Rc::new(RegistryInner {
                kinds: SnapshotStore::new(Vec::new()),
                providers: RefCell::new(BTreeMap::new()),
                occurrences: RefCell::new(Vec::new()),
                disposed: Cell::new(false),
                runtime,
            }),
        }
    }

    /// Registered target kinds, independent of asynchronous action availability.
    pub fn registered_kinds(&self) -> SnapshotStore<Vec<String>> {
        self.inner.kinds.clone()
    }

    pub fn register(
        &self,
        contribution: MenuContribution,
    ) -> Result<MenuContributionRegistration, RegistryError> {
        if self.inner.disposed.get() {
            return Err(RegistryError::Disposed);
        }
        let key = format!(
            "{}/{}",
            encode_uri_component(&contribution.target),
            encode_uri_component(&contribution.id)
        );
        if self.inner.providers.borrow().contains_key(&key) {
            return Err(RegistryError::DuplicateContribution(key));
        }
        let provider = Rc::new(Provider {
            id: contribution.id,
            kind: contribution.target,
            order: contribution.order,
            lifetime: CancelToken::new(),
            observe: contribution.observe,
            resolve: contribution.resolve,
        });
        self.inner
            .providers
            .borrow_mut()
            .insert(key.clone(), provider.clone());
        self.inner.publish_kinds();
        Ok(MenuContributionRegistration {
            registry: Rc::downgrade(&self.inner),
            key,
            provider,
            active: Cell::new(true),
        })
    }

    /// Resolve an independently owned occurrence.
    pub fn resolve(&self, target: ContextMenuTarget) -> Result<MenuResolution, RegistryError> {
        if self.inner.disposed.get() {
            return Err(RegistryError::Disposed);
        }
        let mut providers: Vec<_> = self
            .inner
            .providers
            .borrow()
            .values()
            .filter(|provider| provider.kind == target.kind)
            .cloned()
            .collect();
        providers.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.id.cmp(&right.id))
        });
        let inner = OccurrenceInner::new(target, providers, self.inner.runtime.clone());
        self.inner
            .occurrences
            .borrow_mut()
            .push(Rc::downgrade(&inner));
        start_occurrence(&inner);
        Ok(MenuResolution { inner })
    }

    /// Cancel every occurrence and reject further registrations or resolutions.
    pub fn dispose(&self) {
        if self.inner.disposed.replace(true) {
            return;
        }
        let occurrences: Vec<_> = self
            .inner
            .occurrences
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for occurrence in occurrences {
            dispose_occurrence(&occurrence);
        }
        let providers: Vec<_> = self.inner.providers.borrow().values().cloned().collect();
        for provider in providers {
            provider.lifetime.cancel();
        }
        self.inner.providers.borrow_mut().clear();
        self.inner.occurrences.borrow_mut().clear();
        self.inner.publish_kinds();
    }
}

impl Drop for MenuRegistry {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct RegisteredAction {
    provider: Rc<Provider>,
    action: MenuAction,
}

struct ProviderOccurrence {
    provider: Rc<Provider>,
    preparation: RefCell<Option<CancelToken>>,
    action_ids: RefCell<Vec<String>>,
    subscriptions: RefCell<Vec<Subscription>>,
    withdrawn: Cell<bool>,
    generation: Cell<u64>,
}

struct OccurrenceInner {
    target: ContextMenuTarget,
    lifetime: CancelToken,
    source: SnapshotStore<Vec<MenuActionView>>,
    providers: RefCell<Vec<Rc<ProviderOccurrence>>>,
    ordered_providers: Vec<Rc<Provider>>,
    resolved: RefCell<HashMap<usize, Vec<MenuActionView>>>,
    callbacks: RefCell<HashMap<String, RegisteredAction>>,
    pending_tasks: Cell<usize>,
    initializing: Cell<bool>,
    ready_sender: RefCell<Option<oneshot::Sender<()>>>,
    ready: Shared<oneshot::Receiver<()>>,
    runtime: MenuRuntime,
}

impl OccurrenceInner {
    fn new(
        target: ContextMenuTarget,
        providers: Vec<Rc<Provider>>,
        runtime: MenuRuntime,
    ) -> Rc<Self> {
        let (ready_sender, receiver) = oneshot::channel();
        Rc::new(Self {
            target,
            lifetime: CancelToken::new(),
            source: SnapshotStore::new(Vec::new()),
            providers: RefCell::new(Vec::new()),
            ordered_providers: providers,
            resolved: RefCell::new(HashMap::new()),
            callbacks: RefCell::new(HashMap::new()),
            pending_tasks: Cell::new(0),
            initializing: Cell::new(true),
            ready_sender: RefCell::new(Some(ready_sender)),
            ready: receiver.shared(),
            runtime,
        })
    }

    fn complete_ready(&self) {
        if self.initializing.get() || self.pending_tasks.get() != 0 {
            return;
        }
        if let Some(sender) = self.ready_sender.borrow_mut().take() {
            let _ = sender.send(());
        }
    }

    fn settle_ready(&self) {
        if let Some(sender) = self.ready_sender.borrow_mut().take() {
            let _ = sender.send(());
        }
    }
}

/// Independent menu occurrence used by custom renderers and embedded menus.
pub struct MenuResolution {
    inner: Rc<OccurrenceInner>,
}

impl MenuResolution {
    /// Immutable presentation after each provider settles, updates, or is withdrawn.
    pub fn source(&self) -> SnapshotStore<Vec<MenuActionView>> {
        self.inner.source.clone()
    }

    /// Settles when all opening contributions have completed or been withdrawn.
    pub fn ready(&self) -> LocalBoxFuture<'static, ()> {
        self.inner.ready.clone().map(|_| ()).boxed_local()
    }

    /// Select once; disposed or removed contributions cannot execute.
    pub fn select(&self, id: &str) {
        let selected = self
            .inner
            .callbacks
            .borrow()
            .get(id)
            .map(|selected| (selected.provider.clone(), selected.action.clone()));
        let Some((provider, action)) = selected else {
            return;
        };
        if self.inner.lifetime.is_cancelled()
            || !provider.active()
            || action.disabled == Some(true)
            || action.children.is_some()
        {
            return;
        }
        let run = action.run.clone();
        let failure_label = action.failure_label.clone();
        dispose_occurrence(&self.inner);
        let Some(run) = run else {
            return;
        };
        let future = catch_unwind(AssertUnwindSafe(|| run()));
        let failed = self.inner.runtime.failed.clone();
        match future {
            Ok(future) => self.inner.runtime.spawner.spawn(Box::pin(async move {
                if future.await.is_err() {
                    failed(failure_label);
                }
            })),
            Err(_) => failed(failure_label),
        }
    }

    /// Cancel metadata queries and discard callbacks.
    pub fn dispose(&self) {
        dispose_occurrence(&self.inner);
    }
}

impl Drop for MenuResolution {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn start_occurrence(occurrence: &Rc<OccurrenceInner>) {
    let states: Vec<_> = occurrence
        .ordered_providers
        .iter()
        .map(|provider| {
            Rc::new(ProviderOccurrence {
                provider: provider.clone(),
                preparation: RefCell::new(None),
                action_ids: RefCell::new(Vec::new()),
                subscriptions: RefCell::new(Vec::new()),
                withdrawn: Cell::new(false),
                generation: Cell::new(0),
            })
        })
        .collect();
    *occurrence.providers.borrow_mut() = states;

    for index in 0..occurrence.ordered_providers.len() {
        let weak = Rc::downgrade(occurrence);
        occurrence.ordered_providers[index]
            .lifetime
            .on_cancel(move || {
                if let Some(occurrence) = weak.upgrade() {
                    withdraw_provider(&occurrence, index);
                }
            });
        observe_and_prepare(occurrence, index);
    }
    occurrence.initializing.set(false);
    occurrence.complete_ready();
}

fn observe_and_prepare(occurrence: &Rc<OccurrenceInner>, index: usize) {
    let Some(state) = occurrence.providers.borrow().get(index).cloned() else {
        return;
    };
    if occurrence.lifetime.is_cancelled() || !state.provider.active() {
        return;
    }
    let observed = state
        .provider
        .observe
        .as_ref()
        .map(|observe| catch_unwind(AssertUnwindSafe(|| observe(&occurrence.target.value))));
    let mut failed_observation = false;
    if let Some(observed) = observed {
        match observed {
            Ok(inputs) => {
                for input in inputs {
                    let weak = Rc::downgrade(occurrence);
                    let subscription = catch_unwind(AssertUnwindSafe(|| {
                        input.subscribe(Rc::new(move || {
                            if let Some(occurrence) = weak.upgrade() {
                                prepare(&occurrence, index);
                            }
                        }))
                    }));
                    match subscription {
                        Ok(subscription) => state.subscriptions.borrow_mut().push(subscription),
                        Err(_) => {
                            failed_observation = true;
                            break;
                        }
                    }
                }
            }
            Err(_) => failed_observation = true,
        }
    }
    if failed_observation {
        if !occurrence.lifetime.is_cancelled() && state.provider.active() {
            (occurrence.runtime.failed)(None);
        }
        return;
    }
    prepare(occurrence, index);
}

fn prepare(occurrence: &Rc<OccurrenceInner>, index: usize) {
    let Some(state) = occurrence.providers.borrow().get(index).cloned() else {
        return;
    };
    if occurrence.lifetime.is_cancelled() || state.withdrawn.get() || !state.provider.active() {
        return;
    }
    if let Some(previous) = state.preparation.borrow_mut().take() {
        previous.cancel();
    }
    let token = CancelToken::new();
    *state.preparation.borrow_mut() = Some(token.clone());
    let generation = state.generation.get() + 1;
    state.generation.set(generation);
    let resolve = state.provider.resolve.clone();
    let target = occurrence.target.value.clone();
    let outcome = catch_unwind(AssertUnwindSafe(|| resolve(&target, token.clone())));
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(_) => {
            if !token.is_cancelled() {
                clear_provider(occurrence, index);
                (occurrence.runtime.failed)(None);
            }
            return;
        }
    };
    match outcome {
        MenuResolve::Actions(actions) => {
            accept_actions(occurrence, index, generation, token, actions)
        }
        MenuResolve::Future(query) => {
            clear_provider(occurrence, index);
            occurrence
                .pending_tasks
                .set(occurrence.pending_tasks.get() + 1);
            let timeout = (occurrence.runtime.timeout_ms)().map_or_else(
                || future::pending::<()>().boxed_local(),
                |ms| (occurrence.runtime.sleep)(Duration::from_millis(ms)),
            );
            let weak = Rc::downgrade(occurrence);
            let task = async move {
                let mut cancelled = token.wait().map(|_| PreparationOutcome::Cancelled).fuse();
                let mut timed_out = timeout.map(|_| PreparationOutcome::TimedOut).fuse();
                let mut resolved = query.map(PreparationOutcome::Resolved).fuse();
                let outcome = select_biased! {
                    outcome = cancelled => outcome,
                    outcome = timed_out => outcome,
                    outcome = resolved => outcome,
                };
                if let Some(occurrence) = weak.upgrade() {
                    finish_async_preparation(&occurrence, index, generation, token, outcome);
                }
            };
            occurrence.runtime.spawner.spawn(task.boxed_local());
        }
    }
}

enum PreparationOutcome {
    Cancelled,
    TimedOut,
    Resolved(Result<Vec<MenuAction>, ()>),
}

fn current_preparation(
    occurrence: &OccurrenceInner,
    index: usize,
    generation: u64,
    token: &CancelToken,
) -> bool {
    !occurrence.lifetime.is_cancelled()
        && occurrence
            .providers
            .borrow()
            .get(index)
            .is_some_and(|state| {
                !state.withdrawn.get()
                    && state.provider.active()
                    && state.generation.get() == generation
                    && state
                        .preparation
                        .borrow()
                        .as_ref()
                        .is_some_and(|current| Rc::ptr_eq(&current.state, &token.state))
            })
}

fn finish_async_preparation(
    occurrence: &Rc<OccurrenceInner>,
    index: usize,
    generation: u64,
    token: CancelToken,
    outcome: PreparationOutcome,
) {
    match outcome {
        PreparationOutcome::Cancelled => {}
        PreparationOutcome::TimedOut => {
            if current_preparation(occurrence, index, generation, &token) {
                token.cancel();
                (occurrence.runtime.failed)(None);
            }
        }
        PreparationOutcome::Resolved(Ok(actions)) => {
            accept_actions(occurrence, index, generation, token, actions);
        }
        PreparationOutcome::Resolved(Err(())) => {
            if current_preparation(occurrence, index, generation, &token) {
                (occurrence.runtime.failed)(None);
            }
        }
    }
    occurrence
        .pending_tasks
        .set(occurrence.pending_tasks.get().saturating_sub(1));
    occurrence.complete_ready();
}

fn project_actions(
    provider: &Provider,
    actions: Vec<MenuAction>,
) -> Result<(Vec<MenuActionView>, Vec<(String, MenuAction)>), String> {
    let mut seen = HashSet::new();
    let mut callbacks = Vec::new();

    fn project(
        action: MenuAction,
        parent: &str,
        seen: &mut HashSet<String>,
        callbacks: &mut Vec<(String, MenuAction)>,
    ) -> Result<MenuActionView, String> {
        let id = format!("{parent}/{}", encode_uri_component(&action.id));
        if !seen.insert(id.clone()) {
            return Err(format!("Duplicate menu action: {id}"));
        }
        let children = action
            .children
            .clone()
            .map(|children| {
                children
                    .into_iter()
                    .map(|child| project(child, &id, seen, callbacks))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        callbacks.push((id.clone(), action.clone()));
        Ok(MenuActionView {
            id,
            label: action.label,
            command_id: action.command_id,
            disabled: action.disabled,
            icon: action.icon,
            danger: action.danger,
            separator_before: action.separator_before,
            after_content: action.after_content,
            children,
        })
    }

    let root = encode_uri_component(&provider.id);
    let views = actions
        .into_iter()
        .map(|action| project(action, &root, &mut seen, &mut callbacks))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((views, callbacks))
}

fn accept_actions(
    occurrence: &Rc<OccurrenceInner>,
    index: usize,
    generation: u64,
    token: CancelToken,
    actions: Vec<MenuAction>,
) {
    if !current_preparation(occurrence, index, generation, &token) {
        return;
    }
    let Some(state) = occurrence.providers.borrow().get(index).cloned() else {
        return;
    };
    match project_actions(&state.provider, actions) {
        Ok((views, callbacks)) => {
            for id in state.action_ids.borrow().iter() {
                occurrence.callbacks.borrow_mut().remove(id);
            }
            let mut ids = Vec::new();
            for (id, action) in callbacks {
                occurrence.callbacks.borrow_mut().insert(
                    id.clone(),
                    RegisteredAction {
                        provider: state.provider.clone(),
                        action,
                    },
                );
                ids.push(id);
            }
            *state.action_ids.borrow_mut() = ids;
            occurrence.resolved.borrow_mut().insert(index, views);
            refresh(occurrence);
        }
        Err(_) => {
            clear_provider(occurrence, index);
            if !token.is_cancelled() {
                (occurrence.runtime.failed)(None);
            }
        }
    }
}

fn clear_provider(occurrence: &Rc<OccurrenceInner>, index: usize) {
    let Some(state) = occurrence.providers.borrow().get(index).cloned() else {
        return;
    };
    for id in state.action_ids.borrow_mut().drain(..) {
        occurrence.callbacks.borrow_mut().remove(&id);
    }
    occurrence.resolved.borrow_mut().remove(&index);
    refresh(occurrence);
}

fn refresh(occurrence: &Rc<OccurrenceInner>) {
    let mut items = Vec::new();
    for (index, state) in occurrence.providers.borrow().iter().enumerate() {
        if state.provider.active() && !state.withdrawn.get() {
            items.extend(
                occurrence
                    .resolved
                    .borrow()
                    .get(&index)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
    }
    occurrence.source.set(items);
}

fn withdraw_provider(occurrence: &Rc<OccurrenceInner>, index: usize) {
    let Some(state) = occurrence.providers.borrow().get(index).cloned() else {
        return;
    };
    if state.withdrawn.replace(true) {
        return;
    }
    if let Some(preparation) = state.preparation.borrow_mut().take() {
        preparation.cancel();
    }
    state.subscriptions.borrow_mut().clear();
    clear_provider(occurrence, index);
}

fn dispose_occurrence(occurrence: &Rc<OccurrenceInner>) {
    if occurrence.lifetime.is_cancelled() {
        return;
    }
    occurrence.lifetime.cancel();
    let count = occurrence.providers.borrow().len();
    for index in 0..count {
        withdraw_provider(occurrence, index);
    }
    occurrence.callbacks.borrow_mut().clear();
    occurrence.settle_ready();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u138a::types::sync_run;
    use dsh_prelude::{
        futures::{executor::LocalPool, task::LocalSpawnExt as _},
        serde_json::json,
    };

    struct PoolSpawner(dsh_prelude::futures::executor::LocalSpawner);

    impl LocalSpawner for PoolSpawner {
        fn spawn(&self, task: LocalBoxFuture<'static, ()>) {
            self.0.spawn_local(task).unwrap();
        }
    }

    fn fixture() -> (LocalPool, MenuRegistry, Rc<RefCell<Vec<Option<String>>>>) {
        let pool = LocalPool::new();
        let failures = Rc::new(RefCell::new(Vec::new()));
        let sink = failures.clone();
        let runtime = MenuRuntime {
            spawner: Rc::new(PoolSpawner(pool.spawner())),
            sleep: Rc::new(|_| future::pending().boxed_local()),
            timeout_ms: Rc::new(|| None),
            failed: Rc::new(move |message| sink.borrow_mut().push(message)),
        };
        (pool, MenuRegistry::new(runtime), failures)
    }

    fn target() -> ContextMenuTarget {
        ContextMenuTarget::new("extension", json!({"id":"clicked"}))
    }

    #[test]
    fn kinds_publish_without_resolving_and_dispose_is_idempotent() {
        let (_pool, registry, _failures) = fixture();
        let calls = Rc::new(Cell::new(0));
        let resolve_calls = calls.clone();
        let contribution = MenuContribution::synchronous("first", "extension", 0, move |_| {
            resolve_calls.set(resolve_calls.get() + 1);
            Vec::new()
        });
        let registration = registry.register(contribution).unwrap();
        assert_eq!(*registry.registered_kinds().snapshot(), ["extension"]);
        registration.unregister();
        registration.unregister();
        assert!(registry.registered_kinds().snapshot().is_empty());
        assert_eq!(calls.get(), 0);
        registry.dispose();
        assert!(matches!(
            registry.register(MenuContribution::synchronous(
                "x",
                "extension",
                0,
                |_| vec![]
            )),
            Err(RegistryError::Disposed)
        ));
    }

    #[test]
    fn synchronous_actions_are_ordered_encoded_and_execute_once() {
        let (_pool, registry, _failures) = fixture();
        let runs = Rc::new(Cell::new(0));
        let run_count = runs.clone();
        let mut action = MenuAction::new("open pane/1", "Open");
        action.run = Some(sync_run(move || {
            run_count.set(run_count.get() + 1);
        }));
        let _z = registry.register(MenuContribution::synchronous("z", "extension", 1, |_| {
            vec![MenuAction::new("none", "None")]
        }));
        let _a = registry.register(MenuContribution::synchronous(
            "a",
            "extension",
            1,
            move |_| vec![action.clone()],
        ));
        let menu = registry.resolve(target()).unwrap();
        let snapshot = menu.source().snapshot();
        let ids: Vec<_> = snapshot.iter().map(|action| action.id.as_str()).collect();
        assert_eq!(ids, ["a/open%20pane%2F1", "z/none"]);
        menu.select("a/open%20pane%2F1");
        menu.select("a/open%20pane%2F1");
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn duplicate_actions_are_contained_and_fail_visibly() {
        let (_pool, registry, failures) = fixture();
        let _good = registry.register(MenuContribution::synchronous(
            "good",
            "extension",
            0,
            |_| vec![MenuAction::new("a", "A")],
        ));
        let _bad = registry.register(MenuContribution::synchronous("bad", "extension", 1, |_| {
            vec![MenuAction::new("a", "A"), MenuAction::new("a", "B")]
        }));
        let menu = registry.resolve(target()).unwrap();
        let snapshot = menu.source().snapshot();
        let ids: Vec<_> = snapshot.iter().map(|action| action.id.as_str()).collect();
        assert_eq!(ids, ["good/a"]);
        assert_eq!(failures.borrow().len(), 1);
    }

    #[test]
    fn observed_updates_replace_callbacks_and_unregister_detaches_inputs() {
        let (mut pool, registry, _failures) = fixture();
        let input = SnapshotStore::new("first".to_string());
        let observed = input.clone();
        let resolve_input = input.clone();
        let registration = registry
            .register(MenuContribution {
                id: "live".into(),
                target: "extension".into(),
                order: 0,
                observe: Some(Rc::new(move |_| {
                    vec![Rc::new(observed.clone()) as Rc<dyn Observable>]
                })),
                resolve: Rc::new(move |_, _| {
                    let value = (*resolve_input.snapshot()).clone();
                    MenuResolve::Actions(vec![MenuAction::new(value, "Live")])
                }),
            })
            .unwrap();
        let menu = registry.resolve(target()).unwrap();
        input.set("second".into());
        assert_eq!(menu.source().snapshot()[0].id, "live/second");
        drop(registration);
        assert!(menu.source().snapshot().is_empty());
        input.set("third".into());
        assert!(menu.source().snapshot().is_empty());
        pool.run_until(future::ready(()));
    }
    #[test]
    fn disposal_cancels_pending_metadata_without_reporting_failure() {
        let (mut pool, registry, failures) = fixture();
        let signals = Rc::new(RefCell::new(Vec::new()));
        let captured = signals.clone();
        let _registration = registry
            .register(MenuContribution {
                id: "slow".into(),
                target: "extension".into(),
                order: 0,
                observe: None,
                resolve: Rc::new(move |_, signal| {
                    captured.borrow_mut().push(signal);
                    MenuResolve::Future(future::pending().boxed_local())
                }),
            })
            .unwrap();
        let menu = registry.resolve(target()).unwrap();
        menu.dispose();
        assert!(signals.borrow()[0].is_cancelled());
        pool.run();
        assert!(failures.borrow().is_empty());
    }

    #[test]
    fn deadline_omits_pending_provider_and_settles_ready() {
        let pool = LocalPool::new();
        let failures = Rc::new(RefCell::new(Vec::new()));
        let sink = failures.clone();
        let runtime = MenuRuntime {
            spawner: Rc::new(PoolSpawner(pool.spawner())),
            sleep: Rc::new(|_| future::ready(()).boxed_local()),
            timeout_ms: Rc::new(|| Some(50)),
            failed: Rc::new(move |message| sink.borrow_mut().push(message)),
        };
        let registry = MenuRegistry::new(runtime);
        let signals = Rc::new(RefCell::new(Vec::new()));
        let captured = signals.clone();
        let _slow = registry
            .register(MenuContribution {
                id: "slow".into(),
                target: "extension".into(),
                order: 0,
                observe: None,
                resolve: Rc::new(move |_, signal| {
                    captured.borrow_mut().push(signal);
                    MenuResolve::Future(future::pending().boxed_local())
                }),
            })
            .unwrap();
        let _ready = registry.register(MenuContribution::synchronous(
            "ready",
            "extension",
            1,
            |_| vec![MenuAction::new("copy", "Copy")],
        ));
        let menu = registry.resolve(target()).unwrap();
        let mut pool = pool;
        pool.run_until(menu.ready());
        assert!(signals.borrow()[0].is_cancelled());
        let snapshot = menu.source().snapshot();
        let labels: Vec<_> = snapshot
            .iter()
            .map(|action| action.label.as_str())
            .collect();
        assert_eq!(labels, ["Copy"]);
        assert_eq!(failures.borrow().len(), 1);
    }

    #[test]
    fn async_resolution_publishes_nested_ids_and_rejection_reports_failure() {
        let (mut pool, registry, failures) = fixture();
        let _good = registry
            .register(MenuContribution {
                id: "async".into(),
                target: "extension".into(),
                order: 0,
                observe: None,
                resolve: Rc::new(|_, _| {
                    MenuResolve::Future(
                        async {
                            let mut parent = MenuAction::new("parent", "Parent");
                            parent.children = Some(vec![MenuAction::new("child", "Child")]);
                            Ok(vec![parent])
                        }
                        .boxed_local(),
                    )
                }),
            })
            .unwrap();
        let _bad = registry
            .register(MenuContribution {
                id: "rejected".into(),
                target: "extension".into(),
                order: 1,
                observe: None,
                resolve: Rc::new(|_, _| MenuResolve::Future(async { Err(()) }.boxed_local())),
            })
            .unwrap();
        let menu = registry.resolve(target()).unwrap();
        pool.run_until(menu.ready());
        let snapshot = menu.source().snapshot();
        assert_eq!(snapshot[0].id, "async/parent");
        assert_eq!(
            snapshot[0].children.as_ref().unwrap()[0].id,
            "async/parent/child"
        );
        assert_eq!(failures.borrow().len(), 1);
        menu.select("async/parent");
        menu.select("async/parent/child");
    }
}
