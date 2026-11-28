//! Minimal native activation context used by this test-assembly unit.
//!
//! The migration workspace lock currently wires this crate only through
//! `dsh-prelude`, so the assembly cannot depend on the separately owned Cordis
//! crate. This type implements the small service/effect lifecycle surface the
//! oracle consumes while keeping the boundary explicit for later integration.

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type BoxedEffect = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

type Services = Arc<Mutex<HashMap<String, Arc<dyn Any + Send + Sync>>>>;
type Effects = Arc<Mutex<Option<Vec<BoxedEffect>>>>;

/// A plugin activation's shared service view and privately owned effects.
#[derive(Clone)]
pub struct TestContext {
    services: Services,
    effects: Effects,
}

impl TestContext {
    pub fn get<T: Any + Send + Sync>(&self, key: &str) -> Option<Arc<T>> {
        self.services
            .lock()
            .expect("test context services poisoned")
            .get(key)
            .cloned()?
            .downcast()
            .ok()
    }

    pub fn has(&self, key: &str) -> bool {
        self.services
            .lock()
            .expect("test context services poisoned")
            .contains_key(key)
    }

    /// Register cleanup immediately, before fallible or asynchronous work follows.
    pub fn effect<F, Fut>(&self, dispose: F) -> Result<(), String>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut effects = self.effects.lock().expect("test context effects poisoned");
        let Some(effects) = effects.as_mut() else {
            return Err("INACTIVE_EFFECT".to_owned());
        };
        effects.push(Box::new(move || Box::pin(dispose())));
        Ok(())
    }

    /// Publish one dynamically keyed service and remove it at activation teardown.
    pub fn provide_dynamic<T: Any + Send + Sync>(
        &self,
        key: impl Into<String>,
        value: Arc<T>,
    ) -> Result<(), String> {
        let key = key.into();
        let mut effects = self.effects.lock().expect("test context effects poisoned");
        if effects.is_none() {
            return Err("INACTIVE_EFFECT".to_owned());
        }
        {
            let mut services = self
                .services
                .lock()
                .expect("test context services poisoned");
            if services.contains_key(&key) {
                return Err(format!("service {key} already has a provider"));
            }
            services.insert(key.clone(), value);
        }
        let services = self.services.clone();
        effects
            .as_mut()
            .expect("checked active")
            .push(Box::new(move || {
                Box::pin(async move {
                    services
                        .lock()
                        .expect("test context services poisoned")
                        .remove(&key);
                })
            }));
        Ok(())
    }
}

struct Activation {
    effects: Effects,
}

impl Activation {
    async fn dispose(self) {
        let effects = self
            .effects
            .lock()
            .expect("test context effects poisoned")
            .take();
        if let Some(effects) = effects {
            for effect in effects.into_iter().rev() {
                effect().await;
            }
        }
    }
}

/// Native plugin runtime with provider-before-consumer mounting and reverse-order teardown.
#[derive(Default)]
pub struct TestRuntime {
    services: Services,
    activations: Vec<Activation>,
}

impl TestRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get<T: Any + Send + Sync>(&self, key: &str) -> Option<Arc<T>> {
        self.services
            .lock()
            .expect("test runtime services poisoned")
            .get(key)
            .cloned()?
            .downcast()
            .ok()
    }

    pub fn has(&self, key: &str) -> bool {
        self.services
            .lock()
            .expect("test runtime services poisoned")
            .contains_key(key)
    }

    /// Begin one activation. Effects are rolled back when `apply` fails.
    pub async fn activate<F, Fut>(&mut self, apply: F) -> Result<(), String>
    where
        F: FnOnce(TestContext) -> Fut,
        Fut: Future<Output = Result<(), String>>,
    {
        let effects: Effects = Arc::new(Mutex::new(Some(Vec::new())));
        let ctx = TestContext {
            services: self.services.clone(),
            effects: effects.clone(),
        };
        self.activations.push(Activation {
            effects: effects.clone(),
        });
        if let Err(error) = apply(ctx).await {
            self.activations
                .pop()
                .expect("activation just installed")
                .dispose()
                .await;
            return Err(error);
        }
        Ok(())
    }

    /// Cancel activations and run effects newest first.
    pub async fn shutdown(mut self) {
        while let Some(activation) = self.activations.pop() {
            activation.dispose().await;
        }
    }
}
