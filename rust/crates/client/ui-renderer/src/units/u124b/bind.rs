use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::Subscription;

/// Type-erased observable snapshot source. Object-layer owners expose this
/// bare face; the renderer is the only layer that materializes selector hooks.
pub trait ObservableAny {
    /// Read the current immutable snapshot.
    fn snapshot_any(&self) -> Rc<dyn std::any::Any>;
    /// Subscribe to snapshot changes. Listener delivery is source-owned.
    fn subscribe_any(&self, listener: Rc<dyn Fn()>) -> Subscription;
    /// Typed access for adapters and tests.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// Typed bare observable source used by object-layer stores.
pub trait Observable<T> {
    fn snapshot(&self) -> T;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

/// Blanket adapter for cloneable snapshots. Stores with Rc snapshots can still
/// implement [`ObservableAny`] directly when allocation matters.
pub struct TypedObservable<T, S> {
    source: S,
    _marker: std::marker::PhantomData<T>,
}

impl<T, S> TypedObservable<T, S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T, S> ObservableAny for TypedObservable<T, S>
where
    T: Clone + 'static,
    S: Observable<T> + 'static,
{
    fn snapshot_any(&self) -> Rc<dyn std::any::Any> {
        Rc::new(self.source.snapshot())
    }

    fn subscribe_any(&self, listener: Rc<dyn Fn()>) -> Subscription {
        self.source.subscribe(listener)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Identity-stable selector binding produced from one bare source.
///
/// React's uSES performs subscription and render synchronization as a side
/// effect of the component tree. GPUI has no hook protocol, so this object is
/// the explicit native equivalent: it captures subscribe/getSnapshot exactly
/// once, offers synchronous `select`, and exposes the stable subscription face
/// a GPUI entity uses to invalidate itself.
pub struct SnapshotSelector<T: 'static> {
    source: Rc<dyn ObservableAny>,
    _marker: std::marker::PhantomData<T>,
}

impl<T: 'static> Clone for SnapshotSelector<T> {
    fn clone(&self) -> Self {
        Self {
            source: Rc::clone(&self.source),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T: 'static> SnapshotSelector<T> {
    pub fn from_erased(source: Rc<dyn ObservableAny>) -> Self {
        Self {
            source,
            _marker: std::marker::PhantomData,
        }
    }

    /// Subscribe to the original source. The closure pair is stable because
    /// this object, not a render pass, owns it.
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        self.source.subscribe_any(listener)
    }

    /// Read and select the current snapshot. Equality is a decision for the
    /// subscribing view entity; a synchronous read cannot need it, but the
    /// parameter is accepted to mirror the source contract at call sites.
    pub fn select<S>(&self, selector: impl FnOnce(&T) -> S, eq: Option<fn(&S, &S) -> bool>) -> S
    where
        T: 'static,
    {
        let _ = eq;
        let snapshot = self.source.snapshot_any();
        let typed = snapshot
            .downcast_ref::<T>()
            .expect("observable snapshot type does not match its selector binding");
        selector(typed)
    }

    pub fn erased(&self) -> Rc<dyn ObservableAny> {
        Rc::clone(&self.source)
    }
}

/// Bind a bare observable source to a selector facade. Unlike the JS hook, this
/// function is pure and may be called outside render; callers retain the result
/// in the component/view state axis appropriate to their GPUI entity.
pub fn bind_snapshot_selector<T: 'static>(source: Rc<dyn ObservableAny>) -> SnapshotSelector<T> {
    SnapshotSelector::from_erased(source)
}

/// Type-erased selector hook used inside composed props.
#[derive(Clone)]
pub struct ErasedSelectorHook {
    source: Rc<dyn ObservableAny>,
}

impl ErasedSelectorHook {
    pub fn new(source: Rc<dyn ObservableAny>) -> Self {
        Self { source }
    }

    pub fn snapshot(&self) -> Rc<dyn std::any::Any> {
        self.source.snapshot_any()
    }

    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        self.source.subscribe_any(listener)
    }

    pub fn select<S: 'static>(
        &self,
        selector: impl FnOnce(&Rc<dyn std::any::Any>) -> S,
        eq: Option<fn(&S, &S) -> bool>,
    ) -> S {
        let _ = eq;
        selector(&self.source.snapshot_any())
    }

    pub fn source(&self) -> Rc<dyn ObservableAny> {
        Rc::clone(&self.source)
    }
}

/// Resolve one member of an open-key standard hook family.
pub type KeyedStandardSource = Rc<dyn Fn(&str, Option<&str>) -> Option<Rc<dyn ObservableAny>>>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyedHookCall<'a> {
    pub key: Option<&'a str>,
    pub member: Option<&'a str>,
    pub has_selector: bool,
    pub has_equal: bool,
}

/// Parse the keyed hook call forms exactly as the TypeScript overloads do.
/// Rust represents the arguments with enums at the typed call boundary; this
/// small projection is the shared semantics for adapters.
pub fn keyed_hook_call<'a>(
    default_key: Option<&'a str>,
    key: Option<&'a str>,
    member: Option<&'a str>,
    has_selector: bool,
    has_equal: bool,
) -> KeyedHookCall<'a> {
    KeyedHookCall {
        key: key.or(default_key),
        member,
        has_selector,
        has_equal,
    }
}
