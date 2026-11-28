//! Typed native event plane owned by the Cordis runtime.
//!
//! The plane is deliberately instance-owned, like services: profile composition
//! provides one [`EventPlane`] and consumers resolve typed event objects from
//! it. Listener registration is an activation effect and also returns an
//! idempotent disposer, matching `ctx.on()` in the TypeScript runtime.

use crate::{BoxFuture, Context, ContextError, Plugin, async_trait};
use std::{
    any::Any,
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// Canonical service key of the native event plane.
pub const EVENT_PLANE_SERVICE_KEY: &str = "cordis.events";

static NEXT_LISTENER_ID: AtomicU64 = AtomicU64::new(1);

/// One listener failure. Event dispatch preserves the first failure and does
/// not poison either the registration list or later events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventError {
    pub event: String,
    pub message: String,
}

impl EventError {
    pub fn new(event: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            event: event.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for EventError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "event {} listener failed: {}",
            self.event, self.message
        )
    }
}

impl std::error::Error for EventError {}

/// Synchronous listener used by notification events.
pub trait EventListener<Input>: Send + Sync {
    fn call(&self, input: &Input) -> Result<(), EventError>;
}

impl<Input, F> EventListener<Input> for F
where
    F: Fn(&Input) -> Result<(), EventError> + Send + Sync,
{
    fn call(&self, input: &Input) -> Result<(), EventError> {
        self(input)
    }
}

type EventEntry<Input> = (u64, Arc<dyn EventListener<Input>>);
type EventListeners<Input> = Arc<Mutex<Vec<EventEntry<Input>>>>;

fn remove_event_listener<Input>(
    listeners: &Weak<Mutex<Vec<EventEntry<Input>>>>,
    token: u64,
    active: &AtomicBool,
) -> bool {
    if !active.swap(false, Ordering::SeqCst) {
        return false;
    }
    if let Some(listeners) = listeners.upgrade() {
        listeners
            .lock()
            .expect("event listeners poisoned")
            .retain(|(id, _)| *id != token);
    }
    true
}

/// Idempotent registration removal returned to the listener owner.
pub struct EventDisposer<Input> {
    listeners: Weak<Mutex<Vec<EventEntry<Input>>>>,
    token: u64,
    active: Arc<AtomicBool>,
}

impl<Input> Clone for EventDisposer<Input> {
    fn clone(&self) -> Self {
        Self {
            listeners: self.listeners.clone(),
            token: self.token,
            active: self.active.clone(),
        }
    }
}

impl<Input> EventDisposer<Input> {
    /// Remove this exact registration. The first call reports `true`; later
    /// calls and calls after activation teardown report `false`.
    pub fn dispose(&self) -> bool {
        remove_event_listener(&self.listeners, self.token, &self.active)
    }
}

/// A typed notification event. Dispatch snapshots listeners before invoking.
pub struct Event<Input> {
    name: &'static str,
    listeners: EventListeners<Input>,
}

impl<Input> Default for Event<Input> {
    fn default() -> Self {
        Self {
            name: "",
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl<Input: Send + Sync + 'static> Event<Input> {
    fn named(name: &'static str) -> Self {
        Self {
            name,
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Register a listener as an effect on its owning plugin activation.
    pub fn on(
        &self,
        ctx: &Context,
        prepend: bool,
        listener: impl EventListener<Input> + 'static,
    ) -> Result<EventDisposer<Input>, ContextError> {
        let listener: Arc<dyn EventListener<Input>> = Arc::new(listener);
        let token = NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
        ctx.install(|effects| {
            {
                let mut current = self.listeners.lock().expect("event listeners poisoned");
                if prepend {
                    current.insert(0, (token, listener));
                } else {
                    current.push((token, listener));
                }
            }
            let disposer = EventDisposer {
                listeners: Arc::downgrade(&self.listeners),
                token,
                active: Arc::new(AtomicBool::new(true)),
            };
            let cleanup = disposer.clone();
            effects.push(move || async move {
                cleanup.dispose();
            });
            Ok(disposer)
        })
    }

    /// Dispatch synchronously in registration order. As in the TypeScript
    /// `emit` mode, the first listener failure stops the dispatch and is
    /// propagated to the emitter.
    pub fn emit(&self, input: &Input) -> Result<(), EventError> {
        let listeners = self
            .listeners
            .lock()
            .expect("event listeners poisoned")
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        for listener in listeners {
            listener.call(input)?;
        }
        Ok(())
    }

    /// Number of currently registered listeners.
    pub fn listener_count(&self) -> usize {
        self.listeners
            .lock()
            .expect("event listeners poisoned")
            .len()
    }

    /// Event name used in listener diagnostics.
    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// Owned continuation for the shared waterfall plane. Unlike the borrowed
/// [`crate::Waterfall`] continuation it is `'static`, which is required by
/// remote/event bridges whose listener trait returns a type-erased future.
pub struct SharedNext<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    listeners: Vec<Arc<dyn SharedWaterfallListener<Input, Output>>>,
    input: Input,
    index: usize,
    fallback: Arc<dyn Fn(Input) -> BoxFuture<'static, Output> + Send + Sync>,
}

impl<Input, Output> SharedNext<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    /// Invoke the next listener, or the innermost fallback after the last one.
    pub fn run(self) -> BoxFuture<'static, Output> {
        if let Some(listener) = self.listeners.get(self.index).cloned() {
            listener.call(
                self.input.clone(),
                SharedNext {
                    listeners: self.listeners,
                    input: self.input,
                    index: self.index + 1,
                    fallback: self.fallback,
                },
            )
        } else {
            (self.fallback)(self.input)
        }
    }
}

/// Listener interface of [`SharedWaterfall`].
pub trait SharedWaterfallListener<Input, Output>: Send + Sync
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    fn call(&self, input: Input, next: SharedNext<Input, Output>) -> BoxFuture<'static, Output>;
}

type SharedEntry<Input, Output> = (u64, Arc<dyn SharedWaterfallListener<Input, Output>>);
type SharedListeners<Input, Output> = Arc<Mutex<Vec<SharedEntry<Input, Output>>>>;

fn remove_shared_listener<Input, Output>(
    listeners: &Weak<Mutex<Vec<SharedEntry<Input, Output>>>>,
    token: u64,
    active: &AtomicBool,
) -> bool
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    if !active.swap(false, Ordering::SeqCst) {
        return false;
    }
    if let Some(listeners) = listeners.upgrade() {
        listeners
            .lock()
            .expect("shared waterfall listeners poisoned")
            .retain(|(id, _)| *id != token);
    }
    true
}

/// Idempotent removal of one shared-waterfall registration.
pub struct SharedWaterfallDisposer<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    listeners: Weak<Mutex<Vec<SharedEntry<Input, Output>>>>,
    token: u64,
    active: Arc<AtomicBool>,
}

impl<Input, Output> Clone for SharedWaterfallDisposer<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    fn clone(&self) -> Self {
        Self {
            listeners: self.listeners.clone(),
            token: self.token,
            active: self.active.clone(),
        }
    }
}

impl<Input, Output> SharedWaterfallDisposer<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    /// Remove this exact registration.
    pub fn dispose(&self) -> bool {
        remove_shared_listener(&self.listeners, self.token, &self.active)
    }
}

/// A typed waterfall whose input is cloned into each owned continuation.
pub struct SharedWaterfall<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    listeners: SharedListeners<Input, Output>,
}

impl<Input, Output> Default for SharedWaterfall<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    fn default() -> Self {
        Self {
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl<Input, Output> SharedWaterfall<Input, Output>
where
    Input: Clone + Send + Sync + 'static,
    Output: Send + 'static,
{
    /// Register a listener as an activation effect.
    pub fn on(
        &self,
        ctx: &Context,
        prepend: bool,
        listener: impl SharedWaterfallListener<Input, Output> + 'static,
    ) -> Result<SharedWaterfallDisposer<Input, Output>, ContextError> {
        let listener: Arc<dyn SharedWaterfallListener<Input, Output>> = Arc::new(listener);
        let token = NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
        ctx.install(|effects| {
            {
                let mut current = self
                    .listeners
                    .lock()
                    .expect("shared waterfall listeners poisoned");
                if prepend {
                    current.insert(0, (token, listener));
                } else {
                    current.push((token, listener));
                }
            }
            let disposer = SharedWaterfallDisposer {
                listeners: Arc::downgrade(&self.listeners),
                token,
                active: Arc::new(AtomicBool::new(true)),
            };
            let cleanup = disposer.clone();
            effects.push(move || async move {
                cleanup.dispose();
            });
            Ok(disposer)
        })
    }

    /// Compose listeners around `fallback`. Dropping the returned continuation
    /// vetoes later listeners and the fallback, exactly as omitting `next()` does.
    pub fn dispatch(
        &self,
        input: Input,
        fallback: impl Fn(Input) -> BoxFuture<'static, Output> + Send + Sync + 'static,
    ) -> BoxFuture<'static, Output> {
        let listeners = self
            .listeners
            .lock()
            .expect("shared waterfall listeners poisoned")
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        SharedNext {
            listeners,
            input,
            index: 0,
            fallback: Arc::new(fallback),
        }
        .run()
    }
}

/// Typed event-object resolution. Events are intentionally keyed by both name
/// and Rust input/output types; a type collision is a loud composition error.
#[derive(Default)]
pub struct EventPlane {
    events: Mutex<HashMap<&'static str, Arc<dyn Any + Send + Sync>>>,
    waterfalls: Mutex<HashMap<&'static str, Arc<dyn Any + Send + Sync>>>,
}

impl EventPlane {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve or create a typed notification event.
    pub fn event<Input: Send + Sync + 'static>(&self, name: &'static str) -> Arc<Event<Input>> {
        self.events
            .lock()
            .expect("event plane poisoned")
            .entry(name)
            .or_insert_with(|| Arc::new(Event::<Input>::named(name)))
            .clone()
            .downcast::<Event<Input>>()
            .unwrap_or_else(|_| {
                panic!("event {name:?} is already registered with another input type")
            })
    }

    /// Resolve or create a typed shared waterfall.
    pub fn shared_waterfall<Input, Output>(
        &self,
        name: &'static str,
    ) -> Arc<SharedWaterfall<Input, Output>>
    where
        Input: Clone + Send + Sync + 'static,
        Output: Send + 'static,
    {
        self.waterfalls
            .lock()
            .expect("event plane poisoned")
            .entry(name)
            .or_insert_with(|| Arc::new(SharedWaterfall::<Input, Output>::default()))
            .clone()
            .downcast::<SharedWaterfall<Input, Output>>()
            .unwrap_or_else(|_| {
                panic!("waterfall {name:?} is already registered with another type")
            })
    }
}

/// Provides the event plane as `cordis.events` in the root service scope.
pub struct EventPlaneProvider {
    plane: Arc<EventPlane>,
}

impl EventPlaneProvider {
    pub fn new(plane: Arc<EventPlane>) -> Self {
        Self { plane }
    }

    pub fn plane(&self) -> Arc<EventPlane> {
        self.plane.clone()
    }
}

#[async_trait]
impl Plugin for EventPlaneProvider {
    fn name(&self) -> &'static str {
        "cordis-event-plane"
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        ctx.provide(EVENT_PLANE_SERVICE_KEY, self.plane.clone())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use std::sync::Mutex as StdMutex;

    struct Push(Arc<StdMutex<Vec<u32>>>);
    impl EventListener<u32> for Push {
        fn call(&self, input: &u32) -> Result<(), EventError> {
            self.0.lock().unwrap().push(*input);
            Ok(())
        }
    }

    struct Owner {
        event: Arc<Event<u32>>,
        seen: Arc<StdMutex<Vec<u32>>>,
    }

    #[async_trait]
    impl Plugin for Owner {
        fn name(&self) -> &'static str {
            "event-owner"
        }
        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            self.event.on(ctx, false, Push(self.seen.clone()))?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn emit_dispatches_until_activation_disposal_and_handle_is_idempotent() {
        let event = Arc::new(Event::<u32>::named("fixture"));
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let owner = Owner {
            event: event.clone(),
            seen: seen.clone(),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&owner).await.unwrap();
        event.emit(&4).unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![4]);
        runtime.shutdown().await;
        event.emit(&5).unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![4]);
    }

    struct Wrap;
    impl SharedWaterfallListener<u32, u32> for Wrap {
        fn call(&self, input: u32, next: SharedNext<u32, u32>) -> BoxFuture<'static, u32> {
            Box::pin(async move { next.run().await + input })
        }
    }

    #[test]
    #[should_panic(expected = "another input type")]
    fn event_type_collision_is_loud() {
        let plane = EventPlane::new();
        let _ = plane.event::<u32>("same");
        let _ = plane.event::<String>("same");
    }

    struct WaterfallOwner {
        waterfall: Arc<SharedWaterfall<u32, u32>>,
    }
    #[async_trait]
    impl Plugin for WaterfallOwner {
        fn name(&self) -> &'static str {
            "waterfall-owner"
        }
        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            self.waterfall.on(ctx, false, Wrap)?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn shared_waterfall_composes_owned_continuations() {
        let waterfall = Arc::new(SharedWaterfall::<u32, u32>::default());
        let owner = WaterfallOwner {
            waterfall: waterfall.clone(),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&owner).await.unwrap();
        let value = waterfall
            .dispatch(2, |input| Box::pin(async move { input * 3 }))
            .await;
        assert_eq!(value, 8);
        runtime.shutdown().await;
        let value = waterfall
            .dispatch(2, |input| Box::pin(async move { input * 3 }))
            .await;
        assert_eq!(value, 6);
    }
}
