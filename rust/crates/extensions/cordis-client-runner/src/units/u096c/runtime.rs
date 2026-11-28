//! Per-package browser lifecycle: evaluation, guarded module seating, Loader
//! activation, contribution projection, convergence, retraction, and teardown.
//!
//! The engine is native Rust and isolates legacy JavaScript behind the
//! evaluator seam. The loader/module integration is explicit, preserving the
//! exact operation order of the TypeScript oracle without embedding a browser.

use crate::units::u096b::evaluator::{
    ClientHalfEvaluator, DynamicCordisClosureEnv, DynamicCordisStyles, PreparedDynamicPlugin,
    redirect_for_render_message,
};
use crate::units::u096c::orchestrator::{
    DynamicClientHalfLoader, DynamicCordisClientHalf, DynamicCordisLoadErrorCause,
    DynamicCordisLoadResult,
};
use crate::units::u096c::wire::{
    CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId, CordisErrorDetails,
    DynamicCordisPackage, DynamicCordisRenderFailure, SessionId,
};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
};

/// Observable snapshot channel used by run surfaces.
pub trait CordisObservable<T> {
    /// Current immutable value.
    fn snapshot(&self) -> T;

    /// Observe mutations; the returned disposer removes exactly this listener.
    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
}

/// One package's Slot or Factory registration ledger row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisSlotLedgerRow {
    /// Target Slot name, or `factory:<name>` for a Factory definition.
    pub slot: String,
    /// Assigned shadowing priority, absent for chain slots and factories.
    pub priority: Option<i64>,
}

/// One live package's contribution summary in this page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisLivePackage {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub name: String,
    /// Slot names and `factory:<name>` definitions this package registered here.
    pub slots: Vec<String>,
    /// Live injected-style tag count.
    pub style_count: usize,
}

/// Ownership and reporting hooks available while a module factory activates a
/// dynamic plugin. Runtime backend integrations use these hooks to implement
/// the guard facade without owning lifecycle state themselves.
pub struct DynamicGuardHooks {
    claim: Arc<dyn Fn(u64) + Send + Sync>,
    allocate_priority: Arc<dyn Fn() -> i64 + Send + Sync>,
    report_failure: Arc<dyn Fn(CordisErrorDetails) + Send + Sync>,
}

impl Clone for DynamicGuardHooks {
    fn clone(&self) -> Self {
        Self {
            claim: self.claim.clone(),
            allocate_priority: self.allocate_priority.clone(),
            report_failure: self.report_failure.clone(),
        }
    }
}

impl DynamicGuardHooks {
    /// Construct hooks from narrow backend callbacks.
    pub fn new(
        claim: Arc<dyn Fn(u64) + Send + Sync>,
        allocate_priority: Arc<dyn Fn() -> i64 + Send + Sync>,
        report_failure: Arc<dyn Fn(CordisErrorDetails) + Send + Sync>,
    ) -> Self {
        Self {
            claim,
            allocate_priority,
            report_failure,
        }
    }

    /// Attribute one component identity to this package for later crash reporting.
    pub fn claim(&self, component_token: u64) {
        (self.claim)(component_token)
    }

    /// Allocate one page-local shadowing rank; later registrations sort first.
    pub fn allocate_priority(&self) -> i64 {
        (self.allocate_priority)()
    }

    /// Report one post-activation guard rejection to the owning Agent.
    pub fn report_failure(&self, failure: CordisErrorDetails) {
        (self.report_failure)(failure)
    }
}

/// Payload registered in the module table for one package activation.
#[derive(Clone)]
pub struct DynamicModuleRegistration {
    /// Opaque engine-owned plugin object.
    pub plugin: Arc<dyn PreparedDynamicPlugin>,
    /// Exact package activation row.
    pub pkg: DynamicCordisPackage,
    /// Session the run is carried out for.
    pub agent_id: SessionId,
    /// Shared contribution ledger filled by guarded Slot registrations.
    pub ledger: Arc<Mutex<Vec<DynamicCordisSlotLedgerRow>>>,
    /// Ownership, priority, and failure-reporting hooks.
    pub hooks: DynamicGuardHooks,
}

/// One activated Loader entry as the runner observes it.
#[async_trait]
pub trait DynamicFiber: Send + Sync {
    /// Settle activation, preserving the original apply failure fields.
    async fn await_activation(&self) -> Result<(), CordisErrorDetails>;

    /// Services declared by the activated plugin fiber.
    fn inject_names(&self) -> Vec<String>;

    /// Dispose the fiber and all fiber-owned effects.
    async fn dispose(&self);
}

/// Narrow client module table + Loader seam used by the runner.
#[async_trait]
pub trait DynamicRuntimeBackend: Send + Sync {
    /// Invalidate one module id before every registration or unload.
    fn invalidate_module(&self, module_id: &str);

    /// Whether the shell module loader sink exists. Absence is the loud boot
    /// invariant failure the oracle exposes as a rejected load.
    fn has_module_loader_sink(&self) -> bool;

    /// Register one ready-made module factory. Duplicate registration must fail loud.
    fn register_module(
        &self,
        module_id: &str,
        registration: DynamicModuleRegistration,
    ) -> Result<(), String>;

    /// Create one Loader entry for the module name.
    async fn create_entry(&self, module_id: &str) -> Result<String, String>;

    /// Resolve the current fiber for one entry.
    fn resolve_fiber(&self, entry_id: &str) -> Option<Arc<dyn DynamicFiber>>;

    /// Remove the Loader entry. The runner separately awaits fiber disposal in
    /// the oracle's exact order.
    fn remove_entry(&self, entry_id: &str);
}

/// Host invocation seam consumed by `host.call`.
#[async_trait]
pub trait DynamicHostInvoker: Send + Sync {
    /// Invoke a host-half method for one exact activation.
    async fn invoke(
        &self,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        method: String,
        args: Value,
    ) -> Result<Value, CordisErrorDetails>;
}

/// One render crash reported by the slot supervision seam.
#[derive(Debug, Clone)]
pub struct SlotCrashEvent {
    /// Slot key under which the entry rendered.
    pub slot: String,
    /// Identity token claimed when the component was registered, when available.
    pub component_token: Option<u64>,
    /// Original crash fields.
    pub error: CordisErrorDetails,
    /// Whether the crash retired the entry from its cell.
    pub abdicated: bool,
}

/// Listener seated by the runner.
pub type SlotCrashListener = Arc<dyn Fn(SlotCrashEvent) + Send + Sync>;

/// Slot renderer supervision seam.
pub trait SlotCrashSupervisor: Send + Sync {
    /// Subscribe to every entry crash on the page. The returned closure unsubscribes.
    fn on_entry_error(&self, listener: SlotCrashListener) -> Box<dyn FnOnce() + Send>;
}

/// Callback reporting one render-time crash upstream.
pub type ReportRenderFailure = Arc<
    dyn Fn(SessionId, CordisDynamicPluginId, CordisDynamicPluginRunId, DynamicCordisRenderFailure)
        + Send
        + Sync,
>;

/// Callback reporting one post-activation guard rejection upstream.
pub type ReportGuardFailure = Arc<
    dyn Fn(SessionId, CordisDynamicPluginId, CordisDynamicPluginRunId, CordisErrorDetails)
        + Send
        + Sync,
>;

/// Service availability probe mirroring the client root context.
pub type ServiceAvailable = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Runner dependencies, resolved by the plugin entry at activation.
pub struct DynamicCordisRunnerEnv {
    pub runtime: Arc<dyn DynamicRuntimeBackend>,
    pub evaluator: Arc<dyn ClientHalfEvaluator>,
    pub invoker: Arc<dyn DynamicHostInvoker>,
    pub crash_supervisor: Option<Arc<dyn SlotCrashSupervisor>>,
    pub report_render_failure: ReportRenderFailure,
    pub report_guard_failure: ReportGuardFailure,
    pub service_available: ServiceAvailable,
}

struct LivePackage {
    pkg: DynamicCordisPackage,
    entry_id: String,
    styles: Arc<DynamicCordisStyles>,
    ledger: Arc<Mutex<Vec<DynamicCordisSlotLedgerRow>>>,
    waiting_for: Vec<String>,
}

#[derive(Clone)]
struct ComponentOwner {
    plugin_id: CordisDynamicPluginId,
    plugin_run_id: CordisDynamicPluginRunId,
    agent_id: SessionId,
}

struct RunnerState {
    live: HashMap<CordisDynamicPluginId, LivePackage>,
    live_order: Vec<CordisDynamicPluginId>,
    queues: HashMap<CordisDynamicPluginId, Arc<tokio::sync::Mutex<()>>>,
    listeners: Vec<(usize, Arc<dyn Fn() + Send + Sync>)>,
    owners: HashMap<u64, ComponentOwner>,
    failures: HashMap<CordisDynamicPluginId, DynamicCordisRenderFailure>,
    snapshot_cache: Option<Arc<Vec<DynamicCordisLivePackage>>>,
    failure_cache: Option<Arc<HashMap<CordisDynamicPluginId, DynamicCordisRenderFailure>>>,
}

/// The browser-side load engine for dynamic packages.
pub struct DynamicCordisPackageRunner {
    env: DynamicCordisRunnerEnv,
    state: Mutex<RunnerState>,
    next_priority: AtomicI64,
    next_listener: AtomicUsize,
    unwatch: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl DynamicCordisPackageRunner {
    /// Construct the page-local engine and subscribe the render supervision seam.
    pub fn new(env: DynamicCordisRunnerEnv) -> Arc<Self> {
        let runner = Arc::new(Self {
            env,
            state: Mutex::new(RunnerState {
                live: HashMap::new(),
                live_order: Vec::new(),
                queues: HashMap::new(),
                listeners: Vec::new(),
                owners: HashMap::new(),
                failures: HashMap::new(),
                snapshot_cache: None,
                failure_cache: None,
            }),
            next_priority: AtomicI64::new(0),
            next_listener: AtomicUsize::new(1),
            unwatch: Mutex::new(None),
        });
        if let Some(supervisor) = &runner.env.crash_supervisor {
            let observing = Arc::clone(&runner);
            let unwatch = supervisor.on_entry_error(Arc::new(move |event| {
                observing.handle_crash(event);
            }));
            *runner.unwatch.lock().expect("runner unwatch poisoned") = Some(unwatch);
        }
        runner
    }

    /// Observe live-set and render-failure changes.
    pub fn subscribe(
        self: &Arc<Self>,
        listener: Arc<dyn Fn() + Send + Sync>,
    ) -> impl FnMut() + Send + 'static {
        let token = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.state
            .lock()
            .expect("runner poisoned")
            .listeners
            .push((token, listener));
        let weak = Arc::downgrade(self);
        let mut disposed = false;
        move || {
            if disposed {
                return;
            }
            disposed = true;
            if let Some(runner) = weak.upgrade() {
                runner
                    .state
                    .lock()
                    .expect("runner poisoned")
                    .listeners
                    .retain(|(id, _)| *id != token);
            }
        }
    }

    /// This page's last render crash per package.
    pub fn render_failures(
        &self,
    ) -> Arc<HashMap<CordisDynamicPluginId, DynamicCordisRenderFailure>> {
        let mut state = self.state.lock().expect("runner poisoned");
        if let Some(cache) = &state.failure_cache {
            return cache.clone();
        }
        let cache = Arc::new(state.failures.clone());
        state.failure_cache = Some(cache.clone());
        cache
    }

    /// Immutable rows for live Client halves; stable between mutations.
    pub fn snapshot(&self) -> Arc<Vec<DynamicCordisLivePackage>> {
        let mut state = self.state.lock().expect("runner poisoned");
        if let Some(cache) = &state.snapshot_cache {
            return cache.clone();
        }
        let rows = state
            .live_order
            .iter()
            .filter_map(|id| state.live.get(id))
            .map(|live| {
                let mut slots = Vec::new();
                for row in live.ledger.lock().expect("ledger poisoned").iter() {
                    if !slots.contains(&row.slot) {
                        slots.push(row.slot.clone());
                    }
                }
                DynamicCordisLivePackage {
                    plugin_id: live.pkg.plugin_id.clone(),
                    package_id: live.pkg.package_id.clone(),
                    plugin_run_id: live.pkg.plugin_run_id.clone(),
                    name: live.pkg.name.clone(),
                    slots,
                    style_count: live.styles.count(),
                }
            })
            .collect::<Vec<_>>();
        let cache = Arc::new(rows);
        state.snapshot_cache = Some(cache.clone());
        cache
    }

    /// Whether this page has one activation of the Plugin loaded.
    pub fn is_loaded(&self, plugin_id: &CordisDynamicPluginId) -> bool {
        self.state
            .lock()
            .expect("runner poisoned")
            .live
            .contains_key(plugin_id)
    }

    /// Attribute a component identity. Runtime backend integrations call this
    /// through the activation hooks when the guard accepts a Slot registration.
    pub fn claim_component(
        &self,
        component_token: u64,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        agent_id: SessionId,
    ) {
        self.state.lock().expect("runner poisoned").owners.insert(
            component_token,
            ComponentOwner {
                plugin_id,
                plugin_run_id,
                agent_id,
            },
        );
    }

    fn allocate_priority(&self) -> i64 {
        // JavaScript post-decrement: first allocation is -1, then -2, ...
        self.next_priority.fetch_sub(1, Ordering::Relaxed) - 1
    }

    /// Load one browser half into this page and answer what happened.
    pub async fn load(
        self: &Arc<Self>,
        half: DynamicCordisClientHalf,
    ) -> Result<DynamicCordisLoadResult, CordisErrorDetails> {
        let queue = self.queue_for(&half.plugin_id);
        let _guard = queue.lock().await;
        let current = {
            self.state
                .lock()
                .expect("runner poisoned")
                .live
                .get(&half.plugin_id)
                .map(|live| (live.pkg.clone(), live.entry_id.clone(), live.styles.clone()))
        };
        if let Some((pkg, entry_id, styles)) = current {
            if pkg.plugin_run_id == half.plugin_run_id {
                let waiting_for = self
                    .state
                    .lock()
                    .expect("runner poisoned")
                    .live
                    .get(&half.plugin_id)
                    .map(|live| live.waiting_for.clone())
                    .unwrap_or_default();
                return Ok(settled(&pkg, waiting_for));
            }
            self.teardown(&half.plugin_id, &entry_id, styles).await;
        }
        let result = self.mount(half).await?;
        self.notify();
        Ok(result)
    }

    /// Unload one exact activation; a newer run survives.
    pub fn retract(
        self: &Arc<Self>,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
    ) {
        let runner = Arc::clone(self);
        tokio::spawn(async move {
            let queue = runner.queue_for(&plugin_id);
            let _guard = queue.lock().await;
            let current = {
                runner
                    .state
                    .lock()
                    .expect("runner poisoned")
                    .live
                    .get(&plugin_id)
                    .map(|live| (live.pkg.clone(), live.entry_id.clone(), live.styles.clone()))
            };
            let Some((pkg, entry_id, styles)) = current else {
                return;
            };
            if pkg.plugin_run_id != plugin_run_id {
                return;
            }
            runner.teardown(&plugin_id, &entry_id, styles).await;
            runner.notify();
        });
    }

    /// Unload everything (plugin disposal path).
    pub async fn dispose(&self) {
        if let Some(unwatch) = self.unwatch.lock().expect("runner unwatch poisoned").take() {
            unwatch();
        }
        let current = {
            let state = self.state.lock().expect("runner poisoned");
            state
                .live_order
                .iter()
                .filter_map(|id| {
                    state
                        .live
                        .get(id)
                        .map(|live| (id.clone(), live.entry_id.clone(), live.styles.clone()))
                })
                .collect::<Vec<_>>()
        };
        for (id, entry_id, styles) in current {
            self.teardown(&id, &entry_id, styles).await;
        }
        self.notify();
    }

    fn queue_for(&self, id: &CordisDynamicPluginId) -> Arc<tokio::sync::Mutex<()>> {
        self.state
            .lock()
            .expect("runner poisoned")
            .queues
            .entry(id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn notify(&self) {
        let listeners = {
            let mut state = self.state.lock().expect("runner poisoned");
            state.snapshot_cache = None;
            state.failure_cache = None;
            state
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    async fn mount(
        self: &Arc<Self>,
        half: DynamicCordisClientHalf,
    ) -> Result<DynamicCordisLoadResult, CordisErrorDetails> {
        let styles = DynamicCordisStyles::new(half.plugin_id.clone());
        let ledger = Arc::new(Mutex::new(Vec::new()));
        let invoke_plugin = half.plugin_id.clone();
        let invoke_run = half.plugin_run_id.clone();
        let invoker = Arc::clone(&self.env.invoker);
        let plugin = match self
            .env
            .evaluator
            .evaluate(
                half.plugin_id.clone(),
                half.code.clone(),
                DynamicCordisClosureEnv {
                    invoke: Arc::new(move |method, args| {
                        let invoker = invoker.clone();
                        let plugin_id = invoke_plugin.clone();
                        let plugin_run_id = invoke_run.clone();
                        Box::pin(async move {
                            invoker.invoke(plugin_id, plugin_run_id, method, args).await
                        })
                    }),
                    note_error: Arc::new(move |message| {
                        tracing::error!(
                            "[cordis-client-runner] dynamic package logged an error: {}",
                            message
                        );
                    }),
                    styles: styles.clone(),
                },
            )
            .await
        {
            Ok(plugin) => plugin,
            Err(details) => {
                styles.dispose();
                return Ok(DynamicCordisLoadResult::Err {
                    cause: DynamicCordisLoadErrorCause::Evaluate,
                    details,
                    error: None,
                });
            }
        };

        let pkg = DynamicCordisPackage {
            plugin_id: half.plugin_id.clone(),
            package_id: half.package_id.clone(),
            plugin_run_id: half.plugin_run_id.clone(),
            name: half.name.clone(),
        };
        let module_id = module_id_of(&half.plugin_id);
        self.env.runtime.invalidate_module(&module_id);
        if !self.env.runtime.has_module_loader_sink() {
            return Err(CordisErrorDetails::new(
                "cordis-client-runner: window.__ModuleLoader__ is missing (booted outside the web shell?)",
            ));
        }
        let owner_plugin = pkg.plugin_id.clone();
        let owner_run = pkg.plugin_run_id.clone();
        let owner_agent = half.agent_id.clone();
        let this = Arc::clone(self);
        let report_agent = half.agent_id.clone();
        let report_plugin = pkg.plugin_id.clone();
        let report_run = pkg.plugin_run_id.clone();
        let report_guard = self.env.report_guard_failure.clone();
        let registration = DynamicModuleRegistration {
            plugin,
            pkg: pkg.clone(),
            agent_id: half.agent_id.clone(),
            ledger: ledger.clone(),
            hooks: DynamicGuardHooks {
                claim: Arc::new(move |token| {
                    this.claim_component(
                        token,
                        owner_plugin.clone(),
                        owner_run.clone(),
                        owner_agent.clone(),
                    );
                }),
                allocate_priority: Arc::new({
                    let this = Arc::clone(self);
                    move || this.allocate_priority()
                }),
                report_failure: Arc::new(move |failure| {
                    report_guard(
                        report_agent.clone(),
                        report_plugin.clone(),
                        report_run.clone(),
                        failure,
                    );
                }),
            },
        };
        self.env
            .runtime
            .register_module(&module_id, registration)
            .map_err(CordisErrorDetails::new)?;
        let entry_id = self
            .env
            .runtime
            .create_entry(&module_id)
            .await
            .map_err(CordisErrorDetails::new)?;
        let Some(fiber) = self.env.runtime.resolve_fiber(&entry_id) else {
            self.teardown(&half.plugin_id, &entry_id, styles).await;
            return Ok(DynamicCordisLoadResult::Err {
                cause: DynamicCordisLoadErrorCause::ModuleImport,
                details: CordisErrorDetails::new("module import failed (see the browser console)"),
                error: None,
            });
        };
        if let Err(details) = fiber.await_activation().await {
            self.teardown(&half.plugin_id, &entry_id, styles).await;
            return Ok(DynamicCordisLoadResult::Err {
                cause: DynamicCordisLoadErrorCause::Activate,
                details,
                error: None,
            });
        }
        let waiting_for = fiber
            .inject_names()
            .into_iter()
            .filter(|name| !(self.env.service_available)(name))
            .collect::<Vec<_>>();
        let record = LivePackage {
            pkg: pkg.clone(),
            entry_id,
            styles,
            ledger,
            waiting_for,
        };
        {
            let mut state = self.state.lock().expect("runner poisoned");
            if !state.live.contains_key(&half.plugin_id) {
                state.live_order.push(half.plugin_id.clone());
            }
            state.live.insert(half.plugin_id.clone(), record);
            state.failures.remove(&half.plugin_id);
        }
        let live = self
            .state
            .lock()
            .expect("runner poisoned")
            .live
            .get(&half.plugin_id)
            .map(|live| live.waiting_for.clone())
            .unwrap_or_default();
        Ok(settled(&pkg, live))
    }

    /// Unload one package's contributions in the oracle's exact order.
    async fn teardown(
        &self,
        id: &CordisDynamicPluginId,
        entry_id: &str,
        styles: Arc<DynamicCordisStyles>,
    ) {
        {
            let mut state = self.state.lock().expect("runner poisoned");
            state.live.remove(id);
            state.live_order.retain(|live_id| live_id != id);
            state.failures.remove(id);
        }
        let fiber = self.env.runtime.resolve_fiber(entry_id);
        let disposal = fiber.map(|fiber| {
            Box::pin(async move { fiber.dispose().await })
                as Pin<Box<dyn Future<Output = ()> + Send>>
        });
        self.env.runtime.remove_entry(entry_id);
        if let Some(disposal) = disposal {
            disposal.await;
        }
        self.env.runtime.invalidate_module(&module_id_of(id));
        styles.dispose();
    }

    fn handle_crash(&self, event: SlotCrashEvent) {
        let Some(token) = event.component_token else {
            return;
        };
        let owner = {
            self.state
                .lock()
                .expect("runner poisoned")
                .owners
                .get(&token)
                .cloned()
        };
        let Some(owner) = owner else {
            return;
        };
        let failure = DynamicCordisRenderFailure {
            slot: event.slot.clone(),
            message: render_failure_message(&event.slot, &event.error.message),
            stack: event.error.stack,
            abdicated: event.abdicated,
        };
        (self.env.report_render_failure)(
            owner.agent_id,
            owner.plugin_id.clone(),
            owner.plugin_run_id,
            failure.clone(),
        );
        {
            self.state
                .lock()
                .expect("runner poisoned")
                .failures
                .insert(owner.plugin_id, failure);
        }
        self.notify();
    }
}

/// Arc adapter exposing the runner through the orchestrator's narrow loader trait.
pub struct PackageRunnerLoader {
    runner: Arc<DynamicCordisPackageRunner>,
}

impl PackageRunnerLoader {
    pub fn new(runner: Arc<DynamicCordisPackageRunner>) -> Self {
        Self { runner }
    }
}

#[async_trait]
impl DynamicClientHalfLoader for PackageRunnerLoader {
    async fn load(
        &self,
        half: DynamicCordisClientHalf,
    ) -> Result<DynamicCordisLoadResult, CordisErrorDetails> {
        DynamicCordisPackageRunner::load(&self.runner, half).await
    }
}

/// Module-table id of one package (also its loader entry name and fiber name).
pub fn module_id_of(id: &CordisDynamicPluginId) -> String {
    format!("dyn/{id}")
}

fn settled(pkg: &DynamicCordisPackage, waiting_for: Vec<String>) -> DynamicCordisLoadResult {
    DynamicCordisLoadResult::Ok {
        plugin_run_id: pkg.plugin_run_id.clone(),
        waiting_for: (!waiting_for.is_empty()).then_some(waiting_for),
    }
}

/// What the authoring session reads about one render crash.
pub fn render_failure_message(slot: &str, message: &str) -> String {
    let redirect = redirect_for_render_message(message);
    let subject = slot.strip_prefix("factory:").map_or_else(
        || format!("your entry in slot \"{slot}\""),
        |factory| format!("your component in Factory \"{factory}\""),
    );
    let mut result = format!("{subject} crashed while React rendered it: {message}");
    if let Some(redirect) = redirect {
        result.push('\n');
        result.push_str(redirect);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    struct Evaluator {
        inject: Vec<String>,
        fail: Option<String>,
    }

    struct Prepared {
        inject: Vec<String>,
    }

    impl PreparedDynamicPlugin for Prepared {
        fn inject_names(&self) -> Vec<String> {
            self.inject.clone()
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[async_trait]
    impl ClientHalfEvaluator for Evaluator {
        async fn evaluate(
            &self,
            _plugin_id: CordisDynamicPluginId,
            _client_code: String,
            _env: DynamicCordisClosureEnv,
        ) -> Result<Arc<dyn PreparedDynamicPlugin>, CordisErrorDetails> {
            if let Some(message) = &self.fail {
                return Err(CordisErrorDetails::new(message));
            }
            Ok(Arc::new(Prepared {
                inject: self.inject.clone(),
            }))
        }
    }

    struct Fiber {
        inject: Vec<String>,
    }

    #[async_trait]
    impl DynamicFiber for Fiber {
        async fn await_activation(&self) -> Result<(), CordisErrorDetails> {
            Ok(())
        }

        fn inject_names(&self) -> Vec<String> {
            self.inject.clone()
        }

        async fn dispose(&self) {}
    }

    struct Backend {
        entries: StdMutex<HashMap<String, Arc<dyn DynamicFiber>>>,
        next: AtomicUsize,
        invalidated: StdMutex<Vec<String>>,
        created: StdMutex<Vec<String>>,
        removed: StdMutex<Vec<String>>,
    }

    impl Backend {
        fn new() -> Self {
            Self {
                entries: StdMutex::new(HashMap::new()),
                next: AtomicUsize::new(1),
                invalidated: StdMutex::new(vec![]),
                created: StdMutex::new(vec![]),
                removed: StdMutex::new(vec![]),
            }
        }
    }

    #[async_trait]
    impl DynamicRuntimeBackend for Backend {
        fn invalidate_module(&self, module_id: &str) {
            self.invalidated.lock().unwrap().push(module_id.to_owned());
        }

        fn has_module_loader_sink(&self) -> bool {
            true
        }

        fn register_module(
            &self,
            _module_id: &str,
            _registration: DynamicModuleRegistration,
        ) -> Result<(), String> {
            Ok(())
        }

        async fn create_entry(&self, module_id: &str) -> Result<String, String> {
            self.created.lock().unwrap().push(module_id.to_owned());
            let id = format!("entry-{}", self.next.fetch_add(1, Ordering::Relaxed));
            self.entries
                .lock()
                .unwrap()
                .insert(id.clone(), Arc::new(Fiber { inject: vec![] }));
            Ok(id)
        }

        fn resolve_fiber(&self, entry_id: &str) -> Option<Arc<dyn DynamicFiber>> {
            self.entries.lock().unwrap().get(entry_id).cloned()
        }

        fn remove_entry(&self, entry_id: &str) {
            self.removed.lock().unwrap().push(entry_id.to_owned());
        }
    }

    struct Invoker;

    #[async_trait]
    impl DynamicHostInvoker for Invoker {
        async fn invoke(
            &self,
            _plugin_id: CordisDynamicPluginId,
            _plugin_run_id: CordisDynamicPluginRunId,
            _method: String,
            _args: Value,
        ) -> Result<Value, CordisErrorDetails> {
            Ok(Value::Null)
        }
    }

    fn half(run: &str) -> DynamicCordisClientHalf {
        DynamicCordisClientHalf {
            plugin_id: "dyn-1".into(),
            package_id: "pkg-1".into(),
            plugin_run_id: run.into(),
            agent_id: "s-1".into(),
            name: "demo".to_owned(),
            code: "return {}".to_owned(),
        }
    }

    fn runner(backend: Arc<Backend>) -> Arc<DynamicCordisPackageRunner> {
        DynamicCordisPackageRunner::new(DynamicCordisRunnerEnv {
            runtime: backend,
            evaluator: Arc::new(Evaluator {
                inject: vec![],
                fail: None,
            }),
            invoker: Arc::new(Invoker),
            crash_supervisor: None,
            report_render_failure: Arc::new(|_, _, _, _| {}),
            report_guard_failure: Arc::new(|_, _, _, _| {}),
            service_available: Arc::new(|_| true),
        })
    }

    #[tokio::test]
    async fn mounts_replays_replaces_and_retracts() {
        let backend = Arc::new(Backend::new());
        let runner = runner(backend.clone());
        let first = runner.load(half("run-1")).await.unwrap();
        assert!(matches!(first, DynamicCordisLoadResult::Ok { .. }));
        assert_eq!(backend.created.lock().unwrap().as_slice(), ["dyn/dyn-1"]);
        let replay = runner.load(half("run-1")).await.unwrap();
        assert!(matches!(replay, DynamicCordisLoadResult::Ok { .. }));
        assert_eq!(backend.created.lock().unwrap().len(), 1);
        let second = runner.load(half("run-2")).await.unwrap();
        assert!(matches!(second, DynamicCordisLoadResult::Ok { .. }));
        assert_eq!(backend.created.lock().unwrap().len(), 2);
        assert_eq!(runner.snapshot()[0].plugin_run_id.as_str(), "run-2");
        runner.retract("dyn-1".into(), "run-1".into());
        tokio::task::yield_now().await;
        assert!(runner.is_loaded(&"dyn-1".into()));
        runner.retract("dyn-1".into(), "run-2".into());
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert!(!runner.is_loaded(&"dyn-1".into()));
    }

    #[test]
    fn render_failure_teaching_is_exact() {
        let message = render_failure_message("factory:demo", "window.setInterval is not defined");
        assert!(
            message
                .starts_with("your component in Factory \"demo\" crashed while React rendered it:")
        );
        assert!(message.contains("browser timer globals are unavailable"));
    }
}
