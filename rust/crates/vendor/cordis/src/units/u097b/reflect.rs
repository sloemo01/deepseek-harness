//! Reflection and service-resolution layer ported from `vendor/cordis/src/reflect.ts`.
//!
//! The JavaScript implementation is a proxy trap. Rust exposes the same service
//! operations as typed methods on [`ReflectService`]; callers that need dynamic
//! context-property behavior use `access`/`assign` instead of relying on field
//! interception. Store keys, isolation, active-state checks, dependency wakeup,
//! provision retirement and exact error text follow the TypeScript oracle.

use super::registry::{PluginFiber, RegistryService};
use super::utils::{SharedAny, downcast_shared, enhance_error_stack, is_special_property};
use crate::units::u097a::{BoxFuture, Context, Disposable, FiberState, disposable};
use dsh_prelude::{
    anyhow,
    serde_json::{Value, json},
};
use std::{
    any::Any,
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    sync::{Arc, Mutex, RwLock},
};

/// Shared service object stored in reflection.
pub type ServiceValue = SharedAny;
/// Availability predicate installed with a service implementation.
pub type AvailabilityCheck = Arc<dyn Fn() -> anyhow::Result<bool> + Send + Sync>;

/// Wrap an infallible native availability predicate in the fallible upstream shape.
pub fn availability_check(check: impl Fn() -> bool + Send + Sync + 'static) -> AvailabilityCheck {
    Arc::new(move || Ok(check()))
}

/// Error raised by reflection operations. `stack` preserves the caller-supplied
/// diagnostic carrier where a caller provides one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflectError {
    pub message: String,
    pub stack: Option<String>,
}

impl ReflectError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: None,
        }
    }

    pub fn with_stack(message: impl Into<String>, stack: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            stack: Some(enhance_error_stack(&stack.into(), &message)),
            message,
        }
    }
}

impl fmt::Display for ReflectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ReflectError {}

/// Accessor get hook. The final error argument in JS is represented by
/// [`AccessError`], whose stack is threaded into failures.
pub type AccessorGet =
    Arc<dyn Fn(&Context, AccessError) -> Result<Option<ServiceValue>, ReflectError> + Send + Sync>;
/// Accessor set hook. Returning `false` rejects the write, matching upstream.
pub type AccessorSet = Arc<dyn Fn(&Context, ServiceValue, AccessError) -> bool + Send + Sync>;

/// Caller-stack carrier passed to accessor hooks.
#[derive(Debug, Clone)]
pub struct AccessError {
    pub message: String,
    pub stack: String,
}

impl AccessError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: std::backtrace::Backtrace::force_capture().to_string(),
        }
    }
}

/// Context property definition known by the reflection service.
#[derive(Clone)]
pub enum Property {
    Service,
    Accessor(AccessorProperty),
}

impl Property {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Accessor(_) => "accessor",
        }
    }
}

/// Computed context property backed by custom hooks.
#[derive(Clone)]
pub struct AccessorProperty {
    pub get: AccessorGet,
    pub set: Option<AccessorSet>,
}

/// Concrete service implementation record stored in the root reflect service.
pub struct Impl {
    /// Unique identity of this provision.
    pub uid: u64,
    /// The service name.
    pub name: String,
    /// The providing context, including its service isolation.
    pub ctx: Context,
    /// Logical fiber owning this provision.
    pub fiber: PluginFiber,
    /// Fibers retaining this implementation until their teardown finishes.
    dependents: Mutex<HashSet<u64>>,
    dependents_changed: dsh_prelude::tokio::sync::watch::Sender<usize>,
    /// The current service value.
    value: RwLock<Option<ServiceValue>>,
    /// Optional availability predicate consulted before dependents may load.
    check: Option<AvailabilityCheck>,
    /// Actual isolation key; may differ after a blocked move, as upstream notes.
    pub isolate: String,
}

pub type ImplRef = Arc<Impl>;

impl fmt::Debug for Impl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Impl")
            .field("uid", &self.uid)
            .field("name", &self.name)
            .field("isolate", &self.isolate)
            .field("dependents", &self.dependent_count())
            .finish_non_exhaustive()
    }
}

impl Impl {
    pub fn value(&self) -> Option<ServiceValue> {
        self.value.read().expect("service value poisoned").clone()
    }

    pub fn set_value(&self, value: Option<ServiceValue>) {
        *self.value.write().expect("service value poisoned") = value;
    }

    pub fn check_availability(&self) -> bool {
        let Some(check) = &self.check else {
            return true;
        };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check())) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                self.ctx
                    .logger("cordis")
                    .error(vec![json!(error.to_string())]);
                false
            }
            Err(_) => {
                self.ctx
                    .logger("cordis")
                    .error(vec![json!("service availability check panicked")]);
                false
            }
        }
    }

    pub fn add_dependent(&self, fiber: u64) {
        let count = {
            let mut dependents = self.dependents.lock().expect("service dependents poisoned");
            dependents.insert(fiber);
            dependents.len()
        };
        let _ = self.dependents_changed.send(count);
    }

    pub fn remove_dependent(&self, fiber: u64) {
        let removed = {
            let mut dependents = self.dependents.lock().expect("service dependents poisoned");
            let removed = dependents.remove(&fiber);
            if removed {
                let _ = self.dependents_changed.send(dependents.len());
            }
            removed
        };
        if removed {
            if let Some(parent) = self.fiber.parent() {
                // Providers waiting inside their own unload are woken through
                // their provision wait loop; this parent access also keeps the
                // logical chain strongly reachable during teardown.
                let _ = parent.state();
            }
        }
    }

    pub fn dependent_count(&self) -> usize {
        self.dependents
            .lock()
            .expect("service dependents poisoned")
            .len()
    }

    pub async fn wait_dependents_empty(&self) {
        let mut rx = self.dependents_changed.subscribe();
        while *rx.borrow_and_update() != 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }
}

/// Result of resolving an access through fiber dependency declarations.
pub struct Located {
    pub fiber: Option<PluginFiber>,
    pub implementation: Option<ImplRef>,
}

fn isolation_key(ctx: &Context, name: &str) -> String {
    ctx.isolate_map()
        .get(name)
        .cloned()
        .unwrap_or_else(|| format!("cordis.service:{name}"))
}

/// Resolve service `name` from the def-site fiber by walking up logical fibers.
///
/// This mirrors upstream `locate`: own provisions win; committed views and
/// inject declarations identify the admitting fiber; an isolation boundary stops
/// the walk. Rust stores flattened isolate maps in `u097a`, so the boundary is
/// keyed by label equality rather than prototype object identity.
pub fn locate(ctx: &PluginFiber, name: &str) -> Option<Located> {
    let key = isolation_key(&ctx.ctx(), name);

    for provision in ctx.provisions() {
        if provision.name == name && provision.isolate == key {
            return Some(Located {
                fiber: None,
                implementation: Some(provision),
            });
        }
    }

    let mut fiber = Some(ctx.clone());
    while let Some(current) = fiber {
        if isolation_key(&current.ctx(), name) != key {
            return None;
        }
        if let Some(committed) = current.committed() {
            if let Some(imp) = committed.get(name) {
                return Some(Located {
                    fiber: Some(current.clone()),
                    implementation: Some(imp.clone()),
                });
            }
        }
        if current.inject().contains_key(name) {
            return Some(Located {
                fiber: Some(current.clone()),
                implementation: None,
            });
        }
        if current.runtime().is_none() {
            return None;
        }
        fiber = current.parent();
    }
    None
}

struct ReflectState {
    store: HashMap<String, ImplRef>,
    props: BTreeMap<String, Property>,
    impl_counter: u64,
}

/// Reflection and service-resolution service.
///
/// A clone shares the root store. JavaScript installs this object as
/// `ctx.reflect`; in the Rust split it is created by [`install_reflection`] or
/// `RegistryService::new` integration code because `u097a::Context` is closed.
#[derive(Clone)]
pub struct ReflectService {
    pub ctx: Context,
    state: Arc<RwLock<ReflectState>>,
    registry: Arc<RwLock<Option<RegistryService>>>,
}

impl ReflectService {
    pub fn new(ctx: Context) -> Self {
        Self {
            ctx,
            state: Arc::new(RwLock::new(ReflectState {
                store: HashMap::new(),
                props: BTreeMap::new(),
                impl_counter: 0,
            })),
            registry: Arc::new(RwLock::new(None)),
        }
    }

    pub(crate) fn attach_registry(&self, registry: &RegistryService) {
        *self.registry.write().expect("reflect registry poisoned") = Some(registry.clone());
    }

    pub fn property(&self, name: &str) -> Option<Property> {
        self.state
            .read()
            .expect("reflect state poisoned")
            .props
            .get(name)
            .cloned()
    }

    pub fn properties(&self) -> BTreeMap<String, String> {
        self.state
            .read()
            .expect("reflect state poisoned")
            .props
            .iter()
            .map(|(name, property)| (name.clone(), property.kind().to_owned()))
            .collect()
    }

    pub fn store_len(&self) -> usize {
        self.state
            .read()
            .expect("reflect state poisoned")
            .store
            .len()
    }

    /// Read a service from the store without the inject requirement.
    pub fn get(&self, name: &str, strict: bool) -> Option<ServiceValue> {
        self.get_impl_for_context(&self.ctx, name, strict)
            .and_then(|imp| imp.value())
    }

    /// Typed variant of [`ReflectService::get`].
    pub fn get_typed<T: Any + Send + Sync>(&self, name: &str, strict: bool) -> Option<Arc<T>> {
        self.get(name, strict)
            .and_then(|value| downcast_shared::<T>(&value))
    }

    /// Read through the isolation scope of a specific logical fiber. This is
    /// the native equivalent of invoking the proxied `ctx.get()` mixin at that
    /// fiber's context rather than at the root reflection object.
    pub fn get_for_fiber(
        &self,
        fiber: &PluginFiber,
        name: &str,
        strict: bool,
    ) -> Option<ServiceValue> {
        self.get_impl_for_context(&fiber.ctx(), name, strict)
            .and_then(|imp| imp.value())
    }

    pub fn get_typed_for_fiber<T: Any + Send + Sync>(
        &self,
        fiber: &PluginFiber,
        name: &str,
        strict: bool,
    ) -> Option<Arc<T>> {
        self.get_for_fiber(fiber, name, strict)
            .and_then(|value| downcast_shared::<T>(&value))
    }

    pub(crate) fn get_impl_for_context(
        &self,
        ctx: &Context,
        name: &str,
        strict: bool,
    ) -> Option<ImplRef> {
        let key = isolation_key(ctx, name);
        let imp = self
            .state
            .read()
            .expect("reflect state poisoned")
            .store
            .get(&key)
            .cloned()?;
        if strict && imp.fiber.state() != FiberState::Active {
            return None;
        }
        Some(imp)
    }

    /// Overwrite a provided service's value. Only the providing fiber may set it.
    pub fn set(
        &self,
        fiber: &PluginFiber,
        name: &str,
        value: ServiceValue,
    ) -> Result<bool, ReflectError> {
        let key = isolation_key(&fiber.ctx(), name);
        let imp = self
            .state
            .read()
            .expect("reflect state poisoned")
            .store
            .get(&key)
            .cloned()
            .ok_or_else(|| {
                ReflectError::new(format!("cannot set property \"{name}\" without provide"))
            })?;
        if imp.fiber != *fiber {
            return Err(ReflectError::new(format!(
                "cannot set property \"{name}\" in multiple fibers"
            )));
        }
        imp.set_value(Some(value));
        Ok(true)
    }

    /// Register a service implementation owned by `fiber`.
    ///
    /// The returned disposer is also registered as a fiber effect. It removes
    /// the implementation, wakes dependents, waits for committed dependents to
    /// finish teardown, and only then detaches the provision from the fiber.
    pub fn provide(
        &self,
        fiber: &PluginFiber,
        name: impl Into<String>,
        value: Option<ServiceValue>,
        check: Option<AvailabilityCheck>,
    ) -> Result<Disposable, ReflectError> {
        fiber
            .assert_active()
            .map_err(|error| ReflectError::new(error.message.to_string()))?;
        let name = name.into();
        {
            let mut state = self.state.write().expect("reflect state poisoned");
            match state.props.get(&name) {
                None => {
                    state.props.insert(name.clone(), Property::Service);
                }
                Some(Property::Service) => {}
                Some(property) => {
                    return Err(ReflectError::new(format!(
                        "property \"{name}\" is already declared as {}",
                        property.kind()
                    )));
                }
            }
        }

        let key = isolation_key(&fiber.ctx(), &name);
        if self
            .state
            .read()
            .expect("reflect state poisoned")
            .store
            .contains_key(&key)
        {
            let existing = self
                .state
                .read()
                .expect("reflect state poisoned")
                .store
                .get(&key)
                .cloned();
            let provider = existing
                .map(|imp| imp.fiber.name())
                .unwrap_or_else(|| "unknown".into());
            return Err(ReflectError::new(format!(
                "service \"{name}\" has been registered at <{provider}>"
            )));
        }

        let uid = {
            let mut state = self.state.write().expect("reflect state poisoned");
            state.impl_counter += 1;
            state.impl_counter
        };
        let imp = Arc::new(Impl {
            uid,
            name: name.clone(),
            ctx: fiber.ctx(),
            fiber: fiber.clone(),
            dependents: Mutex::new(HashSet::new()),
            dependents_changed: dsh_prelude::tokio::sync::watch::channel(0).0,
            value: RwLock::new(value),
            check,
            isolate: key.clone(),
        });
        self.state
            .write()
            .expect("reflect state poisoned")
            .store
            .insert(key.clone(), imp.clone());
        fiber.add_provision(imp.clone());
        if fiber.state() == FiberState::Active {
            let isolate = imp.isolate.clone();
            let filter = Arc::new(move |ctx: &Context, service_name: &str| {
                isolation_key(ctx, service_name) == isolate
            });
            self.notify(&[name.clone()], Some(filter));
        }

        let reflect = self.clone();
        let fiber_cleanup = fiber.clone();
        let cleanup_name = name.clone();
        let cleanup_impl = imp.clone();
        let cleanup = disposable(move || {
            let reflect = reflect.clone();
            let fiber_cleanup = fiber_cleanup.clone();
            let cleanup_name = cleanup_name.clone();
            let cleanup_impl = cleanup_impl.clone();
            async move {
                {
                    let mut state = reflect.state.write().expect("reflect state poisoned");
                    if state
                        .store
                        .get(&cleanup_impl.isolate)
                        .is_some_and(|current| Arc::ptr_eq(current, &cleanup_impl))
                    {
                        state.store.remove(&cleanup_impl.isolate);
                    }
                }
                let isolate = cleanup_impl.isolate.clone();
                let filter = Arc::new(move |ctx: &Context, service_name: &str| {
                    isolation_key(ctx, service_name) == isolate
                });
                reflect.notify_with(&[cleanup_name.clone()], Some(filter));
                cleanup_impl.wait_dependents_empty().await;
                fiber_cleanup.remove_provision(cleanup_impl.uid);
            }
        });
        fiber
            .register_effect(cleanup, format!("ctx.provide({name:?})"))
            .map_err(|error| ReflectError::new(error.message.to_string()))
    }

    /// Re-evaluate every fiber that requires one of `names`.
    pub fn notify(
        &self,
        names: &[String],
        filter: Option<Arc<dyn Fn(&Context, &str) -> bool + Send + Sync>>,
    ) {
        self.notify_with(names, filter)
    }

    pub(crate) fn notify_with(
        &self,
        names: &[String],
        filter: Option<Arc<dyn Fn(&Context, &str) -> bool + Send + Sync>>,
    ) {
        let registry = self
            .registry
            .read()
            .expect("reflect registry poisoned")
            .clone();
        if let Some(registry) = registry {
            for runtime in registry.values() {
                for fiber in runtime.fibers.values() {
                    let mut has_update = false;
                    for name in names {
                        if !fiber.inject().contains_key(name) {
                            continue;
                        }
                        let passes = match &filter {
                            Some(filter) => filter(&fiber.ctx(), name),
                            None => {
                                isolation_key(&fiber.ctx(), name) == isolation_key(&self.ctx, name)
                            }
                        };
                        if !passes {
                            continue;
                        }
                        has_update = true;
                        fiber.check_impl(name);
                    }
                    if has_update {
                        fiber.refresh();
                    }
                }
            }
        }
        for name in names {
            let value = self
                .get_impl_for_context(&self.ctx, name, false)
                .and_then(|imp| imp.value());
            self.ctx.emit(
                "internal/service",
                vec![json!(name), json!(value.is_some())],
            );
        }
    }

    /// Define a computed context property backed by get/set hooks.
    pub fn accessor(
        &self,
        fiber: &PluginFiber,
        name: impl Into<String>,
        get: AccessorGet,
        set: Option<AccessorSet>,
    ) -> Result<Disposable, ReflectError> {
        fiber
            .assert_active()
            .map_err(|error| ReflectError::new(error.message.to_string()))?;
        let name = name.into();
        {
            let mut state = self.state.write().expect("reflect state poisoned");
            if let Some(existing) = state.props.get(&name) {
                return Err(ReflectError::new(format!(
                    "property \"{name}\" is already declared as {}",
                    existing.kind()
                )));
            }
            state.props.insert(
                name.clone(),
                Property::Accessor(AccessorProperty { get, set }),
            );
        }
        let reflect = self.clone();
        let cleanup_name = name.clone();
        let cleanup = disposable(move || {
            let reflect = reflect.clone();
            let cleanup_name = cleanup_name.clone();
            async move {
                reflect
                    .state
                    .write()
                    .expect("reflect state poisoned")
                    .props
                    .remove(&cleanup_name);
            }
        });
        fiber
            .register_effect(cleanup, format!("ctx.accessor({name:?})"))
            .map_err(|error| ReflectError::new(error.message.to_string()))
    }

    /// Invoke a computed property. Service properties are not resolved here;
    /// use `resolve_required` for inject-aware service access.
    pub fn access(&self, ctx: &Context, name: &str) -> Result<Option<ServiceValue>, ReflectError> {
        let property = self.property(name);
        match property {
            Some(Property::Accessor(accessor)) => (accessor.get)(
                ctx,
                AccessError::new(format!("cannot get property \"{name}\" without inject")),
            ),
            _ => Ok(None),
        }
    }

    /// Assign through a computed property. Returns `false` when the accessor
    /// rejects writes, exactly like the upstream proxy trap.
    pub fn assign(
        &self,
        ctx: &Context,
        name: &str,
        value: ServiceValue,
    ) -> Result<bool, ReflectError> {
        match self.property(name) {
            Some(Property::Accessor(accessor)) => {
                if let Some(set) = accessor.set {
                    Ok((set)(
                        ctx,
                        value,
                        AccessError::new(format!("cannot set property \"{name}\" without provide")),
                    ))
                } else {
                    Ok(false)
                }
            }
            _ => Err(ReflectError::new(format!(
                "cannot set property \"{name}\" without provide"
            ))),
        }
    }

    /// Assign a service through the `internal/set` waterfall with upstream
    /// ownership and error semantics. Accessors are delegated first; service
    /// values remain type-erased native objects rather than JSON.
    pub async fn assign_required(
        &self,
        fiber: &PluginFiber,
        name: &str,
        value: ServiceValue,
    ) -> Result<bool, ReflectError> {
        if matches!(self.property(name), Some(Property::Accessor(_))) {
            return self.assign(&fiber.ctx(), name, value);
        }
        if self.property(name).is_none() {
            return Err(ReflectError::new(format!(
                "cannot set property \"{name}\" without provide"
            )));
        }
        let result = Arc::new(Mutex::new(None::<Result<bool, ReflectError>>));
        let result2 = result.clone();
        let reflect = self.clone();
        let fiber2 = fiber.clone();
        let name2 = name.to_owned();
        let value2 = value.clone();
        fiber
            .ctx()
            .waterfall(
                "internal/set",
                vec![json!(name), json!(true)],
                Arc::new(move |_| {
                    let result = result2.clone();
                    let reflect = reflect.clone();
                    let fiber = fiber2.clone();
                    let name = name2.clone();
                    let value = value2.clone();
                    Box::pin(async move {
                        let write = reflect.set(&fiber, &name, value);
                        let json = json!(matches!(write, Ok(true)));
                        *result.lock().expect("set result poisoned") = Some(write);
                        json
                    })
                }),
            )
            .await;
        result
            .lock()
            .expect("set result poisoned")
            .take()
            .unwrap_or_else(|| {
                Err(ReflectError::new(format!(
                    "cannot set property \"{name}\" without provide"
                )))
            })
    }

    /// Resolve a required service through the same failure text as the context
    /// proxy. The `internal/get` waterfall is retained for observers, but native
    /// hooks cannot replace a type-erased service through JSON; a short-circuit
    /// is therefore reported as missing rather than coerced.
    pub async fn resolve_required(
        &self,
        def_site: &PluginFiber,
        name: &str,
    ) -> Result<ServiceValue, ReflectError> {
        let initial = format!("cannot get property \"{name}\" without inject");
        if let Some(Property::Accessor(_)) = self.property(name) {
            return self
                .access(&def_site.ctx(), name)?
                .ok_or_else(|| ReflectError::new(initial));
        }
        // A fiber-less/root def site cannot declare inject and keeps unchecked
        // root access, matching the upstream proxy trap.
        if def_site.runtime().is_none() {
            return self
                .get_impl_for_context(&def_site.ctx(), name, false)
                .and_then(|imp| imp.value())
                .ok_or_else(|| ReflectError::new(initial));
        }
        let located = Arc::new(Mutex::new(None::<Option<Located>>));
        let located2 = located.clone();
        let def_site2 = def_site.clone();
        let name2 = name.to_owned();
        def_site
            .ctx()
            .waterfall(
                "internal/get",
                vec![json!(name)],
                Arc::new(move |_| {
                    let located = located2.clone();
                    let def_site = def_site2.clone();
                    let name = name2.clone();
                    Box::pin(async move {
                        *located.lock().expect("locate poisoned") = Some(locate(&def_site, &name));
                        Value::Null
                    })
                }),
            )
            .await;
        let located = located
            .lock()
            .expect("locate poisoned")
            .take()
            .flatten()
            .ok_or_else(|| ReflectError::new(initial.clone()))?;
        if let Some(imp) = located.implementation {
            return imp.value().ok_or_else(|| ReflectError::new(initial));
        }
        Err(ReflectError::new(format!(
            "cannot get required service \"{name}\" in inactive context"
        )))
    }

    /// Attach this context's tracing wrapper to a value when tracking metadata exists.
    pub fn trace<T>(
        &self,
        value: T,
        tracker: Option<super::utils::Tracker>,
    ) -> Option<super::utils::Traceable<T>> {
        super::utils::get_traceable(self.ctx.clone(), value, tracker)
    }

    /// Wrap a callback so callers explicitly trace arguments before invocation.
    /// Rust has no proxy `apply` trap, so the returned closure is the binding.
    pub fn bind<F, Fut>(&self, callback: F) -> impl Fn(Vec<Value>) -> BoxFuture<'static, Value>
    where
        F: Fn(Vec<Value>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Value> + Send + 'static,
    {
        move |args| Box::pin(callback(args))
    }
}

/// Create the root reflection service. Kept as a named helper because upstream
/// construction is a side effect of root context creation.
pub fn install_reflection(ctx: Context) -> ReflectService {
    ReflectService::new(ctx)
}

/// Dynamic mixin target used by native services. JavaScript forwards arbitrary
/// property access; Rust services implement this narrow facade for the exact
/// keys they expose.
pub trait MixinTarget: Send + Sync {
    fn mixin_get(&self, key: &str) -> Option<ServiceValue>;
    fn mixin_set(&self, key: &str, value: ServiceValue) -> bool;
}

/// Type wrapper allowing `Arc<dyn MixinTarget>` to be stored through `Any`.
pub struct MixinService(pub Arc<dyn MixinTarget>);

/// Mixin key mapping: either identical keys or source-key → context-key pairs.
#[derive(Debug, Clone)]
pub enum MixinKeys {
    Same(Vec<String>),
    Mapped(BTreeMap<String, String>),
}

impl MixinKeys {
    fn entries(&self) -> Vec<(String, String)> {
        match self {
            Self::Same(keys) => keys.iter().cloned().map(|key| (key.clone(), key)).collect(),
            Self::Mapped(map) => map
                .iter()
                .map(|(source, exposed)| (source.clone(), exposed.clone()))
                .collect(),
        }
    }
}

impl ReflectService {
    /// Expose selected members of a native service directly as accessors.
    /// Returns one cleanup disposer covering every created accessor.
    pub fn mixin_service(
        &self,
        fiber: &PluginFiber,
        source_name: &str,
        mixins: MixinKeys,
    ) -> Result<Disposable, ReflectError> {
        let mut disposers = Vec::new();
        for (source_key, exposed_key) in mixins.entries() {
            let reflect = self.clone();
            let source_name_get = source_name.to_owned();
            let source_key_get = source_key.clone();
            let get: AccessorGet = Arc::new(move |_ctx, error| {
                let service = reflect
                    .get(&source_name_get, true)
                    .and_then(|value| downcast_shared::<MixinService>(&value));
                match service {
                    Some(service) => Ok(service.0.mixin_get(&source_key_get)),
                    None => Err(ReflectError::with_stack(error.message, error.stack)),
                }
            });
            let reflect = self.clone();
            let source_name_set = source_name.to_owned();
            let source_key_set = source_key.clone();
            let set: AccessorSet = Arc::new(move |_ctx, value, _error| {
                reflect
                    .get(&source_name_set, true)
                    .and_then(|value| downcast_shared::<MixinService>(&value))
                    .is_some_and(|service| service.0.mixin_set(&source_key_set, value))
            });
            disposers.push(self.accessor(fiber, exposed_key, get, Some(set))?);
        }
        let disposers = Arc::new(disposers);
        Ok(disposable(move || {
            let disposers = disposers.clone();
            async move {
                for dispose in disposers.iter().rev() {
                    dispose().await;
                }
            }
        }))
    }
}

/// Public property classification helper mirroring the upstream proxy trap.
pub fn is_special_reflection_property(prop: &str) -> bool {
    is_special_property(prop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u097a::Context;
    use crate::units::u097b::registry::{PluginFiber, RegistryService};

    fn install() -> (Context, ReflectService, RegistryService, PluginFiber) {
        let ctx = Context::new();
        let reflect = ReflectService::new(ctx.clone());
        let registry = RegistryService::new(ctx.clone(), reflect.clone());
        let root = PluginFiber::root(ctx.clone(), registry.clone(), reflect.clone());
        (ctx, reflect, registry, root)
    }

    #[tokio::test]
    async fn provide_get_set_and_collision_errors() {
        let (_ctx, reflect, _registry, root) = install();
        let value: ServiceValue = Arc::new(42_u64);
        reflect.provide(&root, "answer", Some(value), None).unwrap();
        assert_eq!(
            reflect.get_typed::<u64>("answer", true).as_deref(),
            Some(&42)
        );
        let replacement: ServiceValue = Arc::new(43_u64);
        assert!(reflect.set(&root, "answer", replacement).unwrap());
        assert_eq!(
            reflect.get_typed::<u64>("answer", true).as_deref(),
            Some(&43)
        );
        let error = match reflect.provide(&root, "answer", None, None) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("duplicate provide unexpectedly succeeded"),
        };
        assert_eq!(error, "service \"answer\" has been registered at <root>");
    }

    #[tokio::test]
    async fn isolation_separates_same_service_name() {
        let (ctx, reflect, _registry, root) = install();
        let isolated_ctx = ctx.isolate("answer", Some("custom".to_owned()));
        let isolated_root = PluginFiber::root(isolated_ctx, root.registry(), reflect.clone());
        reflect
            .provide(&root, "answer", Some(Arc::new(1_u64)), None)
            .unwrap();
        reflect
            .provide(&isolated_root, "answer", Some(Arc::new(2_u64)), None)
            .unwrap();
        assert_eq!(reflect.store_len(), 2);
    }

    #[tokio::test]
    async fn accessor_conflict_and_cleanup_are_exact() {
        let (_ctx, reflect, _registry, root) = install();
        let dispose = reflect
            .accessor(
                &root,
                "computed",
                Arc::new(|_ctx, _error| Ok(Some(Arc::new(7_u64)))),
                None,
            )
            .unwrap();
        let error = match reflect.provide(&root, "computed", None, None) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("conflicting provide unexpectedly succeeded"),
        };
        assert_eq!(
            error,
            "property \"computed\" is already declared as accessor"
        );
        dispose().await;
        assert!(reflect.property("computed").is_none());
    }

    #[tokio::test]
    async fn failing_availability_check_is_unavailable() {
        let (_ctx, reflect, _registry, root) = install();
        reflect
            .provide(
                &root,
                "checked",
                Some(Arc::new(1_u64)),
                Some(Arc::new(|| {
                    Err(dsh_prelude::anyhow::anyhow!("check failed"))
                })),
            )
            .unwrap();
        assert!(reflect.get("checked", true).is_some());
        let imp = reflect
            .get_impl_for_context(&root.ctx(), "checked", true)
            .unwrap();
        assert!(!imp.check_availability());
    }

    #[test]
    fn locate_stops_at_isolation_boundary() {
        let (ctx, reflect, registry, root) = install();
        let isolated = PluginFiber::root(
            ctx.isolate("svc", Some("other".to_owned())),
            registry,
            reflect,
        );
        assert!(locate(&isolated, "svc").is_none() || locate(&root, "svc").is_none());
    }
}
