//! Rust port of the `vendor/cordis` lifecycle, event, context, and logger half
//! owned by unit `u097a`.
//!
//! `reflect`, `registry`, `service`, and the low-level JS object utilities are
//! owned by `u097b`; this unit deliberately exposes narrow traits and state
//! hooks for those instead of duplicating them.

use dsh_prelude::futures::FutureExt;
use dsh_prelude::{
    anyhow, async_trait,
    futures::future::join_all,
    serde_json::{Value, json},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fmt,
    future::Future,
    panic::AssertUnwindSafe,
    pin::Pin,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type Disposable = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

pub fn disposable<F, Fut>(f: F) -> Disposable
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

/// Error with a stable machine-readable Cordis code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisError {
    pub code: Cow<'static, str>,
    pub message: Cow<'static, str>,
}

impl CordisError {
    pub fn inactive_effect() -> Self {
        Self {
            code: "INACTIVE_EFFECT".into(),
            message: "cannot create effect on inactive context".into(),
        }
    }
}

impl fmt::Display for CordisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CordisError {}

/// One standard-schema issue used by config validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub message: String,
    pub path: Vec<String>,
}

/// Error raised when plugin configuration fails standard-schema validation.
#[derive(Debug, Clone)]
pub struct ValidationError {
    pub issues: Vec<ValidationIssue>,
}

impl ValidationError {
    pub fn normalize_path(path: &[String]) -> Vec<String> {
        path.to_vec()
    }

    pub fn format_path(path: &[String]) -> String {
        path.join(".")
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "invalid config:")?;
        for (index, issue) in self.issues.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            if issue.path.is_empty() {
                write!(f, "  - {}", issue.message)?;
            } else {
                write!(
                    f,
                    "  - {} (at {})",
                    issue.message,
                    Self::format_path(&issue.path)
                )?;
            }
        }
        Ok(())
    }
}
impl std::error::Error for ValidationError {}

/// Accepted result of a native effect body.
pub enum EffectOutput {
    None,
    One(Disposable),
    Many(Vec<Disposable>),
}

impl EffectOutput {
    fn into_vec(self) -> Vec<Disposable> {
        match self {
            Self::None => Vec::new(),
            Self::One(dispose) => vec![dispose],
            Self::Many(list) => list,
        }
    }
}

/// Tree node used to expose nested effect labels for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectMeta {
    pub label: String,
    pub children: Vec<EffectMeta>,
}

#[derive(Default)]
struct EffectState {
    disposers: Vec<Disposable>,
    meta: Vec<EffectMeta>,
    active: bool,
}

/// Reverse-order asynchronous effect collection. Individual disposer failures
/// are contained and returned after every cleanup has been attempted.
pub struct EffectBag {
    state: Arc<Mutex<EffectState>>,
}

impl Clone for EffectBag {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
        }
    }
}

impl Default for EffectBag {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(EffectState {
                disposers: Vec::new(),
                meta: Vec::new(),
                active: true,
            })),
        }
    }
}

impl EffectBag {
    pub fn push(&self, dispose: Disposable, label: impl Into<String>) -> Result<(), CordisError> {
        let mut state = self.state.lock().expect("effects poisoned");
        if !state.active {
            return Err(CordisError::inactive_effect());
        }
        state.disposers.push(dispose);
        state.meta.push(EffectMeta {
            label: label.into(),
            children: Vec::new(),
        });
        Ok(())
    }

    pub fn effects(&self) -> Vec<EffectMeta> {
        self.state.lock().expect("effects poisoned").meta.clone()
    }

    pub async fn dispose(&self) -> Result<(), Vec<anyhow::Error>> {
        let disposers = {
            let mut state = self.state.lock().expect("effects poisoned");
            // Emptying the list is not deactivation. Fibers can unload and
            // later reload using the same list; disposed fibers are rejected
            // by `Fiber::assert_active()` before they reach this collection.
            std::mem::take(&mut state.disposers)
        };
        let mut errors = Vec::new();
        for dispose in disposers.into_iter().rev() {
            let result = AssertUnwindSafe(dispose()).catch_unwind().await;
            match result {
                Err(_) => errors.push(anyhow::anyhow!("plugin effect panicked during disposal")),
                Ok(()) => {}
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Lifecycle state for one plugin fiber.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FiberState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposed,
    Unloading,
}

/// Narrow contract supplied by the registry/service unit (`u097b`). It is a
/// facade, not a registry implementation: the runtime knows how to validate and
/// apply one plugin callback while this unit owns lifecycle and cleanup semantics.
#[async_trait]
pub trait PluginRuntime: Send + Sync {
    fn name(&self) -> &str;
    async fn validate_config(&self, config: Value) -> Result<Value, ValidationError>;
    async fn apply(&self, ctx: &Context, config: Value) -> anyhow::Result<EffectOutput>;
}

struct FiberInner {
    uid: Option<u64>,
    state: FiberState,
    config: Value,
    effective_config: Option<Value>,
    error: Option<anyhow::Error>,
    effects: EffectBag,
    revision: u64,
    config_revision: u64,
}

/// Runtime instance of one plugin application.
pub struct Fiber {
    inner: Arc<Mutex<FiberInner>>,
    lifecycle: Arc<dsh_prelude::tokio::sync::Mutex<()>>,
}

impl Clone for Fiber {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            lifecycle: self.lifecycle.clone(),
        }
    }
}

impl Fiber {
    pub fn root() -> Self {
        Self::new_raw(Some(0), Value::Null, FiberState::Active)
    }

    pub fn new(config: Value) -> Self {
        Self::new_raw(None, config, FiberState::Pending)
    }

    fn new_raw(uid: Option<u64>, config: Value, state: FiberState) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FiberInner {
                uid,
                state,
                config,
                effective_config: None,
                error: None,
                effects: EffectBag::default(),
                revision: 0,
                config_revision: 0,
            })),
            lifecycle: Arc::new(dsh_prelude::tokio::sync::Mutex::new(())),
        }
    }

    pub fn uid(&self) -> Option<u64> {
        self.inner.lock().expect("fiber poisoned").uid
    }
    pub fn state(&self) -> FiberState {
        self.inner.lock().expect("fiber poisoned").state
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
    pub fn effects(&self) -> Vec<EffectMeta> {
        self.inner.lock().expect("fiber poisoned").effects.effects()
    }

    pub fn set_raw_config(&self, config: Value) {
        let mut inner = self.inner.lock().expect("fiber poisoned");
        inner.config = config;
        inner.config_revision += 1;
    }

    pub fn assert_active(&self) -> Result<(), CordisError> {
        let inner = self.inner.lock().expect("fiber poisoned");
        if inner.uid.is_some() && inner.state != FiberState::Unloading {
            Ok(())
        } else {
            Err(CordisError::inactive_effect())
        }
    }

    /// Register cleanup immediately, before fallible or async plugin work follows.
    pub fn effect(&self, dispose: Disposable, label: impl Into<String>) -> Result<(), CordisError> {
        self.assert_active()?;
        self.inner
            .lock()
            .expect("fiber poisoned")
            .effects
            .push(dispose, label)
    }

    /// Execute a synchronous effect body and register every yielded disposer as
    /// one individually removable effect. The returned disposer is single-shot:
    /// calling it repeatedly joins the same logical cleanup rather than running
    /// user teardown twice.
    pub fn effect_output(
        &self,
        execute: impl FnOnce() -> EffectOutput,
        label: impl Into<String>,
    ) -> Result<Disposable, CordisError> {
        self.assert_active()?;
        let disposers = Arc::new(Mutex::new((execute().into_vec(), false)));
        let cleanup = {
            let disposers = disposers.clone();
            disposable(move || {
                let disposers = disposers.clone();
                async move {
                    let items = {
                        let mut guard = disposers.lock().expect("effect poisoned");
                        if guard.1 {
                            return;
                        }
                        guard.1 = true;
                        std::mem::take(&mut guard.0)
                    };
                    for dispose in items.into_iter().rev() {
                        dispose().await;
                    }
                }
            })
        };
        self.effect(cleanup.clone(), label)?;
        Ok(cleanup)
    }

    fn transition(&self, state: FiberState) -> Option<(FiberState, FiberState)> {
        let mut inner = self.inner.lock().expect("fiber poisoned");
        let old = inner.state;
        if old == state {
            return None;
        }
        inner.state = state;
        Some((old, state))
    }

    /// Load a plugin runtime, validating config before user code and retaining
    /// partial effects for rollback on failure.
    async fn load_inner(
        &self,
        ctx: &Context,
        runtime: Arc<dyn PluginRuntime>,
    ) -> anyhow::Result<()> {
        self.assert_active()?;
        let old = self.transition(FiberState::Loading);
        if let Some((old, new)) = old {
            ctx.emit("internal/status", vec![json!({"fiber": self.uid(), "old": format!("{old:?}"), "state": format!("{new:?}")})]);
        }
        let raw = self.raw_config();
        let validated = match runtime.validate_config(raw).await {
            Ok(value) => value,
            Err(error) => {
                let error = anyhow::anyhow!(error.to_string());
                let mut inner = self.inner.lock().expect("fiber poisoned");
                inner.error = Some(anyhow::anyhow!(error.to_string()));
                inner.state = FiberState::Failed;
                return Err(error);
            }
        };
        match runtime.apply(ctx, validated.clone()).await {
            Ok(output) => {
                let mut inner = self.inner.lock().expect("fiber poisoned");
                for (index, dispose) in output.into_vec().into_iter().enumerate() {
                    let _ = inner.effects.push(
                        dispose,
                        format!("{} startup effect {}", runtime.name(), index),
                    );
                }
                inner.effective_config = Some(validated);
                inner.state = FiberState::Active;
                drop(inner);
                ctx.emit(
                    "internal/status",
                    vec![json!({"fiber": self.uid(), "state": "Active"})],
                );
                Ok(())
            }
            Err(error) => {
                let effects = self.inner.lock().expect("fiber poisoned").effects.clone();
                let _ = effects.dispose().await;
                let mut inner = self.inner.lock().expect("fiber poisoned");
                inner.error = Some(anyhow::anyhow!(error.to_string()));
                inner.state = FiberState::Failed;
                Err(error)
            }
        }
    }

    /// Serialized plugin load transition. Concurrent restart/update/dispose calls
    /// join behind the same lifecycle mutex, matching upstream fiber inertia.
    pub async fn load(&self, ctx: &Context, runtime: Arc<dyn PluginRuntime>) -> anyhow::Result<()> {
        let _inertia = self.lifecycle.lock().await;
        self.load_inner(ctx, runtime).await
    }

    async fn unload_inner(&self) {
        let old = self.transition(FiberState::Unloading);
        if let Some((old, new)) = old {
            // state transition observers are emitted by callers that own a Context
            let _ = (old, new);
        }
        let effects = self.inner.lock().expect("fiber poisoned").effects.clone();
        let _ = effects.dispose().await;
        self.transition(FiberState::Pending);
    }

    async fn dispose_inner(&self) {
        self.transition(FiberState::Unloading);
        let effects = self.inner.lock().expect("fiber poisoned").effects.clone();
        let _ = effects.dispose().await;
        let mut inner = self.inner.lock().expect("fiber poisoned");
        inner.uid = None;
        inner.state = FiberState::Disposed;
    }

    /// Dispose this fiber permanently and settle once cleanup finishes.
    pub async fn dispose(&self) {
        let _inertia = self.lifecycle.lock().await;
        self.dispose_inner().await;
    }

    /// Dispose and immediately reload with current config.
    pub async fn restart(
        &self,
        ctx: &Context,
        runtime: Arc<dyn PluginRuntime>,
    ) -> anyhow::Result<()> {
        self.assert_active()?;
        let _inertia = self.lifecycle.lock().await;
        self.inner.lock().expect("fiber poisoned").revision += 1;
        self.unload_inner().await;
        self.load_inner(ctx, runtime).await
    }

    /// Resolve a candidate, retain raw config, and restart when loaded. Listeners
    /// can implement update vetoing in the registry layer using `internal/update`.
    pub async fn update(
        &self,
        ctx: &Context,
        runtime: Arc<dyn PluginRuntime>,
        config: Value,
        no_save: bool,
    ) -> anyhow::Result<()> {
        self.assert_active()?;
        if !no_save {
            ctx.emit(
                "internal/commit",
                vec![json!({"fiber": self.uid()}), config.clone()],
            );
        }
        self.set_raw_config(config);
        self.inner.lock().expect("fiber poisoned").error = None;
        self.restart(ctx, runtime).await
    }
}

#[derive(Clone, Default)]
struct SharedServices {
    values: Arc<RwLock<HashMap<String, Arc<dyn std::any::Any + Send + Sync>>>>,
}

/// Root and child dependency containers for Cordis plugins. Rust cannot proxy
/// arbitrary properties, so scoped metadata and typed service access are explicit.
#[derive(Clone)]
pub struct Context {
    root: Arc<ContextRoot>,
    isolate: Arc<BTreeMap<String, String>>,
    intercept: Arc<BTreeMap<String, Value>>,
    pub base_url: Option<String>,
    event_filter: Option<EventFilter>,
    fiber: Fiber,
}

/// Native equivalent of the Cordis `bin.js` bootstrap. Module loading itself is
/// owned by the loader unit, so this facade accepts the narrow activation step
/// rather than duplicating loader behavior here.
pub async fn run_bin_with_loader<F, Fut>(activate: F) -> anyhow::Result<Context>
where
    F: FnOnce(Context) -> Fut,
    Fut: Future<Output = anyhow::Result<()>>,
{
    let mut ctx = Context::new();
    let cwd = std::env::current_dir()?;
    let mut encoded = String::new();
    for byte in cwd.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    ctx.base_url = Some(format!("file://{encoded}/"));
    activate(ctx.clone()).await?;
    Ok(ctx)
}

pub struct ContextRoot {
    services: SharedServices,
    events: EventsService,
    logger: LoggerService,
}

impl Context {
    /// Create the root context and install built-in event/logger services.
    pub fn new() -> Self {
        let events = EventsService::new();
        let logger = LoggerService::new();
        let root = Arc::new(ContextRoot {
            services: SharedServices::default(),
            events,
            logger,
        });
        Self {
            root,
            isolate: Arc::new(BTreeMap::new()),
            intercept: Arc::new(BTreeMap::new()),
            base_url: None,
            event_filter: None,
            fiber: Fiber::root(),
        }
    }

    /// Create a child context with scoped metadata without mutating the parent.
    pub fn extend(&self, base_url: Option<String>, fiber: Option<Fiber>) -> Self {
        Self {
            root: self.root.clone(),
            isolate: self.isolate.clone(),
            intercept: self.intercept.clone(),
            base_url: base_url.or_else(|| self.base_url.clone()),
            event_filter: self.event_filter.clone(),
            fiber: fiber.unwrap_or_else(|| self.fiber.clone()),
        }
    }

    /// Create an independent service scope for `name`; identical labels join scopes.
    pub fn isolate(&self, name: impl Into<String>, label: Option<String>) -> Self {
        let name = name.into();
        let mut map = (*self.isolate).clone();
        map.insert(
            name.clone(),
            label.unwrap_or_else(|| {
                format!("{}#{}", name, NEXT_HOOK.fetch_add(1, Ordering::Relaxed))
            }),
        );
        let mut child = self.clone();
        child.isolate = Arc::new(map);
        child
    }

    /// Add service-specific intercept metadata below this context.
    pub fn intercept(&self, name: impl Into<String>, config: Value) -> Self {
        let mut map = (*self.intercept).clone();
        map.insert(name.into(), config);
        let mut child = self.clone();
        child.intercept = Arc::new(map);
        child
    }

    /// Restrict non-global event delivery below this context.
    pub fn with_event_filter(&self, filter: EventFilter) -> Self {
        let mut child = self.clone();
        child.event_filter = Some(filter);
        child
    }

    pub fn fiber(&self) -> Fiber {
        self.fiber.clone()
    }
    pub fn events(&self) -> EventsService {
        self.root.events.clone()
    }
    pub fn logger_service(&self) -> LoggerService {
        self.root.logger.clone()
    }
    pub fn logger(&self, name: impl Into<String>) -> LoggerFacade {
        self.root.logger.create(name.into(), None)
    }
    pub fn isolate_map(&self) -> Arc<BTreeMap<String, String>> {
        self.isolate.clone()
    }
    pub fn intercept_map(&self) -> Arc<BTreeMap<String, Value>> {
        self.intercept.clone()
    }

    pub fn provide<T: std::any::Any + Send + Sync>(
        &self,
        name: impl Into<String>,
        value: Arc<T>,
    ) -> Result<(), CordisError> {
        self.fiber().assert_active()?;
        let name = name.into();
        let values = self.root.services.values.clone();
        {
            let mut guard = values.write().expect("services poisoned");
            if guard.contains_key(&name) {
                return Err(CordisError {
                    code: "SERVICE_OCCUPIED".into(),
                    message: format!("service {name} already has a provider").into(),
                });
            }
            guard.insert(name.clone(), value);
        }
        let cleanup_name = name.clone();
        self.fiber().effect(
            disposable(move || {
                let values = values.clone();
                let cleanup_name = cleanup_name.clone();
                async move {
                    values
                        .write()
                        .expect("services poisoned")
                        .remove(&cleanup_name);
                }
            }),
            format!("ctx.provide({name:?})"),
        )
    }

    pub fn get<T: std::any::Any + Send + Sync>(&self, name: &str) -> Option<Arc<T>> {
        self.root
            .services
            .values
            .read()
            .expect("services poisoned")
            .get(name)?
            .clone()
            .downcast()
            .ok()
    }

    pub fn has(&self, name: &str) -> bool {
        self.root
            .services
            .values
            .read()
            .expect("services poisoned")
            .contains_key(name)
    }

    pub fn service_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .root
            .services
            .values
            .read()
            .expect("services poisoned")
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    }

    pub fn effect(&self, dispose: Disposable, label: impl Into<String>) -> Result<(), CordisError> {
        self.fiber().effect(dispose, label)
    }

    pub fn on(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
    ) -> Result<EventRegistration, CordisError> {
        self.fiber().assert_active()?;
        let registration =
            self.events()
                .on_with_context(name, listener, options, Some(self.clone()))?;
        // Registrations are effects: listener ownership follows the current fiber
        // even if the caller drops the returned handle.
        let cleanup = EventRegistration {
            hooks: registration.hooks.clone(),
            name: registration.name.clone(),
            id: registration.id,
            active: registration.active.clone(),
        };
        self.fiber().effect(
            disposable(move || {
                let cleanup = cleanup.clone();
                async move {
                    cleanup.dispose();
                }
            }),
            format!("ctx.on(\"{name}\")"),
        )?;
        Ok(registration)
    }

    /// Register a self-disposing listener owned by this fiber.
    pub fn once(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
    ) -> Result<EventRegistration, CordisError> {
        self.fiber().assert_active()?;
        let registration =
            self.events()
                .once_with_context(name, listener, options, Some(self.clone()))?;
        let cleanup = registration.clone();
        self.fiber().effect(
            disposable(move || {
                let cleanup = cleanup.clone();
                async move {
                    cleanup.dispose();
                }
            }),
            format!("ctx.once(\"{name}\")"),
        )?;
        Ok(registration)
    }

    pub fn emit(&self, name: &str, args: Vec<Value>) {
        self.events()
            .emit_filtered(name, args, self.event_filter.as_ref())
    }

    pub async fn parallel(
        &self,
        name: &str,
        args: Vec<Value>,
    ) -> Result<(), AggregateListenerError> {
        self.events()
            .parallel_filtered(name, args, self.event_filter.as_ref())
            .await
    }

    pub async fn serial(&self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.events()
            .serial_filtered(name, args, self.event_filter.as_ref())
            .await
    }

    pub async fn bail(&self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.events()
            .bail_filtered(name, args, self.event_filter.as_ref())
            .await
    }

    pub async fn waterfall(
        &self,
        name: &str,
        args: Vec<Value>,
        terminal: WaterfallTerminal,
    ) -> Value {
        self.events()
            .waterfall_filtered(name, args, terminal, self.event_filter.as_ref())
            .await
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

/// Return whether an event result should stop bail-style dispatch.
pub fn is_bailed(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

/// Event dispatch strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchMode {
    Emit,
    Parallel,
    Serial,
    Bail,
    Waterfall,
}

/// Options accepted by event registration.
#[derive(Debug, Clone, Copy, Default)]
pub struct EventOptions {
    pub prepend: bool,
    pub global: bool,
}

/// Continuation passed to waterfall listeners. Dropping it vetoes the rest of the chain.
pub struct Next {
    listeners: Vec<Hook>,
    args: Vec<Value>,
    index: usize,
    terminal: WaterfallTerminal,
    called: Arc<AtomicBool>,
}

pub type WaterfallTerminal = Arc<dyn Fn(Vec<Value>) -> BoxFuture<'static, Value> + Send + Sync>;

impl Next {
    pub fn run(self) -> BoxFuture<'static, Value> {
        Box::pin(async move {
            if self.called.swap(true, Ordering::SeqCst) {
                return json!("next() called multiple times");
            }
            dispatch_waterfall(self.listeners, self.args, self.index, self.terminal).await
        })
    }
}

/// Invocation passed to a listener. `next` is only present in waterfall dispatch.
pub struct Invocation {
    pub args: Vec<Value>,
    pub next: Option<Next>,
}

pub type EventListener = Arc<dyn Fn(Invocation) -> BoxFuture<'static, Value> + Send + Sync>;
/// Context containment predicate used by filtered event dispatch.
pub type EventFilter = Arc<dyn Fn(&Context) -> bool + Send + Sync>;

#[derive(Clone)]
struct Hook {
    listener: EventListener,
    global: bool,
    owner: Option<Context>,
    id: u64,
}

static NEXT_HOOK: AtomicU64 = AtomicU64::new(0);

type HookStore = Arc<RwLock<HashMap<String, Vec<Hook>>>>;

/// Disposer returned by event registration; `true` means it was still registered.
#[derive(Clone)]
pub struct EventRegistration {
    hooks: HookStore,
    name: String,
    id: u64,
    active: Arc<AtomicBool>,
}

impl EventRegistration {
    pub fn dispose(&self) -> bool {
        if !self.active.swap(false, Ordering::SeqCst) {
            return false;
        }
        let mut hooks = self.hooks.write().expect("hooks poisoned");
        if let Some(list) = hooks.get_mut(&self.name) {
            let before = list.len();
            list.retain(|hook| hook.id != self.id);
            let changed = before != list.len();
            let empty = list.is_empty();
            if empty {
                hooks.remove(&self.name);
            }
            return changed;
        }
        false
    }
}

/// Event bus supporting concurrent, synchronous-style, serial, bail, and waterfall dispatch.
#[derive(Clone)]
pub struct EventsService {
    hooks: HookStore,
}

impl Default for EventsService {
    fn default() -> Self {
        Self::new()
    }
}

impl EventsService {
    pub fn new() -> Self {
        Self {
            hooks: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn snapshot(&self, name: &str) -> Vec<Hook> {
        self.hooks
            .read()
            .expect("hooks poisoned")
            .get(name)
            .cloned()
            .unwrap_or_default()
    }

    fn snapshot_filtered(&self, name: &str, filter: Option<&EventFilter>) -> Vec<Hook> {
        self.snapshot(name)
            .into_iter()
            .filter(|hook| {
                hook.global
                    || filter
                        .is_none_or(|filter| hook.owner.as_ref().is_none_or(|owner| filter(owner)))
            })
            .collect()
    }

    /// Enumerate matching callbacks for diagnostics and containment tests.
    pub fn dispatch_len(&self, name: &str, filter: Option<&EventFilter>) -> usize {
        self.snapshot_filtered(name, filter).len()
    }

    /// Register an event listener. Callers normally tie the returned registration
    /// into their fiber with `ctx.effect`.
    pub fn on(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
    ) -> Result<EventRegistration, CordisError> {
        self.on_with_context(name, listener, options, None)
    }

    /// Register a listener whose owner participates in context containment checks.
    pub fn on_with_context(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
        owner: Option<Context>,
    ) -> Result<EventRegistration, CordisError> {
        let id = NEXT_HOOK.fetch_add(1, Ordering::Relaxed);
        let hook = Hook {
            listener,
            global: options.global,
            owner,
            id,
        };
        let mut hooks = self.hooks.write().expect("hooks poisoned");
        let list = hooks.entry(name.to_owned()).or_default();
        if options.prepend {
            list.insert(0, hook);
        } else {
            list.push(hook);
        }
        drop(hooks);
        Ok(EventRegistration {
            hooks: self.hooks.clone(),
            name: name.to_owned(),
            id,
            active: Arc::new(AtomicBool::new(true)),
        })
    }

    /// Register a listener that disposes itself after its first call.
    pub fn once(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
    ) -> Result<EventRegistration, CordisError> {
        self.once_with_context(name, listener, options, None)
    }

    /// Self-disposing registration with owner metadata for containment filtering.
    pub fn once_with_context(
        &self,
        name: &str,
        listener: EventListener,
        options: EventOptions,
        owner: Option<Context>,
    ) -> Result<EventRegistration, CordisError> {
        let registration = Arc::new(Mutex::new(None::<EventRegistration>));
        let registration2 = registration.clone();
        let wrapped: EventListener = Arc::new(move |invocation| {
            let listener = listener.clone();
            let registration = registration2.clone();
            Box::pin(async move {
                if let Some(registration) = registration.lock().expect("once poisoned").as_ref() {
                    registration.dispose();
                }
                listener(invocation).await
            })
        });
        let result = self.on_with_context(name, wrapped, options, owner)?;
        *registration.lock().expect("once poisoned") = Some(EventRegistration {
            hooks: result.hooks.clone(),
            name: result.name.clone(),
            id: result.id,
            active: result.active.clone(),
        });
        Ok(result)
    }

    async fn invoke(hook: Hook, args: Vec<Value>) -> Result<Value, anyhow::Error> {
        let result = AssertUnwindSafe((hook.listener)(Invocation { args, next: None }))
            .catch_unwind()
            .await;
        match result {
            Ok(future) => Ok(future),
            Err(_) => Err(anyhow::anyhow!("event listener panicked")),
        }
    }

    /// Fire-and-forget dispatch. Listener failures are detached exactly like an
    /// unawaited emit; use `parallel` when errors must be observed.
    pub fn emit(&self, name: &str, args: Vec<Value>) {
        self.emit_filtered(name, args, None)
    }

    /// Fire-and-forget dispatch with context containment.
    pub fn emit_filtered(&self, name: &str, args: Vec<Value>, filter: Option<&EventFilter>) {
        for hook in self.snapshot_filtered(name, filter) {
            let args = args.clone();
            dsh_prelude::tokio::spawn(async move {
                let _ = Self::invoke(hook, args).await;
            });
        }
    }

    /// Run listeners concurrently and wait for all of them.
    pub async fn parallel(
        &self,
        name: &str,
        args: Vec<Value>,
    ) -> Result<(), AggregateListenerError> {
        self.parallel_filtered(name, args, None).await
    }

    /// Concurrent dispatch with context containment.
    pub async fn parallel_filtered(
        &self,
        name: &str,
        args: Vec<Value>,
        filter: Option<&EventFilter>,
    ) -> Result<(), AggregateListenerError> {
        let futures = self
            .snapshot_filtered(name, filter)
            .into_iter()
            .map(|hook| Self::invoke(hook, args.clone()));
        let results = join_all(futures).await;
        let errors: Vec<_> = results
            .into_iter()
            .filter_map(Result::err)
            .map(|e| e.to_string())
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(AggregateListenerError {
                event: name.into(),
                errors,
            })
        }
    }

    /// Await listeners in order until one returns a bail value.
    pub async fn serial(&self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.serial_filtered(name, args, None).await
    }

    /// Serial dispatch with context containment.
    pub async fn serial_filtered(
        &self,
        name: &str,
        args: Vec<Value>,
        filter: Option<&EventFilter>,
    ) -> Option<Value> {
        for hook in self.snapshot_filtered(name, filter) {
            if let Ok(value) = Self::invoke(hook, args.clone()).await
                && is_bailed(&value)
            {
                return Some(value);
            }
        }
        None
    }

    /// Run listeners in order until one returns a bail value.
    pub async fn bail(&self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.serial(name, args).await
    }

    /// Bail dispatch with context containment. Rust listeners are async, so this
    /// shares the serial implementation rather than pretending to be synchronous.
    pub async fn bail_filtered(
        &self,
        name: &str,
        args: Vec<Value>,
        filter: Option<&EventFilter>,
    ) -> Option<Value> {
        self.serial_filtered(name, args, filter).await
    }

    /// Compose listeners around the final `next` callback.
    pub async fn waterfall(
        &self,
        name: &str,
        args: Vec<Value>,
        terminal: WaterfallTerminal,
    ) -> Value {
        self.waterfall_filtered(name, args, terminal, None).await
    }

    /// Waterfall dispatch with context containment.
    pub async fn waterfall_filtered(
        &self,
        name: &str,
        args: Vec<Value>,
        terminal: WaterfallTerminal,
        filter: Option<&EventFilter>,
    ) -> Value {
        dispatch_waterfall(self.snapshot_filtered(name, filter), args, 0, terminal).await
    }

    /// Enumerate bound callbacks for diagnostics and containment.
    pub fn listener_count(&self, name: &str) -> usize {
        self.snapshot(name).len()
    }
}

fn dispatch_waterfall(
    listeners: Vec<Hook>,
    args: Vec<Value>,
    index: usize,
    terminal: WaterfallTerminal,
) -> BoxFuture<'static, Value> {
    Box::pin(async move {
        if index >= listeners.len() {
            return terminal(args).await;
        }
        let hook = listeners[index].clone();
        let next = Next {
            listeners: listeners.clone(),
            args: args.clone(),
            index: index + 1,
            terminal,
            called: Arc::new(AtomicBool::new(false)),
        };
        (hook.listener)(Invocation {
            args,
            next: Some(next),
        })
        .await
    })
}

/// Aggregate listener failure matching JS AggregateError's externally visible message.
#[derive(Debug)]
pub struct AggregateListenerError {
    pub event: String,
    pub errors: Vec<String>,
}

impl fmt::Display for AggregateListenerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "one or more listeners of event \"{}\" failed",
            self.event
        )
    }
}
impl std::error::Error for AggregateListenerError {}

/// Logger method name and severity category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoggerType {
    Error,
    Info,
    Warn,
    Debug,
}

impl LoggerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Debug => "debug",
        }
    }
    pub fn level(&self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Warn => 1,
            Self::Info => 2,
            Self::Debug => 3,
        }
    }
}

/// Structured log record delivered to exporters.
#[derive(Debug, Clone)]
pub struct Message {
    pub sn: u64,
    pub ts: i64,
    pub name: String,
    pub kind: LoggerType,
    pub level: u8,
    pub args: Vec<Value>,
    pub fiber: Option<u64>,
}

/// Sink that receives structured log messages.
pub trait Exporter: Send + Sync {
    fn colors(&self) -> Option<u8> {
        None
    }
    fn max_length(&self) -> usize {
        10240
    }
    fn level_for(&self, _name: &str) -> Option<u8> {
        None
    }
    fn export(&self, message: &Message);
    fn format_value(&self, value: &Value, _object: bool) -> Option<String> {
        let _ = value;
        None
    }
}

/// Built-in placeholder formatting.
pub struct LoggerFormat;

impl LoggerFormat {
    pub fn color(
        colors: Option<u8>,
        code: u8,
        value: impl fmt::Display,
        decoration: &str,
    ) -> String {
        let Some(colors) = colors.filter(|colors| *colors > 0) else {
            return value.to_string();
        };
        let color = if code < 8 {
            format!("3{code}")
        } else {
            format!("38;5;{code}")
        };
        let decoration = if colors >= 2 { decoration } else { "" };
        format!("\x1b[{color}{decoration}m{value}\x1b[0m")
    }

    pub fn code(name: &str, colors: Option<u8>) -> u8 {
        let mut hash: i32 = 0;
        for byte in name.bytes() {
            hash = ((hash << 3) - hash)
                .wrapping_add(byte as i32)
                .wrapping_add(13);
        }
        let palette: &[u8] = match colors.unwrap_or(0) {
            0 => &[],
            1 => &[6, 2, 3, 4, 5, 1],
            _ => &C256,
        };
        if palette.is_empty() {
            0
        } else {
            palette[(hash.unsigned_abs() as usize) % palette.len()]
        }
    }

    /// Format printf-style `%s %d %i %f %o %O %c %C %%` arguments with upstream truncation.
    pub fn format(exporter: &dyn Exporter, message: &Message) -> String {
        let mut args = message.args.clone();
        if args
            .first()
            .is_some_and(|v| v.is_object() && v.get("stack").is_some())
        {
            let stack = args[0]
                .get("stack")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            args[0] = Value::String(stack);
            args.insert(0, Value::String("%s".into()));
        } else if !args.first().is_some_and(Value::is_string) {
            args.insert(0, Value::String("%o".into()));
        }
        let format = if args.is_empty() {
            String::new()
        } else {
            args.remove(0).as_str().unwrap_or("%o").to_owned()
        };
        let mut rest = args.into_iter();
        let mut output = String::new();
        let mut chars = format.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                output.push(ch);
                continue;
            }
            let Some(kind) = chars.next() else {
                output.push('%');
                break;
            };
            if kind == '%' {
                output.push('%');
                continue;
            }
            let value = rest.next().unwrap_or(Value::Null);
            let formatted = exporter
                .format_value(&value, matches!(kind, 'o' | 'O'))
                .unwrap_or_else(|| match kind {
                    's' => value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string()),
                    'd' | 'i' => value.as_f64().unwrap_or(0.0).trunc().to_string(),
                    'f' => value.as_f64().unwrap_or(0.0).to_string(),
                    'o' | 'O' => {
                        dsh_prelude::serde_json::to_string(&value).unwrap_or_else(|_| "null".into())
                    }
                    'c' => String::new(),
                    'C' => Self::color(
                        exporter.colors(),
                        Self::code(&message.name, exporter.colors()),
                        value.as_str().unwrap_or(&value.to_string()),
                        "",
                    ),
                    _ => {
                        output.push('%');
                        kind.to_string()
                    }
                });
            output.push_str(&formatted);
        }
        for value in rest {
            let text = if value.is_object() || value.is_array() {
                exporter.format_value(&value, true).unwrap_or_else(|| {
                    dsh_prelude::serde_json::to_string(&value).unwrap_or_else(|_| "null".into())
                })
            } else {
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string())
            };
            output.push(' ');
            output.push_str(&text);
        }
        let max = exporter.max_length();
        output
            .lines()
            .map(|line| {
                if line.len() > max {
                    format!("{}...", &line[..max])
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub const C16: [u8; 6] = [6, 2, 3, 4, 5, 1];
pub const C256: [u8; 75] = [
    20, 21, 26, 27, 32, 33, 38, 39, 40, 41, 42, 43, 44, 45, 56, 57, 62, 63, 68, 69, 74, 75, 76, 77,
    78, 79, 80, 81, 92, 93, 98, 99, 112, 113, 129, 134, 135, 148, 149, 160, 161, 162, 163, 164,
    165, 166, 167, 168, 169, 170, 171, 172, 173, 178, 179, 184, 185, 196, 197, 198, 199, 200, 201,
    202, 203, 204, 205, 206, 207, 208, 209, 214, 215, 220, 221,
];

struct LoggerInner {
    service: LoggerService,
    name: String,
    level: Option<u8>,
    fiber: Option<u64>,
}

/// Named logger facade.
#[derive(Clone)]
pub struct LoggerFacade {
    inner: Arc<LoggerInner>,
}

impl LoggerFacade {
    fn log(&self, kind: LoggerType, args: Vec<Value>) {
        // JavaScript AggregateError values are flattened into individual log
        // entries. Native JSON carries their externally relevant `errors` list;
        // empty aggregates are logged as ordinary values.
        if let Some(errors) = args
            .first()
            .and_then(Value::as_object)
            .and_then(|object| object.get("errors"))
            .and_then(Value::as_array)
            && !errors.is_empty()
        {
            for error in errors.clone() {
                self.log(kind, vec![error]);
            }
            return;
        }
        let inner = &self.inner;
        inner
            .service
            .log(kind, inner.name.clone(), inner.level, inner.fiber, args);
    }
    pub fn error(&self, args: Vec<Value>) {
        self.log(LoggerType::Error, args)
    }
    pub fn warn(&self, args: Vec<Value>) {
        self.log(LoggerType::Warn, args)
    }
    pub fn info(&self, args: Vec<Value>) {
        self.log(LoggerType::Info, args)
    }
    pub fn debug(&self, args: Vec<Value>) {
        self.log(LoggerType::Debug, args)
    }
}

struct LoggerServiceInner {
    sn_message: AtomicU64,
    sn_exporter: AtomicU64,
    exporters: RwLock<BTreeMap<u64, Arc<dyn Exporter>>>,
    buffer: RwLock<Vec<Message>>,
    buffer_size: usize,
}

/// Built-in logging service.
#[derive(Clone)]
pub struct LoggerService {
    inner: Arc<LoggerServiceInner>,
}

impl Default for LoggerService {
    fn default() -> Self {
        Self::new()
    }
}

impl LoggerService {
    pub fn new() -> Self {
        let service = Self {
            inner: Arc::new(LoggerServiceInner {
                sn_message: AtomicU64::new(0),
                sn_exporter: AtomicU64::new(0),
                exporters: RwLock::new(BTreeMap::new()),
                buffer: RwLock::new(Vec::new()),
                buffer_size: 1000,
            }),
        };
        let inner = service.inner.clone();
        service.exporter(BufferExporter { inner });
        service
    }

    /// Register an exporter. Removing the registration is the owning fiber's responsibility.
    pub fn exporter(&self, exporter: impl Exporter + 'static) -> u64 {
        let id = self.inner.sn_exporter.fetch_add(1, Ordering::Relaxed) + 1;
        self.inner
            .exporters
            .write()
            .expect("exporters poisoned")
            .insert(id, Arc::new(exporter));
        id
    }

    pub fn remove_exporter(&self, id: u64) -> bool {
        self.inner
            .exporters
            .write()
            .expect("exporters poisoned")
            .remove(&id)
            .is_some()
    }

    pub fn create(&self, name: impl Into<String>, level: Option<u8>) -> LoggerFacade {
        LoggerFacade {
            inner: Arc::new(LoggerInner {
                service: self.clone(),
                name: name.into(),
                level,
                fiber: None,
            }),
        }
    }

    pub fn buffer(&self) -> Vec<Message> {
        self.inner.buffer.read().expect("buffer poisoned").clone()
    }

    fn log(
        &self,
        kind: LoggerType,
        name: String,
        logger_level: Option<u8>,
        fiber: Option<u64>,
        args: Vec<Value>,
    ) {
        let sn = self.inner.sn_message.fetch_add(1, Ordering::Relaxed) + 1;
        let ts = dsh_prelude::chrono::Utc::now().timestamp_millis();
        let message = Message {
            sn,
            ts,
            name,
            kind,
            level: kind.level(),
            args,
            fiber,
        };
        for exporter in self
            .inner
            .exporters
            .read()
            .expect("exporters poisoned")
            .values()
        {
            let threshold = exporter
                .level_for(&message.name)
                .or(logger_level)
                .unwrap_or(2);
            if threshold >= message.level {
                exporter.export(&message);
            }
        }
    }
}

struct BufferExporter {
    inner: Arc<LoggerServiceInner>,
}

impl Exporter for BufferExporter {
    fn export(&self, message: &Message) {
        let mut buffer = self.inner.buffer.write().expect("buffer poisoned");
        buffer.push(message.clone());
        let overflow = buffer.len().saturating_sub(self.inner.buffer_size);
        if overflow > 0 {
            buffer.drain(..overflow);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[tokio::test]
    async fn waterfall_wraps_and_vetoes() {
        let events = EventsService::new();
        events
            .on(
                "x",
                Arc::new(|inv| {
                    Box::pin(async move {
                        let value = inv.next.unwrap().run().await;
                        json!(value.as_u64().unwrap() + 1)
                    })
                }),
                EventOptions::default(),
            )
            .unwrap();
        let value = events
            .waterfall("x", vec![], Arc::new(|_| Box::pin(async { json!(41) })))
            .await;
        assert_eq!(value, 42);
    }

    #[tokio::test]
    async fn serial_bails_first_non_nullish() {
        let events = EventsService::new();
        events
            .on(
                "x",
                Arc::new(|_| Box::pin(async { Value::Null })),
                EventOptions::default(),
            )
            .unwrap();
        events
            .on(
                "x",
                Arc::new(|_| Box::pin(async { json!("yes") })),
                EventOptions::default(),
            )
            .unwrap();
        assert_eq!(events.serial("x", vec![]).await, Some(json!("yes")));
    }

    #[tokio::test]
    async fn effects_dispose_lifo_once() {
        let fiber = Fiber::root();
        let order = Arc::new(StdMutex::new(Vec::new()));
        for index in [1, 2] {
            let order = order.clone();
            fiber
                .effect(
                    disposable(move || {
                        let order = order.clone();
                        async move { order.lock().unwrap().push(index) }
                    }),
                    "test",
                )
                .unwrap();
        }
        fiber.dispose().await;
        assert_eq!(*order.lock().unwrap(), vec![2, 1]);
        assert!(fiber.effect(disposable(|| async {}), "late").is_err());
    }

    #[test]
    fn logger_formats_placeholders() {
        struct Capture;
        impl Exporter for Capture {
            fn export(&self, _: &Message) {}
        }
        let message = Message {
            sn: 1,
            ts: 0,
            name: "test".into(),
            kind: LoggerType::Info,
            level: 2,
            args: vec![json!("%s %d"), json!("x"), json!(1.9)],
            fiber: None,
        };
        assert_eq!(LoggerFormat::format(&Capture, &message), "x 1");
    }

    #[tokio::test]
    async fn once_removes_itself_and_context_filter_excludes_owner() {
        let events = EventsService::new();
        let count = Arc::new(AtomicU64::new(0));
        let count2 = count.clone();
        events
            .once(
                "once",
                Arc::new(move |_| {
                    let count = count2.clone();
                    Box::pin(async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        Value::Null
                    })
                }),
                EventOptions::default(),
            )
            .unwrap();
        events.parallel("once", vec![]).await.unwrap();
        events.parallel("once", vec![]).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);

        let ctx = Context::new();
        let owner = ctx.extend(None, None);
        events
            .on_with_context(
                "filtered",
                Arc::new(|_| Box::pin(async { json!("hit") })),
                EventOptions::default(),
                Some(owner),
            )
            .unwrap();
        let filter: EventFilter = Arc::new(|_| false);
        assert_eq!(
            events
                .serial_filtered("filtered", vec![], Some(&filter))
                .await,
            None
        );
    }
}
