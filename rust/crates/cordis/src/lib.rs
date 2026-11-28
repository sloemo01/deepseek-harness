//! Rust scaffold for the vendored Cordis composition model.
//!
//! Cordis' defining constraint is reversible composition: registrations are
//! effects owned by the plugin lifecycle. This module starts with a small
//! lifecycle/effect substrate that migration units can extend instead of
//! introducing global mutable plugin state.

use dsh_prelude::async_trait;
use std::{
    any::Any,
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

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

    pub async fn dispose(self) {
        for disposer in self.disposers.into_iter().rev() {
            disposer().await;
        }
    }
}

#[derive(Default)]
pub struct ServiceStore {
    services: Mutex<HashMap<&'static str, Arc<dyn Any + Send + Sync>>>,
}

impl ServiceStore {
    pub fn insert<T>(
        &self,
        key: &'static str,
        service: Arc<T>,
    ) -> Option<Arc<dyn Any + Send + Sync>>
    where
        T: Any + Send + Sync,
    {
        self.services
            .lock()
            .expect("service store poisoned")
            .insert(key, service)
    }

    pub fn get<T>(&self, key: &'static str) -> Option<Arc<T>>
    where
        T: Any + Send + Sync,
    {
        self.services
            .lock()
            .expect("service store poisoned")
            .get(key)
            .cloned()
            .and_then(|service| service.downcast::<T>().ok())
    }
}

pub struct Context {
    pub services: Arc<ServiceStore>,
}

impl Context {
    pub fn new() -> Self {
        Self {
            services: Arc::new(ServiceStore::default()),
        }
    }

    pub fn effect(&self) -> EffectBag {
        EffectBag::default()
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
pub trait Plugin: Send + Sync {
    fn name(&self) -> &'static str;
    async fn apply(&self, ctx: &Context) -> anyhow::Result<EffectBag>;
}

pub struct Runtime {
    pub ctx: Context,
    effects: Vec<EffectBag>,
}

impl Runtime {
    pub fn new() -> Self {
        Self {
            ctx: Context::new(),
            effects: Vec::new(),
        }
    }

    pub async fn mount<P>(&mut self, plugin: P) -> anyhow::Result<()>
    where
        P: Plugin,
    {
        let effects = plugin.apply(&self.ctx).await?;
        self.effects.push(effects);
        Ok(())
    }

    pub async fn shutdown(self) {
        for effects in self.effects.into_iter().rev() {
            effects.dispose().await;
        }
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}
