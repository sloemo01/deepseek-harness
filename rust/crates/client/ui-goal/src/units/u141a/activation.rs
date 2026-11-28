//! Process-local goal activation source with the oracle's read/event ordering.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use dsh_prelude::futures::{FutureExt, future::LocalBoxFuture};

use super::{Activation, GoalProjection, GoalRef, GoalView, active_ref};

/// Exact live activation edge delivered by the Remote transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivation {
    pub id: String,
    pub revision: u64,
    pub activation: Activation,
}

/// Process-local activation matched by id and revision; activation is absent
/// while only the projected CAS ref is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivationSnapshot {
    pub id: Option<String>,
    pub revision: Option<u64>,
    pub activation: Option<Activation>,
}

/// Compare two empty-or-populated activation snapshots by value.
pub fn same_snapshot(left: &ActivationSnapshot, right: &ActivationSnapshot) -> bool {
    left == right
}

impl ActivationSnapshot {
    fn reference(reference: &GoalRef) -> Self {
        Self {
            id: Some(reference.id.clone()),
            revision: Some(reference.revision),
            activation: None,
        }
    }

    fn live(live: &LiveActivation) -> Self {
        Self {
            id: Some(live.id.clone()),
            revision: Some(live.revision),
            activation: Some(live.activation),
        }
    }

    pub fn activation_for(&self, reference: &GoalRef) -> Option<Activation> {
        (self.id.as_deref() == Some(reference.id.as_str())
            && self.revision == Some(reference.revision))
        .then_some(self.activation)
        .flatten()
    }
}

/// One authoritative read settlement. A remote result failure is silent in the
/// strip; only a rejected read future is reported through the host warning sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivationRead {
    Succeeded(Option<GoalView>),
    RemoteFailure { code: String, message: String },
    Rejected(String),
}

/// Session/projection/Remote/executor surface required by the activation source.
pub trait ActivationHost {
    fn projection(&self) -> Option<GoalProjection>;
    fn running(&self) -> bool;
    fn subscribe_projection(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
    fn subscribe_running(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
    fn subscribe_activation(
        &self,
        listener: Rc<dyn Fn(Option<LiveActivation>)>,
    ) -> Box<dyn FnOnce()>;
    fn subscribe_reset(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
    fn read_goal(&self) -> LocalBoxFuture<'static, ActivationRead>;
    fn spawn(&self, task: LocalBoxFuture<'static, ()>);
    fn warn_read_failure(&self, error: &str);
}

struct State {
    snapshot: ActivationSnapshot,
    subscriptions: usize,
    disposers: Vec<Box<dyn FnOnce()>>,
    running: bool,
    event_epoch: u64,
    projection_epoch: u64,
    read_epoch: u64,
    next_listener: u64,
    listeners: BTreeMap<u64, Rc<dyn Fn()>>,
}

struct Inner {
    host: Rc<dyn ActivationHost>,
    state: RefCell<State>,
}

impl Inner {
    fn publish(&self, next: ActivationSnapshot) {
        let listeners = {
            let mut state = self.state.borrow_mut();
            if state.snapshot == next {
                return;
            }
            state.snapshot = next;
            state.listeners.values().cloned().collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    fn start_read(self: &Rc<Self>, reference: Option<GoalRef>) {
        if reference.is_none() {
            return;
        }
        let (read, started_at_event, started_at_projection) = {
            let mut state = self.state.borrow_mut();
            state.read_epoch += 1;
            (state.read_epoch, state.event_epoch, state.projection_epoch)
        };
        let future = self.host.read_goal();
        let weak = Rc::downgrade(self);
        self.host.spawn(
            async move {
                let result = future.await;
                let Some(inner) = weak.upgrade() else { return };
                if let ActivationRead::Rejected(error) = &result {
                    inner.host.warn_read_failure(error);
                    return;
                }
                {
                    let state = inner.state.borrow();
                    if read != state.read_epoch
                        || started_at_event != state.event_epoch
                        || started_at_projection != state.projection_epoch
                    {
                        return;
                    }
                }
                match result {
                    ActivationRead::Succeeded(Some(goal)) => {
                        inner.publish(ActivationSnapshot {
                            id: Some(goal.snapshot.id),
                            revision: Some(goal.snapshot.revision),
                            activation: Some(goal.activation),
                        });
                    }
                    ActivationRead::Succeeded(None) => {
                        if active_ref(inner.host.projection().as_ref()).is_none() {
                            inner.publish(ActivationSnapshot::default());
                        }
                    }
                    ActivationRead::RemoteFailure { .. } | ActivationRead::Rejected(_) => {}
                }
            }
            .boxed_local(),
        );
    }

    fn refresh_projection(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            state.projection_epoch += 1;
        }
        let reference = active_ref(self.host.projection().as_ref());
        match reference {
            None => {
                if self.state.borrow().snapshot.id.is_some() {
                    self.publish(ActivationSnapshot::default());
                }
            }
            Some(reference) => {
                let changed = {
                    let state = self.state.borrow();
                    state.snapshot.id.as_deref() != Some(reference.id.as_str())
                        || state.snapshot.revision != Some(reference.revision)
                };
                if changed {
                    self.publish(ActivationSnapshot::reference(&reference));
                }
                self.start_read(Some(reference));
            }
        }
    }

    fn on_activation(&self, goal: Option<LiveActivation>) {
        {
            let mut state = self.state.borrow_mut();
            state.event_epoch += 1;
            state.read_epoch += 1;
        }
        self.publish(match goal {
            None => ActivationSnapshot::default(),
            Some(goal) => ActivationSnapshot::live(&goal),
        });
    }

    fn on_running(self: &Rc<Self>) {
        let next = self.host.running();
        let changed = {
            let mut state = self.state.borrow_mut();
            if next == state.running {
                false
            } else {
                state.running = next;
                true
            }
        };
        if changed {
            self.start_read(active_ref(self.host.projection().as_ref()));
        }
    }

    fn on_reset(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            state.event_epoch += 1;
            state.projection_epoch += 1;
        }
        self.start_read(active_ref(self.host.projection().as_ref()));
    }

    fn start(self: &Rc<Self>) {
        let weak: Weak<Inner> = Rc::downgrade(self);
        let projection = self.host.subscribe_projection(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.refresh_projection();
            }
        }));
        let weak: Weak<Inner> = Rc::downgrade(self);
        let running = self.host.subscribe_running(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.on_running();
            }
        }));
        let weak: Weak<Inner> = Rc::downgrade(self);
        let activation = self.host.subscribe_activation(Rc::new(move |goal| {
            if let Some(inner) = weak.upgrade() {
                inner.on_activation(goal);
            }
        }));
        let weak: Weak<Inner> = Rc::downgrade(self);
        let reset = self.host.subscribe_reset(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.on_reset();
            }
        }));
        {
            let mut state = self.state.borrow_mut();
            state.disposers = vec![projection, running, activation, reset];
            state.running = self.host.running();
        }
        self.refresh_projection();
    }

    fn stop(&self) {
        let disposers = {
            let mut state = self.state.borrow_mut();
            std::mem::take(&mut state.disposers)
        };
        for dispose in disposers {
            dispose();
        }
        self.state.borrow_mut().read_epoch += 1;
    }
}

/// One registrant-private activation observable. Work starts with the first
/// observer and all upstream subscriptions end with the last observer.
#[derive(Clone)]
pub struct GoalActivationSource {
    inner: Rc<Inner>,
}

/// Create one registrant-private activation source.
pub fn create_goal_activation_source(host: Rc<dyn ActivationHost>) -> GoalActivationSource {
    GoalActivationSource::new(host)
}

impl GoalActivationSource {
    pub fn new(host: Rc<dyn ActivationHost>) -> Self {
        let running = host.running();
        Self {
            inner: Rc::new(Inner {
                host,
                state: RefCell::new(State {
                    snapshot: ActivationSnapshot::default(),
                    subscriptions: 0,
                    disposers: Vec::new(),
                    running,
                    event_epoch: 0,
                    projection_epoch: 0,
                    read_epoch: 0,
                    next_listener: 0,
                    listeners: BTreeMap::new(),
                }),
            }),
        }
    }

    pub fn snapshot(&self) -> ActivationSnapshot {
        self.inner.state.borrow().snapshot.clone()
    }

    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        let (key, first) = {
            let mut state = self.inner.state.borrow_mut();
            let key = state.next_listener;
            state.next_listener += 1;
            state.listeners.insert(key, listener);
            (key, state.subscriptions == 0)
        };
        if first {
            self.inner.start();
        }
        self.inner.state.borrow_mut().subscriptions += 1;
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || {
            let Some(inner) = weak.upgrade() else { return };
            let last = {
                let mut state = inner.state.borrow_mut();
                state.listeners.remove(&key);
                state.subscriptions = state.subscriptions.saturating_sub(1);
                state.subscriptions == 0
            };
            if last {
                inner.stop();
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u141a::{GoalProjection, GoalSnapshot, Phase};
    use dsh_prelude::futures::{channel::oneshot, executor::LocalPool, task::LocalSpawnExt};
    use std::cell::Cell;

    fn projection(revision: u64) -> GoalProjection {
        GoalProjection {
            goal: GoalSnapshot {
                id: "g-1".into(),
                revision,
                objective: "ship it".into(),
                phase: Phase::Active,
                blocked_reason: None,
                max_goal_rounds: 8,
            },
            rounds_started: 0,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn view(activation: Activation, revision: u64) -> GoalView {
        GoalView {
            snapshot: projection(revision).goal,
            rounds_started: 0,
            created_at: 1,
            updated_at: 1,
            activation,
        }
    }

    struct Host {
        spawner: dsh_prelude::futures::executor::LocalSpawner,
        projection: RefCell<Option<GoalProjection>>,
        running: Cell<bool>,
        projection_listeners: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
        running_listeners: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
        activation_listeners: Rc<RefCell<Vec<Rc<dyn Fn(Option<LiveActivation>)>>>>,
        reset_listeners: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
        reads: RefCell<Vec<oneshot::Receiver<ActivationRead>>>,
        warnings: RefCell<Vec<String>>,
    }

    impl Host {
        fn new(pool: &LocalPool, projection: Option<GoalProjection>) -> Rc<Self> {
            Rc::new(Self {
                spawner: pool.spawner(),
                projection: RefCell::new(projection),
                running: Cell::new(false),
                projection_listeners: Rc::new(RefCell::new(vec![])),
                running_listeners: Rc::new(RefCell::new(vec![])),
                activation_listeners: Rc::new(RefCell::new(vec![])),
                reset_listeners: Rc::new(RefCell::new(vec![])),
                reads: RefCell::new(vec![]),
                warnings: RefCell::new(vec![]),
            })
        }

        fn emit_projection(&self, projection: Option<GoalProjection>) {
            *self.projection.borrow_mut() = projection;
            for listener in self.projection_listeners.borrow().iter() {
                listener();
            }
        }

        fn emit_activation(&self, goal: Option<LiveActivation>) {
            for listener in self.activation_listeners.borrow().iter() {
                listener(goal.clone());
            }
        }
    }

    impl ActivationHost for Host {
        fn projection(&self) -> Option<GoalProjection> {
            self.projection.borrow().clone()
        }
        fn running(&self) -> bool {
            self.running.get()
        }
        fn subscribe_projection(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
            self.projection_listeners.borrow_mut().push(listener);
            let listeners = self.projection_listeners.clone();
            Box::new(move || listeners.borrow_mut().clear())
        }
        fn subscribe_running(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
            self.running_listeners.borrow_mut().push(listener);
            let listeners = self.running_listeners.clone();
            Box::new(move || listeners.borrow_mut().clear())
        }
        fn subscribe_activation(
            &self,
            listener: Rc<dyn Fn(Option<LiveActivation>)>,
        ) -> Box<dyn FnOnce()> {
            self.activation_listeners.borrow_mut().push(listener);
            let listeners = self.activation_listeners.clone();
            Box::new(move || listeners.borrow_mut().clear())
        }
        fn subscribe_reset(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
            self.reset_listeners.borrow_mut().push(listener);
            let listeners = self.reset_listeners.clone();
            Box::new(move || listeners.borrow_mut().clear())
        }
        fn read_goal(&self) -> LocalBoxFuture<'static, ActivationRead> {
            if let Some(read) = self.reads.borrow_mut().pop() {
                return async move {
                    read.await
                        .unwrap_or(ActivationRead::Rejected("dropped".into()))
                }
                .boxed_local();
            }
            async { ActivationRead::Succeeded(Some(view(Activation::Armed, 1))) }.boxed_local()
        }
        fn spawn(&self, task: LocalBoxFuture<'static, ()>) {
            self.spawner.spawn_local(task).unwrap();
        }
        fn warn_read_failure(&self, error: &str) {
            self.warnings.borrow_mut().push(error.to_owned());
        }
    }

    #[test]
    fn stale_read_does_not_overwrite_a_later_activation_edge() {
        let mut pool = LocalPool::new();
        let host = Host::new(&pool, Some(projection(1)));
        let (tx, rx) = oneshot::channel();
        host.reads.borrow_mut().push(rx);
        let source = GoalActivationSource::new(host.clone());
        let _dispose = source.subscribe(Rc::new(|| {}));
        host.emit_activation(Some(LiveActivation {
            id: "g-1".into(),
            revision: 1,
            activation: Activation::Disarmed,
        }));
        tx.send(ActivationRead::Succeeded(Some(view(Activation::Armed, 1))))
            .unwrap();
        pool.run_until_stalled();
        assert_eq!(source.snapshot().activation, Some(Activation::Disarmed));
    }

    #[test]
    fn projection_clear_and_read_failure_keep_the_correct_reference_shape() {
        let mut pool = LocalPool::new();
        let host = Host::new(&pool, Some(projection(1)));
        let source = GoalActivationSource::new(host.clone());
        let _dispose = source.subscribe(Rc::new(|| {}));
        pool.run_until_stalled();
        assert_eq!(source.snapshot().activation, Some(Activation::Armed));
        host.emit_projection(None);
        assert_eq!(source.snapshot(), ActivationSnapshot::default());
    }
}
