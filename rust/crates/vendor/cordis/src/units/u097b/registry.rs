//! Plugin dependency declarations, runtimes and fibers ported from
//! `vendor/cordis/src/registry.ts` together with the fiber lifecycle behavior
//! that `reflect.ts` depends on.
//!
//! JavaScript discriminates function/class/object plugins dynamically. Rust
//! cannot inspect callable objects that way, so native plugins declare a
//! [`PluginSpec`] once; the spec preserves callback identity, activation kind,
//! dependencies, schema validation and display metadata. The registry still
//! deduplicates fibers by callback identity exactly as upstream does.

use super::reflect::{ImplRef, ReflectService};
use super::utils::DisposableList;
use crate::units::u097a::{
    BoxFuture, Context, CordisError, EffectOutput, FiberState, ValidationError, ValidationIssue,
    disposable,
};
use dsh_prelude::{
    anyhow,
    serde_json::{Value, json},
};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

/// Dependency declaration accepted by plugins.
///
/// Array entries have no intercept config. Object entries map service names to
/// optional intercept metadata (`Null` is upstream `null`/`undefined`).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Inject {
    #[default]
    None,
    Array(Vec<String>),
    Map(BTreeMap<String, Value>),
}

impl Inject {
    pub fn array(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::Array(names.into_iter().map(Into::into).collect())
    }

    pub fn map(entries: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Self {
        Self::Map(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

/// Normalize array/object inject metadata into the plain map used by fibers.
/// Missing values become `Value::Null`, matching upstream `null`.
pub fn resolve_inject(inject: &Inject) -> BTreeMap<String, Value> {
    match inject {
        Inject::None => BTreeMap::new(),
        Inject::Array(names) => names
            .iter()
            .cloned()
            .map(|name| (name, Value::Null))
            .collect(),
        Inject::Map(map) => map.clone(),
    }
}

/// Activation shape of a plugin callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    Function,
    Constructor,
    Object,
}

/// Whether a declared object shape has an `apply` entrypoint. Native plugin
/// objects carry the entrypoint explicitly, so object kinds are always applicable;
/// function/constructor kinds are resolved as callables before this distinction.
pub fn is_applicable(kind: PluginKind) -> bool {
    matches!(kind, PluginKind::Object)
}

/// Native standard-schema facade. Validation is synchronous, exactly as the
/// upstream implementation currently requires; async schema support is an
/// upstream TODO rather than behavior we can faithfully execute.
pub trait ConfigValidator: Send + Sync {
    fn validate(&self, config: Value) -> Result<Value, ValidationError>;
}

/// A simple schema adapter from a fallible function.
pub struct FnValidator<F>(pub F);

impl<F> ConfigValidator for FnValidator<F>
where
    F: Fn(Value) -> Result<Value, ValidationError> + Send + Sync,
{
    fn validate(&self, config: Value) -> Result<Value, ValidationError> {
        (self.0)(config)
    }
}

/// Convenience for a transform plugin (`schema?: true; Config(config)`).
pub fn transform_validator<F>(transform: F) -> Arc<dyn ConfigValidator>
where
    F: Fn(Value) -> Value + Send + Sync + 'static,
{
    Arc::new(FnValidator(move |config| Ok(transform(config))))
}

/// Callback body invoked when all dependencies are available.
pub type PluginCallback = Arc<
    dyn Fn(PluginContext, Value) -> BoxFuture<'static, anyhow::Result<EffectOutput>> + Send + Sync,
>;

static NEXT_PLUGIN_ID: AtomicU64 = AtomicU64::new(0);

/// Native equivalent of a supported plugin entrypoint plus its static metadata.
#[derive(Clone)]
pub struct PluginSpec {
    /// Stable identity used as the registry key. Cloning the spec intentionally
    /// preserves identity, matching repeated use of one JS function object.
    pub id: u64,
    pub name: Option<String>,
    pub kind: PluginKind,
    pub callback: PluginCallback,
    pub validator: Option<Arc<dyn ConfigValidator>>,
    pub inject: Inject,
    pub provides: Vec<String>,
    pub intercept: BTreeMap<String, bool>,
}

impl fmt::Debug for PluginSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginSpec")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("provides", &self.provides)
            .finish_non_exhaustive()
    }
}

impl PluginSpec {
    pub fn function<F, Fut>(name: impl Into<Option<String>>, callback: F) -> Self
    where
        F: Fn(PluginContext, Value) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = anyhow::Result<EffectOutput>> + Send + 'static,
    {
        let name = name.into();
        Self {
            id: NEXT_PLUGIN_ID.fetch_add(1, Ordering::Relaxed) + 1,
            name,
            kind: PluginKind::Function,
            callback: Arc::new(move |ctx, config| Box::pin(callback(ctx, config))),
            validator: None,
            inject: Inject::None,
            provides: Vec::new(),
            intercept: BTreeMap::new(),
        }
    }

    pub fn constructor<F, Fut>(name: impl Into<Option<String>>, callback: F) -> Self
    where
        F: Fn(PluginContext, Value) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = anyhow::Result<EffectOutput>> + Send + 'static,
    {
        let mut spec = Self::function(name, callback);
        spec.kind = PluginKind::Constructor;
        spec
    }

    pub fn object<F, Fut>(name: impl Into<Option<String>>, callback: F) -> Self
    where
        F: Fn(PluginContext, Value) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = anyhow::Result<EffectOutput>> + Send + 'static,
    {
        let mut spec = Self::function(name, callback);
        spec.kind = PluginKind::Object;
        spec
    }

    pub fn inject(mut self, inject: Inject) -> Self {
        self.inject = inject;
        self
    }

    pub fn validator(mut self, validator: Arc<dyn ConfigValidator>) -> Self {
        self.validator = Some(validator);
        self
    }

    pub fn transform<F>(mut self, transform: F) -> Self
    where
        F: Fn(Value) -> Value + Send + Sync + 'static,
    {
        self.validator = Some(transform_validator(transform));
        self
    }

    pub fn provides(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.provides = names.into_iter().map(Into::into).collect();
        self
    }

    pub fn validate_config(&self, config: Value) -> Result<Value, ValidationError> {
        if let Some(validator) = &self.validator {
            validator.validate(config)
        } else {
            Ok(config)
        }
    }
}

/// Mutable registry record shared by all fibers of one plugin callback.
pub struct PluginRuntime {
    pub id: u64,
    pub name: Option<String>,
    pub spec: PluginSpec,
    pub fibers: DisposableList<PluginFiber>,
}

impl Clone for PluginRuntime {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            name: self.name.clone(),
            spec: self.spec.clone(),
            fibers: self.fibers.clone(),
        }
    }
}

struct RegistryInner {
    counter: AtomicU64,
    runtimes: RwLock<BTreeMap<u64, PluginRuntime>>,
}

/// Plugin registry installed at the composition root. It exposes map-like
/// inspection over callback identities and owns plugin fiber startup.
#[derive(Clone)]
pub struct RegistryService {
    pub ctx: Context,
    pub reflect: ReflectService,
    inner: Arc<RegistryInner>,
}

impl RegistryService {
    pub fn new(ctx: Context, reflect: ReflectService) -> Self {
        let service = Self {
            ctx,
            reflect,
            inner: Arc::new(RegistryInner {
                counter: AtomicU64::new(0),
                runtimes: RwLock::new(BTreeMap::new()),
            }),
        };
        service.reflect.attach_registry(&service);
        service
    }

    /// Allocate the next fiber uid (increments on every read).
    pub fn counter(&self) -> u64 {
        self.inner.counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Number of registered plugin runtimes.
    pub fn size(&self) -> usize {
        self.inner.runtimes.read().expect("registry poisoned").len()
    }

    pub(crate) fn runtime_for(&self, spec: &PluginSpec) -> PluginRuntime {
        let mut runtimes = self.inner.runtimes.write().expect("registry poisoned");
        runtimes
            .entry(spec.id)
            .or_insert_with(|| PluginRuntime {
                id: spec.id,
                name: spec.name.clone().filter(|name| name != "apply"),
                spec: spec.clone(),
                fibers: DisposableList::default(),
            })
            .clone()
    }

    /// Look up the runtime record for a plugin callback identity.
    pub fn get(&self, spec: &PluginSpec) -> Option<PluginRuntime> {
        self.inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .get(&spec.id)
            .cloned()
    }

    pub fn has(&self, spec: &PluginSpec) -> bool {
        self.inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .contains_key(&spec.id)
    }

    /// Dispose every running fiber for a plugin and remove its runtime record.
    pub async fn delete(&self, spec: &PluginSpec) -> Option<PluginRuntime> {
        let runtime = self
            .inner
            .runtimes
            .write()
            .expect("registry poisoned")
            .remove(&spec.id)?;
        for fiber in runtime.fibers.values() {
            fiber.dispose().await;
        }
        Some(runtime)
    }

    pub fn values(&self) -> Vec<PluginRuntime> {
        self.inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// Iterate registered plugin callback identities in insertion-key order.
    pub fn keys(&self) -> Vec<u64> {
        self.inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .keys()
            .copied()
            .collect()
    }

    pub fn entries(&self) -> Vec<(u64, PluginRuntime)> {
        self.inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .iter()
            .map(|(id, runtime)| (*id, runtime.clone()))
            .collect()
    }

    pub fn for_each(&self, mut callback: impl FnMut(&PluginRuntime)) {
        for runtime in self
            .inner
            .runtimes
            .read()
            .expect("registry poisoned")
            .values()
        {
            callback(runtime);
        }
    }

    pub(crate) fn remove_runtime_if_empty(&self, id: u64) {
        let mut runtimes = self.inner.runtimes.write().expect("registry poisoned");
        if runtimes
            .get(&id)
            .is_some_and(|runtime| runtime.fibers.is_empty())
        {
            runtimes.remove(&id);
        }
    }

    /// Start a callback once requested dependencies are available.
    pub fn inject(
        &self,
        parent: &PluginFiber,
        deps: Inject,
        name: Option<String>,
        callback: impl Fn(PluginContext, Value) -> BoxFuture<'static, anyhow::Result<EffectOutput>>
        + Send
        + Sync
        + 'static,
    ) -> Result<PluginFiber, CordisError> {
        let spec = PluginSpec {
            id: NEXT_PLUGIN_ID.fetch_add(1, Ordering::Relaxed) + 1,
            name,
            kind: PluginKind::Object,
            callback: Arc::new(callback),
            validator: None,
            inject: deps,
            provides: Vec::new(),
            intercept: BTreeMap::new(),
        };
        self.plugin(parent, spec, Value::Null)
    }

    /// Start a plugin below `parent` and return its fiber immediately. Startup
    /// continues asynchronously; `fiber.wait().await` is the Rust equivalent of
    /// awaiting upstream's promise-like fiber.
    pub fn plugin(
        &self,
        parent: &PluginFiber,
        spec: PluginSpec,
        config: Value,
    ) -> Result<PluginFiber, CordisError> {
        parent.assert_active()?;
        let runtime = self.runtime_for(&spec);
        let fiber = PluginFiber::new_plugin(
            parent.clone(),
            config,
            resolve_inject(&spec.inject),
            runtime.clone(),
            self.clone(),
            self.reflect.clone(),
            self.counter(),
        );
        runtime.fibers.push(fiber.clone());

        // Child disposal is an effect of the parent. If the parent unloads, the
        // child is disposed before provider teardown proceeds.
        let child = fiber.clone();
        parent.register_effect(
            disposable(move || {
                let child = child.clone();
                async move { child.dispose().await }
            }),
            "ctx.plugin()",
        )?;

        fiber.ctx().emit(
            "internal/plugin",
            vec![json!({"uid": fiber.uid(), "name": fiber.name()})],
        );
        fiber.initial_resolve();
        Ok(fiber)
    }
}

/// Context passed to native plugin callbacks. `ctx` is the underlying event /
/// effect context, while `fiber`, `reflect` and `registry` expose the exact
/// composition operations JavaScript reaches through proxy mixins.
#[derive(Clone)]
pub struct PluginContext {
    pub ctx: Context,
    pub fiber: PluginFiber,
    pub reflect: ReflectService,
    pub registry: RegistryService,
}

impl PluginContext {
    pub fn plugin(&self, spec: PluginSpec, config: Value) -> Result<PluginFiber, CordisError> {
        self.registry.plugin(&self.fiber, spec, config)
    }

    pub fn inject(
        &self,
        deps: Inject,
        name: Option<String>,
        callback: impl Fn(PluginContext, Value) -> BoxFuture<'static, anyhow::Result<EffectOutput>>
        + Send
        + Sync
        + 'static,
    ) -> Result<PluginFiber, CordisError> {
        self.registry.inject(&self.fiber, deps, name, callback)
    }
}

struct FiberInner {
    uid: Option<u64>,
    state: FiberState,
    parent: Option<PluginFiber>,
    ctx: Context,
    effect_owner: crate::units::u097a::Fiber,
    config: Value,
    effective_config: Option<Value>,
    inject: BTreeMap<String, Value>,
    store: BTreeMap<String, ImplRef>,
    committed: Option<BTreeMap<String, ImplRef>>,
    provisions: Vec<ImplRef>,
    disposables: Vec<crate::units::u097a::Disposable>,
    error: Option<anyhow::Error>,
    revision: u64,
    config_revision: u64,
    epoch: String,
    runtime: Option<PluginRuntime>,
    registry: RegistryService,
    reflect: ReflectService,
}

/// Runtime instance of one plugin application.
///
/// This is a logical fiber. `u097a`'s public `Fiber` does not expose uid
/// assignment or dependency storage (upstream private fields), so the lifecycle
/// state machine lives here while `effect_owner` anchors the underlying context.
/// This is the narrow cross-lane facade documented for integration.
pub struct PluginFiber {
    inner: Arc<Mutex<FiberInner>>,
    lifecycle: Arc<dsh_prelude::tokio::sync::Mutex<()>>,
    transitions: Arc<AtomicUsize>,
    changed: Arc<dsh_prelude::tokio::sync::Notify>,
}

impl Clone for PluginFiber {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            lifecycle: self.lifecycle.clone(),
            transitions: self.transitions.clone(),
            changed: self.changed.clone(),
        }
    }
}

impl PartialEq for PluginFiber {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}
impl Eq for PluginFiber {}

impl fmt::Debug for PluginFiber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginFiber")
            .field("uid", &self.uid())
            .field("state", &self.state())
            .field("name", &self.name())
            .finish()
    }
}

const INACTIVE: &str = "__INACTIVE__";

impl PluginFiber {
    /// Construct the active root fiber.
    pub fn root(ctx: Context, registry: RegistryService, reflect: ReflectService) -> Self {
        Self::new_inner(
            Some(0),
            None,
            ctx.clone(),
            crate::units::u097a::Fiber::root(),
            Value::Null,
            BTreeMap::new(),
            None,
            registry,
            reflect,
            FiberState::Active,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        uid: Option<u64>,
        parent: Option<PluginFiber>,
        ctx: Context,
        effect_owner: crate::units::u097a::Fiber,
        config: Value,
        inject: BTreeMap<String, Value>,
        runtime: Option<PluginRuntime>,
        registry: RegistryService,
        reflect: ReflectService,
        state: FiberState,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FiberInner {
                uid,
                state,
                parent,
                ctx,
                effect_owner,
                config,
                effective_config: None,
                inject,
                store: BTreeMap::new(),
                committed: if uid == Some(0) {
                    Some(BTreeMap::new())
                } else {
                    None
                },
                provisions: Vec::new(),
                disposables: Vec::new(),
                error: None,
                revision: 0,
                config_revision: 0,
                epoch: if uid == Some(0) {
                    "0".into()
                } else {
                    INACTIVE.into()
                },
                runtime,
                registry,
                reflect,
            })),
            lifecycle: Arc::new(dsh_prelude::tokio::sync::Mutex::new(())),
            transitions: Arc::new(AtomicUsize::new(0)),
            changed: Arc::new(dsh_prelude::tokio::sync::Notify::new()),
        }
    }

    fn new_plugin(
        parent: PluginFiber,
        config: Value,
        inject: BTreeMap<String, Value>,
        runtime: PluginRuntime,
        registry: RegistryService,
        reflect: ReflectService,
        uid: u64,
    ) -> Self {
        // u097a cannot allocate non-root uids. A fresh root-shaped owner keeps
        // context effects valid; logical lifecycle identity is the uid above.
        let effect_owner = crate::units::u097a::Fiber::root();
        let ctx = parent.ctx().extend(None, Some(effect_owner.clone()));
        Self::new_inner(
            Some(uid),
            Some(parent),
            ctx,
            effect_owner,
            config,
            inject,
            Some(runtime),
            registry,
            reflect,
            FiberState::Pending,
        )
    }

    pub fn uid(&self) -> Option<u64> {
        self.inner.lock().expect("fiber poisoned").uid
    }

    pub fn state(&self) -> FiberState {
        self.inner.lock().expect("fiber poisoned").state
    }

    pub fn ctx(&self) -> Context {
        self.inner.lock().expect("fiber poisoned").ctx.clone()
    }

    pub fn parent(&self) -> Option<PluginFiber> {
        self.inner.lock().expect("fiber poisoned").parent.clone()
    }

    pub fn raw_config(&self) -> Value {
        self.inner.lock().expect("fiber poisoned").config.clone()
    }

    pub fn effective_config(&self) -> Option<Value> {
        self.inner
            .lock()
            .expect("fiber poisoned")
            .effective_config
            .clone()
    }

    pub fn inject(&self) -> BTreeMap<String, Value> {
        self.inner.lock().expect("fiber poisoned").inject.clone()
    }

    pub fn committed(&self) -> Option<BTreeMap<String, ImplRef>> {
        self.inner.lock().expect("fiber poisoned").committed.clone()
    }

    pub fn error_message(&self) -> Option<String> {
        self.inner
            .lock()
            .expect("fiber poisoned")
            .error
            .as_ref()
            .map(ToString::to_string)
    }

    pub fn runtime(&self) -> Option<PluginRuntime> {
        self.inner.lock().expect("fiber poisoned").runtime.clone()
    }

    pub(crate) fn registry(&self) -> RegistryService {
        self.inner.lock().expect("fiber poisoned").registry.clone()
    }

    pub fn reflect(&self) -> ReflectService {
        self.inner.lock().expect("fiber poisoned").reflect.clone()
    }

    /// The plugin's display name, inherited from the nearest named ancestor.
    pub fn name(&self) -> String {
        let mut current = Some(self.clone());
        while let Some(fiber) = current {
            if let Some(name) = fiber
                .runtime()
                .and_then(|runtime| runtime.name.clone())
                .filter(|name| !name.is_empty())
            {
                return name;
            }
            let parent = fiber.parent();
            if parent.as_ref().is_some_and(|parent| parent == &fiber) || parent.is_none() {
                break;
            }
            current = parent;
        }
        "root".into()
    }

    pub fn assert_active(&self) -> Result<(), CordisError> {
        if self.uid().is_some() {
            Ok(())
        } else {
            Err(CordisError::inactive_effect())
        }
    }

    /// Register a cleanup with this logical fiber. Disposers are invoked in
    /// reverse registration order during unload.
    pub fn register_effect(
        &self,
        dispose: crate::units::u097a::Disposable,
        _label: impl Into<String>,
    ) -> Result<crate::units::u097a::Disposable, CordisError> {
        self.assert_active()?;
        if self.state() == FiberState::Unloading {
            return Err(CordisError::inactive_effect());
        }
        // Public effect disposers are single-shot. The owner may still retain
        // the wrapper until unload, but joining it after a manual cleanup is a
        // no-op rather than running user teardown twice.
        let completion = Arc::new(dsh_prelude::tokio::sync::Mutex::new(false));
        let completion2 = completion.clone();
        let wrapped = disposable(move || {
            let completion = completion2.clone();
            let dispose = dispose.clone();
            async move {
                let mut completed = completion.lock().await;
                if *completed {
                    return;
                }
                dispose().await;
                *completed = true;
            }
        });
        self.inner
            .lock()
            .expect("fiber poisoned")
            .disposables
            .push(wrapped.clone());
        Ok(wrapped)
    }

    /// Execute a synchronous native effect body and register all yielded
    /// disposers atomically as one logical effect.
    pub fn effect_output(
        &self,
        execute: impl FnOnce() -> EffectOutput,
        label: impl Into<String>,
    ) -> Result<crate::units::u097a::Disposable, CordisError> {
        self.assert_active()?;
        let output = execute();
        let items = Arc::new(Mutex::new((output_into_vec(output), false)));
        let cleanup_items = items.clone();
        let cleanup = disposable(move || {
            let items = cleanup_items.clone();
            async move {
                let disposers = {
                    let mut guard = items.lock().expect("effect poisoned");
                    if guard.1 {
                        return;
                    }
                    guard.1 = true;
                    std::mem::take(&mut guard.0)
                };
                for dispose in disposers.into_iter().rev() {
                    dispose().await;
                }
            }
        });
        self.register_effect(cleanup.clone(), label)?;
        Ok(cleanup)
    }

    /// Resolve currently visible dependency implementations into `_store`.
    pub(crate) fn check_impl(&self, name: &str) {
        let (reflect, ctx) = {
            let inner = self.inner.lock().expect("fiber poisoned");
            (inner.reflect.clone(), inner.ctx.clone())
        };
        let impl_ref = reflect
            .get_impl_for_context(&ctx, name, true)
            .and_then(|imp| match imp.check_availability() {
                true => Some(imp),
                false => None,
            });
        let mut inner = self.inner.lock().expect("fiber poisoned");
        if let Some(imp) = impl_ref {
            inner.store.insert(name.to_owned(), imp);
        } else {
            inner.store.remove(name);
        }
    }

    fn dependency_names(&self) -> Vec<String> {
        self.inner
            .lock()
            .expect("fiber poisoned")
            .inject
            .keys()
            .cloned()
            .collect()
    }

    /// Initial dependency resolution after `internal/plugin` publication.
    pub(crate) fn initial_resolve(&self) {
        if self.uid().is_none() {
            return;
        }
        if self
            .parent()
            .is_some_and(|parent| parent.state() == FiberState::Unloading)
        {
            return;
        }
        for name in self.dependency_names() {
            self.check_impl(&name);
        }
        self.refresh();
    }

    fn target_epoch(&self) -> String {
        let inner = self.inner.lock().expect("fiber poisoned");
        if inner.uid.is_none() {
            return INACTIVE.into();
        }
        let mut epoch = inner.revision.to_string();
        for name in inner.inject.keys() {
            let Some(imp) = inner.store.get(name) else {
                return INACTIVE.into();
            };
            epoch.push(':');
            epoch.push_str(&imp.uid.to_string());
        }
        epoch
    }

    fn begin_transition(&self) {
        self.transitions.fetch_add(1, Ordering::SeqCst);
    }

    fn end_transition(&self) {
        self.transitions.fetch_sub(1, Ordering::SeqCst);
        self.changed.notify_waiters();
    }

    /// Re-evaluate the dependency epoch and drive lifecycle in the background,
    /// matching upstream fiber refresh publication.
    pub(crate) fn refresh(&self) {
        if self.uid().is_none() {
            return;
        }
        self.begin_transition();
        let fiber = self.clone();
        dsh_prelude::tokio::spawn(async move {
            fiber.lifecycle_once().await;
            fiber.end_transition();
        });
    }

    async fn lifecycle_once(&self) {
        let _inertia = self.lifecycle.lock().await;
        loop {
            if self.uid().is_none() {
                self.unload_effects(true).await;
                break;
            }
            if self.error_message().is_some() {
                break;
            }
            let target = self.target_epoch();
            let (current, state, has_work) = {
                let inner = self.inner.lock().expect("fiber poisoned");
                (
                    inner.epoch.clone(),
                    inner.state,
                    !inner.disposables.is_empty() || inner.committed.is_some(),
                )
            };
            if target == current && (target != INACTIVE) == (state == FiberState::Active) {
                break;
            }
            if state == FiberState::Active || state == FiberState::Loading || has_work {
                self.unload_effects(false).await;
            }
            if target == INACTIVE {
                self.set_epoch(target);
                self.set_state(FiberState::Pending);
                break;
            }
            self.set_epoch(target.clone());
            if !self.activate(target).await {
                break;
            }
            // Re-evaluate once: dependency publication may have raced startup.
        }
    }

    fn set_epoch(&self, epoch: String) {
        self.inner.lock().expect("fiber poisoned").epoch = epoch;
    }

    fn set_state(&self, state: FiberState) {
        let (old, ctx, uid, reflect, provisions) = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            if inner.state == state {
                return;
            }
            let old = inner.state;
            inner.state = state;
            (
                old,
                inner.ctx.clone(),
                inner.uid,
                inner.reflect.clone(),
                inner.provisions.clone(),
            )
        };
        ctx.emit(
            "internal/status",
            vec![json!({"fiber": uid, "old": format!("{old:?}"), "state": format!("{state:?}")})],
        );
        self.changed.notify_waiters();

        // Upstream `_updateState` notifies dependents whenever a provider crosses
        // the ACTIVE/NON-ACTIVE boundary. This is essential teardown ordering:
        // dependents start unloading before the provider waits on them.
        if (old == FiberState::Active) != (state == FiberState::Active) {
            for imp in provisions {
                let isolate = imp.isolate.clone();
                let filter = Arc::new(move |ctx: &Context, service_name: &str| {
                    ctx.isolate_map()
                        .get(service_name)
                        .cloned()
                        .unwrap_or_else(|| format!("cordis.service:{service_name}"))
                        == isolate
                });
                reflect.notify(&[imp.name.clone()], Some(filter));
            }
        }
    }

    /// Evaluate a raw candidate through `internal/config` and then the runtime
    /// schema. The event payload is the fiber identity JSON used throughout the
    /// native port; the terminal returns the unevaluated candidate exactly as
    /// upstream's bottom waterfall step.
    async fn resolve_config_candidate(&self, candidate: Value) -> anyhow::Result<Value> {
        let runtime = self.runtime();
        let uid = self.uid();
        let resolved = self
            .ctx()
            .waterfall(
                "internal/config",
                vec![json!({"uid": uid})],
                Arc::new(move |_| {
                    let candidate = candidate.clone();
                    Box::pin(async move { candidate })
                }),
            )
            .await;
        if let Some(runtime) = runtime {
            runtime
                .spec
                .validate_config(resolved)
                .map_err(|error| anyhow::anyhow!(error.to_string()))
        } else {
            Ok(resolved)
        }
    }

    async fn activate(&self, epoch: String) -> bool {
        let own_uid = self.uid().unwrap_or_default();
        let (runtime, reflect, registry, ctx, config) = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            inner.committed = Some(inner.store.clone());
            for imp in inner.store.values() {
                imp.add_dependent(own_uid);
            }
            (
                inner.runtime.clone(),
                inner.reflect.clone(),
                inner.registry.clone(),
                inner.ctx.clone(),
                inner.config.clone(),
            )
        };
        let Some(runtime) = runtime else {
            return false;
        };
        self.set_state(FiberState::Loading);
        let validated = match self.resolve_config_candidate(config).await {
            Ok(value) => value,
            Err(error) => {
                self.fail_activation(error).await;
                return false;
            }
        };
        {
            self.inner.lock().expect("fiber poisoned").effective_config = Some(validated.clone());
        }
        let plugin_ctx = PluginContext {
            ctx: ctx.clone(),
            fiber: self.clone(),
            reflect,
            registry,
        };
        let result = (runtime.spec.callback)(plugin_ctx, validated).await;
        match result {
            Ok(output) => {
                for dispose in output_into_vec(output) {
                    let _ = self.register_effect(dispose, "plugin startup effect");
                }
                if self.target_epoch() == epoch && self.error_message().is_none() {
                    self.set_state(FiberState::Active);
                    true
                } else {
                    true
                }
            }
            Err(error) => {
                self.fail_activation(error).await;
                false
            }
        }
    }

    async fn fail_activation(&self, error: anyhow::Error) {
        self.unload_effects(false).await;
        let mut inner = self.inner.lock().expect("fiber poisoned");
        inner.error = Some(anyhow::anyhow!(error.to_string()));
        inner.epoch = INACTIVE.into();
        drop(inner);
        self.ctx()
            .logger("cordis")
            .error(vec![json!(error.to_string())]);
        self.set_state(FiberState::Failed);
    }

    async fn unload_effects(&self, final_dispose: bool) {
        let already = self.state();
        if already != FiberState::Disposed {
            self.set_state(FiberState::Unloading);
        }

        // Provider provisions wait for dependent teardown before removal. Wait
        // on each implementation's notify object; every dependent release uses
        // `notify_waiters`, so no wakeup is missed while registered.
        loop {
            let provisions = {
                let inner = self.inner.lock().expect("fiber poisoned");
                inner.provisions.clone()
            };
            let pending: Vec<_> = provisions
                .into_iter()
                .filter(|imp| imp.dependent_count() > 0)
                .collect();
            if pending.is_empty() {
                break;
            }
            for imp in pending {
                imp.wait_dependents_empty().await;
            }
        }

        let disposables = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            std::mem::take(&mut inner.disposables)
        };
        for dispose in disposables.into_iter().rev() {
            dispose().await;
        }

        let committed = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            inner.committed.take()
        };
        if let Some(committed) = committed {
            for imp in committed.values() {
                imp.remove_dependent(self.uid().unwrap_or_default());
            }
        }

        if final_dispose {
            let effect_owner = self
                .inner
                .lock()
                .expect("fiber poisoned")
                .effect_owner
                .clone();
            effect_owner.dispose().await;
        }
        self.changed.notify_waiters();
    }

    /// Wait for currently scheduled lifecycle transitions and surface startup errors.
    pub async fn wait(&self) -> anyhow::Result<Self> {
        while self.transitions.load(Ordering::SeqCst) != 0 {
            dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        if let Some(error) = self.error_message() {
            return Err(anyhow::anyhow!(error));
        }
        Ok(self.clone())
    }

    /// Dispose and immediately reload using retained raw config.
    pub async fn restart(&self) -> anyhow::Result<()> {
        self.assert_active()?;
        self.inner.lock().expect("fiber poisoned").revision += 1;
        self.begin_transition();
        self.lifecycle_once().await;
        self.end_transition();
        self.wait().await.map(|_| ())
    }

    /// Resolve a candidate, retain raw config, then route the restart decision
    /// through `internal/update`. A waterfall listener that does not delegate
    /// vetoes the restart; in that case the resolved candidate is published as
    /// the effective config when no newer update/restart raced it.
    pub async fn update(&self, config: Value, no_save: bool) -> anyhow::Result<()> {
        self.assert_active()?;
        let loaded = matches!(self.state(), FiberState::Active | FiberState::Loading);
        let resolved = if loaded {
            Some(self.resolve_config_candidate(config.clone()).await?)
        } else {
            None
        };
        if !no_save {
            self.ctx().emit(
                "internal/commit",
                vec![json!({"fiber": self.uid()}), config.clone()],
            );
        }
        let config_revision = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            inner.config = config;
            inner.error = None;
            inner.config_revision += 1;
            inner.config_revision
        };
        if !loaded {
            return self.restart().await;
        }

        let restarted = Arc::new(AtomicUsize::new(0));
        let restarted_terminal = restarted.clone();
        let fiber = self.clone();
        let resolved_for_update = resolved.clone().unwrap_or(Value::Null);
        self.ctx()
            .waterfall(
                "internal/update",
                vec![json!({"uid": self.uid()}), resolved_for_update.clone()],
                Arc::new(move |_| {
                    let restarted = restarted_terminal.clone();
                    let fiber = fiber.clone();
                    Box::pin(async move {
                        restarted.fetch_add(1, Ordering::SeqCst);
                        match fiber.restart().await {
                            Ok(()) => json!(true),
                            Err(error) => json!({"error": error.to_string()}),
                        }
                    })
                }),
            )
            .await;

        if restarted.load(Ordering::SeqCst) == 0 {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            if inner.uid.is_some() && inner.config_revision == config_revision {
                inner.effective_config = resolved;
            }
            return Ok(());
        }
        self.wait().await.map(|_| ())
    }

    /// Dispose permanently. Repeated calls join completion and remain no-ops.
    pub async fn dispose(&self) {
        let should_dispose = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            if inner.uid.is_some() {
                inner.uid = None;
                true
            } else {
                false
            }
        };
        if !should_dispose {
            while self.transitions.load(Ordering::SeqCst) != 0 {
                dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            return;
        }
        self.ctx().emit(
            "internal/plugin",
            vec![json!({"uid": self.uid(), "disposed": true})],
        );
        self.begin_transition();
        let _inertia = self.lifecycle.lock().await;
        self.unload_effects(true).await;
        let runtime = {
            let mut inner = self.inner.lock().expect("fiber poisoned");
            inner.state = FiberState::Disposed;
            inner.epoch = INACTIVE.into();
            inner.runtime.clone()
        };
        if let Some(runtime) = runtime {
            runtime.fibers.delete(self);
            self.registry().remove_runtime_if_empty(runtime.id);
        }
        self.end_transition();
    }

    pub(crate) fn add_provision(&self, imp: ImplRef) {
        let mut inner = self.inner.lock().expect("fiber poisoned");
        if !inner
            .provisions
            .iter()
            .any(|existing| existing.uid == imp.uid)
        {
            inner.provisions.push(imp);
        }
    }

    pub(crate) fn remove_provision(&self, impl_uid: u64) {
        self.inner
            .lock()
            .expect("fiber poisoned")
            .provisions
            .retain(|imp| imp.uid != impl_uid);
    }

    pub(crate) fn provisions(&self) -> Vec<ImplRef> {
        self.inner
            .lock()
            .expect("fiber poisoned")
            .provisions
            .clone()
    }
}

fn output_into_vec(output: EffectOutput) -> Vec<crate::units::u097a::Disposable> {
    match output {
        EffectOutput::None => Vec::new(),
        EffectOutput::One(dispose) => vec![dispose],
        EffectOutput::Many(disposes) => disposes,
    }
}

/// Validation helper mirroring upstream `resolveConfig` for integrations that
/// validate outside plugin startup.
pub fn resolve_config(spec: &PluginSpec, config: Value) -> Result<Value, ValidationError> {
    spec.validate_config(config)
}

/// Construct a standard validation error from normalized messages.
pub fn validation_error(
    issues: impl IntoIterator<Item = (String, Vec<String>)>,
) -> ValidationError {
    ValidationError {
        issues: issues
            .into_iter()
            .map(|(message, path)| ValidationIssue { message, path })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u097a::{Context, EffectOutput};

    fn install() -> (Context, ReflectService, RegistryService, PluginFiber) {
        let ctx = Context::new();
        let reflect = ReflectService::new(ctx.clone());
        let registry = RegistryService::new(ctx.clone(), reflect.clone());
        let root = PluginFiber::root(ctx.clone(), registry.clone(), reflect.clone());
        (ctx, reflect, registry, root)
    }

    #[test]
    fn inject_array_resolves_to_null_map() {
        let resolved = resolve_inject(&Inject::array(["a", "b"]));
        assert_eq!(resolved["a"], Value::Null);
        assert_eq!(resolved["b"], Value::Null);
    }

    #[tokio::test]
    async fn registry_deduplicates_runtime_and_delete_disposes_fibers() {
        let (_ctx, _reflect, registry, root) = install();
        let spec = PluginSpec::function(Some("x".to_owned()), |_ctx, _config| async {
            Ok(EffectOutput::None)
        });
        let first = registry.plugin(&root, spec.clone(), Value::Null).unwrap();
        let second = registry.plugin(&root, spec.clone(), Value::Null).unwrap();
        assert_eq!(registry.size(), 1);
        first.wait().await.unwrap();
        second.wait().await.unwrap();
        assert_eq!(registry.get(&spec).unwrap().fibers.len(), 2);
        registry.delete(&spec).await;
        assert_eq!(first.state(), FiberState::Disposed);
        assert_eq!(second.state(), FiberState::Disposed);
        assert!(!registry.has(&spec));
    }

    #[tokio::test]
    async fn update_validates_before_commit_and_restart_reloads() {
        let (_ctx, _reflect, registry, root) = install();
        let activations = Arc::new(AtomicUsize::new(0));
        let activations2 = activations.clone();
        let spec = PluginSpec::function(Some("updatable".to_owned()), move |_ctx, config| {
            let activations = activations2.clone();
            async move {
                activations.fetch_add(1, Ordering::SeqCst);
                assert_eq!(config["ok"], Value::Bool(true));
                Ok(EffectOutput::None)
            }
        })
        .validator(Arc::new(FnValidator(|config: Value| {
            if config["ok"] == Value::Bool(true) {
                Ok(config)
            } else {
                Err(validation_error([("must be ok".to_owned(), vec![])]))
            }
        })));
        let fiber = registry.plugin(&root, spec, json!({"ok": true})).unwrap();
        fiber.wait().await.unwrap();
        assert_eq!(activations.load(Ordering::SeqCst), 1);

        let error = fiber.update(json!({"ok": false}), true).await.unwrap_err();
        assert!(error.to_string().contains("must be ok"));
        assert_eq!(fiber.raw_config(), json!({"ok": true}));
        assert_eq!(activations.load(Ordering::SeqCst), 1);

        fiber
            .update(json!({"ok": true, "next": 1}), true)
            .await
            .unwrap();
        assert_eq!(fiber.raw_config(), json!({"ok": true, "next": 1}));
        assert_eq!(activations.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn invalid_config_fails_fiber_with_exact_prefix() {
        let (_ctx, _reflect, registry, root) = install();
        let spec = PluginSpec::function(Some("bad".to_owned()), |_ctx, _config| async {
            Ok(EffectOutput::None)
        })
        .validator(Arc::new(FnValidator(|_| {
            Err(validation_error([(
                "required".to_owned(),
                vec!["x".to_owned()],
            )]))
        })));
        let fiber = registry.plugin(&root, spec, Value::Null).unwrap();
        let error = fiber.wait().await.unwrap_err().to_string();
        assert!(error.starts_with("invalid config:"), "{error}");
        assert!(error.contains("required (at x)"), "{error}");
        assert_eq!(fiber.state(), FiberState::Failed);
    }
}
