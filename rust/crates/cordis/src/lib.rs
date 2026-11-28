//! Scoped plugin activation and teardown, based on `vendor/cordis/src/fiber.ts`.

use dsh_prelude::{async_trait, futures::FutureExt, tokio::sync::watch};
use std::{
    any::Any,
    borrow::Cow,
    collections::HashMap,
    future::Future,
    panic::AssertUnwindSafe,
    pin::Pin,
    sync::{Arc, Mutex},
};

pub mod events;
pub mod js_bridge;
mod waterfall;
pub use events::{
    EVENT_PLANE_SERVICE_KEY, Event, EventDisposer, EventError, EventListener, EventPlane,
    EventPlaneProvider, SharedNext, SharedWaterfall, SharedWaterfallDisposer,
    SharedWaterfallListener,
};
pub use waterfall::{Next, Waterfall, WaterfallListener};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type BoxedEffect = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

#[derive(Default)]
pub struct EffectBag {
    disposers: Vec<BoxedEffect>,
}

impl EffectBag {
    pub fn push<F, Fut>(&mut self, dispose: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.disposers.push(Box::new(move || Box::pin(dispose())));
    }

    /// Await nested disposers last-in, first-out; a panicking disposer does not
    /// prevent the remaining effects from being attempted.
    pub async fn dispose(self) {
        for disposer in self.disposers.into_iter().rev() {
            if AssertUnwindSafe(async { disposer().await })
                .catch_unwind()
                .await
                .is_err()
            {
                tracing::error!("plugin effect panicked during disposal");
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ContextError {
    InactiveEffect,
    ServiceOccupied(Cow<'static, str>),
}

impl std::fmt::Display for ContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InactiveEffect => f.write_str("INACTIVE_EFFECT"),
            Self::ServiceOccupied(key) => write!(f, "service {key} already has a provider"),
        }
    }
}

impl std::error::Error for ContextError {}

/// Read-only handle to the lifetime of one plugin activation.
#[derive(Clone)]
pub struct Cancellation(watch::Receiver<bool>);

impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.0.clone();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

type Services = Mutex<HashMap<Cow<'static, str>, Arc<dyn Any + Send + Sync>>>;
type OwnedEffects = Arc<Mutex<Option<EffectBag>>>;

/// A plugin's shared service view and its privately owned effects.
#[derive(Clone)]
pub struct Context {
    services: Arc<Services>,
    effects: OwnedEffects,
    cancellation: Cancellation,
    scope: u64,
}

impl Context {
    pub fn get<T: Any + Send + Sync>(&self, key: &'static str) -> Option<Arc<T>> {
        self.get_str(key)
    }

    pub fn get_str<T: Any + Send + Sync>(&self, key: &str) -> Option<Arc<T>> {
        self.services
            .lock()
            .expect("services poisoned")
            .get(key)
            .cloned()?
            .downcast()
            .ok()
    }

    pub fn has(&self, key: &str) -> bool {
        self.services
            .lock()
            .expect("services poisoned")
            .contains_key(key)
    }

    pub fn service_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .services
            .lock()
            .expect("services poisoned")
            .keys()
            .map(|key| key.as_ref().to_owned())
            .collect();
        names.sort();
        names
    }

    pub fn cancellation(&self) -> Cancellation {
        self.cancellation.clone()
    }

    /// Stable scope identity of this activation. Cordis scopes are allocation
    /// identities only; semantic parentage belongs to scoped services such as
    /// agent-preset composition.
    pub fn scope_key(&self) -> u64 {
        self.scope
    }

    /// Type-erased immutable snapshot of currently visible services.
    ///
    /// Scoped loader activations use this to seed their private service view
    /// without sharing the child map back into the parent realm.
    pub fn erased_service_snapshot(&self) -> Vec<(Cow<'static, str>, Arc<dyn Any + Send + Sync>)> {
        self.services
            .lock()
            .expect("services poisoned")
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    /// Reinsert one erased service snapshot entry into this activation's view.
    /// The entry is owned by the same activation effect lifetime as a typed
    /// `provide` and is removed during teardown.
    pub fn provide_erased(
        &self,
        key: Cow<'static, str>,
        value: Arc<dyn Any + Send + Sync>,
    ) -> Result<(), ContextError> {
        self.install(|effects| {
            let mut services = self.services.lock().expect("services poisoned");
            if services.contains_key(key.as_ref()) {
                return Err(ContextError::ServiceOccupied(key));
            }
            services.insert(key.clone(), value);
            let services = self.services.clone();
            effects.push(move || async move {
                let removed = services
                    .lock()
                    .expect("services poisoned")
                    .remove(key.as_ref());
                drop(removed);
            });
            Ok(())
        })
    }

    /// Register a cleanup immediately, before any fallible or async work follows.
    pub fn effect<F, Fut>(&self, dispose: F) -> Result<(), ContextError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.install(|effects| {
            effects.push(dispose);
            Ok(())
        })
    }

    fn install<R>(
        &self,
        install: impl FnOnce(&mut EffectBag) -> Result<R, ContextError>,
    ) -> Result<R, ContextError> {
        let mut effects = self.effects.lock().expect("effects poisoned");
        install(effects.as_mut().ok_or(ContextError::InactiveEffect)?)
    }

    /// Publish one service for this activation and remove it at teardown.
    pub fn provide<T: Any + Send + Sync>(
        &self,
        key: &'static str,
        value: Arc<T>,
    ) -> Result<(), ContextError> {
        self.provide_key(Cow::Borrowed(key), value)
    }

    /// Publish a dynamically keyed service (such as one contributed by a legacy JS plugin)
    /// for this activation and remove it at teardown.
    pub fn provide_dynamic<T: Any + Send + Sync>(
        &self,
        key: impl Into<String>,
        value: Arc<T>,
    ) -> Result<(), ContextError> {
        self.provide_key(Cow::Owned(key.into()), value)
    }

    fn provide_key<T: Any + Send + Sync>(
        &self,
        key: Cow<'static, str>,
        value: Arc<T>,
    ) -> Result<(), ContextError> {
        self.install(|effects| {
            let mut services = self.services.lock().expect("services poisoned");
            if services.contains_key(key.as_ref()) {
                return Err(ContextError::ServiceOccupied(key));
            }
            services.insert(key.clone(), value);
            let services = self.services.clone();
            effects.push(move || async move {
                let removed = services
                    .lock()
                    .expect("services poisoned")
                    .remove(key.as_ref());
                drop(removed);
            });
            Ok(())
        })
    }
}

#[async_trait]
pub trait Plugin: Send + Sync {
    fn name(&self) -> &'static str;

    fn display_name(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.name())
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()>;
}

struct Activation {
    effects: OwnedEffects,
    cancel: watch::Sender<bool>,
}

impl Activation {
    async fn dispose(self) {
        let effects = self.effects.lock().expect("effects poisoned").take();
        self.cancel.send_replace(true);
        if let Some(effects) = effects {
            effects.dispose().await;
        }
    }
}

/// Mount providers before consumers; shutdown unwinds consumers first so their
/// disposers can still read the provider services.
pub struct Runtime {
    services: Arc<Services>,
    activations: Vec<Activation>,
    next_scope: u64,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            services: Arc::new(Mutex::new(HashMap::new())),
            activations: Vec::new(),
            // Zero is reserved for the host/root fiber in the TypeScript runtime.
            next_scope: 1,
        }
    }
}

impl Runtime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get<T: Any + Send + Sync>(&self, key: &'static str) -> Option<Arc<T>> {
        self.get_str(key)
    }

    pub fn get_str<T: Any + Send + Sync>(&self, key: &str) -> Option<Arc<T>> {
        self.services
            .lock()
            .expect("services poisoned")
            .get(key)
            .cloned()?
            .downcast()
            .ok()
    }

    pub fn has(&self, key: &str) -> bool {
        self.services
            .lock()
            .expect("services poisoned")
            .contains_key(key)
    }

    /// Type-erased lookup in this runtime's service realm.
    pub fn get_erased(&self, key: &str) -> Option<Arc<dyn Any + Send + Sync>> {
        self.services
            .lock()
            .expect("services poisoned")
            .get(key)
            .cloned()
    }

    /// Service names visible in this runtime's realm.
    pub fn service_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .services
            .lock()
            .expect("services poisoned")
            .keys()
            .map(|key| key.as_ref().to_owned())
            .collect();
        names.sort();
        names
    }

    /// Roll back effects registered by a failed activation before returning.
    /// If the caller drops the mount future, the activation remains owned by
    /// the runtime and must be shut down before using the runtime further.
    pub async fn mount<P: Plugin + ?Sized>(&mut self, plugin: &P) -> anyhow::Result<()> {
        let (cancel, cancellation) = watch::channel(false);
        let effects = Arc::new(Mutex::new(Some(EffectBag::default())));
        let scope = self.next_scope;
        self.next_scope += 1;
        let ctx = Context {
            services: self.services.clone(),
            effects: effects.clone(),
            cancellation: Cancellation(cancellation),
            scope,
        };
        self.activations.push(Activation { effects, cancel });
        if let Err(error) = plugin.apply(&ctx).await {
            self.activations
                .pop()
                .expect("activation just installed")
                .dispose()
                .await;
            return Err(error.context(format!("mount plugin {}", plugin.display_name())));
        }
        Ok(())
    }

    /// Cancel each activation before awaiting its effects, newest first.
    pub async fn shutdown(mut self) {
        while let Some(activation) = self.activations.pop() {
            activation.dispose().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Provider;
    struct Consumer {
        log: Arc<Mutex<Vec<&'static str>>>,
        fail: bool,
    }

    #[async_trait]
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "provider"
        }
        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            ctx.provide("data", Arc::new(7_u32))?;
            Ok(())
        }
    }

    #[async_trait]
    impl Plugin for Consumer {
        fn name(&self) -> &'static str {
            "consumer"
        }
        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            ctx.provide("consumer", Arc::new(()))?;
            for label in ["first", "last"] {
                let ctx = ctx.clone();
                let cleanup = ctx.clone();
                let log = self.log.clone();
                ctx.effect(move || async move {
                    assert!(cleanup.cancellation().is_cancelled());
                    assert_eq!(*cleanup.get::<u32>("data").unwrap(), 7);
                    assert_eq!(
                        cleanup.effect(|| async {}),
                        Err(ContextError::InactiveEffect)
                    );
                    log.lock().unwrap().push(label);
                })?;
            }
            anyhow::ensure!(!self.fail, "activation rejected");
            Ok(())
        }
    }

    #[tokio::test]
    async fn partial_activation_rolls_back_then_can_be_mounted_again() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut runtime = Runtime::new();
        runtime.mount(&Provider).await.unwrap();
        assert!(
            runtime
                .mount(&Consumer {
                    log: log.clone(),
                    fail: true
                })
                .await
                .is_err()
        );
        assert_eq!(*log.lock().unwrap(), ["last", "first"]);
        runtime
            .mount(&Consumer {
                log: log.clone(),
                fail: false,
            })
            .await
            .unwrap();
        runtime.shutdown().await;
        assert_eq!(*log.lock().unwrap(), ["last", "first", "last", "first"]);
    }
}
