//! Runtime backend that mounts legacy dynamic client halves through the narrow
//! persistent JavaScript worker and seats their buffered contributions natively.
//!
//! This module is the compatibility boundary in the opposite direction as well:
//! legacy code runs only inside the worker, while every operation it buffered is
//! validated by the Rust guard and applied to explicit native contribution
//! facades. No browser, WebView, React tree, or TypeScript product UI is used.

use crate::units::u096b::guard::DynamicCordisGuard;
use crate::units::u096b::node_evaluator::NodePreparedPlugin;
use crate::units::u096c::runtime::{
    DynamicFiber, DynamicModuleRegistration, DynamicRuntimeBackend,
};
use crate::units::u096c::wire::CordisErrorDetails;
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// Cleanup handle returned by a native contribution service.
pub type ContributionDisposer = Box<dyn FnOnce() + Send>;

/// Native seats consumed by buffered legacy Client operations.
pub trait NativeDynamicContributionBackend: Send + Sync {
    /// Slot cardinality used by guard election logic; absence means the slot is
    /// undeclared or follows default shadowing behavior.
    fn slot_kind(&self, name: &str) -> Option<String>;

    /// Seat one ordinary Slot entry. The returned disposer must be idempotent.
    fn register_slot(
        &self,
        options: Value,
        component_token: &str,
    ) -> Result<ContributionDisposer, String>;

    /// Seat one Factory definition. The returned disposer must be idempotent.
    fn register_factory(
        &self,
        options: Value,
        component_token: &str,
    ) -> Result<ContributionDisposer, String>;

    /// Apply a package-owned token override layer under the forced source.
    fn override_theme_tokens(
        &self,
        source: &str,
        tokens: Value,
    ) -> Result<ContributionDisposer, String>;

    /// Publish one legacy `ctx.provide` value in the compatibility service plane.
    fn provide_service(&self, name: &str, value: Value) -> Result<ContributionDisposer, String>;
}

/// Recording in-memory contribution backend for headless composition and tests.
/// It enforces no product UI semantics; production GPUI integration supplies a
/// rendering implementation behind the same narrow trait.
#[derive(Default)]
pub struct InMemoryDynamicContributionBackend {
    /// Ordered operations accepted by this backend.
    pub operations: Mutex<Vec<String>>,
}

impl InMemoryDynamicContributionBackend {
    fn record(&self, operation: impl Into<String>) {
        self.operations
            .lock()
            .expect("in-memory contribution backend poisoned")
            .push(operation.into());
    }

    /// Ordered accepted operation labels.
    pub fn operations(&self) -> Vec<String> {
        self.operations
            .lock()
            .expect("in-memory contribution backend poisoned")
            .clone()
    }
}

impl NativeDynamicContributionBackend for InMemoryDynamicContributionBackend {
    fn slot_kind(&self, _name: &str) -> Option<String> {
        None
    }

    fn register_slot(
        &self,
        options: Value,
        _component_token: &str,
    ) -> Result<ContributionDisposer, String> {
        let name = options
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.record(format!("slot:{name}"));
        Ok(Box::new(|| {}))
    }

    fn register_factory(
        &self,
        options: Value,
        _component_token: &str,
    ) -> Result<ContributionDisposer, String> {
        let name = options
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.record(format!("factory:{name}"));
        Ok(Box::new(|| {}))
    }

    fn override_theme_tokens(
        &self,
        source: &str,
        _tokens: Value,
    ) -> Result<ContributionDisposer, String> {
        self.record(format!("theme:{source}"));
        Ok(Box::new(|| {}))
    }

    fn provide_service(&self, name: &str, _value: Value) -> Result<ContributionDisposer, String> {
        self.record(format!("provide:{name}"));
        Ok(Box::new(|| {}))
    }
}

type Completion = tokio::sync::watch::Receiver<Option<Result<(), CordisErrorDetails>>>;

struct NodeFiber {
    inject: Vec<String>,
    completion: Completion,
    plugin: NodePreparedPlugin,
    activation_id: String,
    disposers: Mutex<Vec<ContributionDisposer>>,
    disposed: AtomicBool,
}

#[async_trait]
impl DynamicFiber for NodeFiber {
    async fn await_activation(&self) -> Result<(), CordisErrorDetails> {
        let mut receiver = self.completion.clone();
        let _ = receiver.wait_for(Option::is_some).await;
        receiver.borrow().clone().unwrap_or(Ok(()))
    }

    fn inject_names(&self) -> Vec<String> {
        self.inject.clone()
    }

    async fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Err(error) = self.plugin.dispose_activation(&self.activation_id).await {
            tracing::error!(
                "[cordis-client-runner] disposing JS activation {} failed: {}",
                self.activation_id,
                error.message
            );
        }
        let disposers = {
            self.disposers
                .lock()
                .expect("node fiber disposers poisoned")
                .drain(..)
                .collect::<Vec<_>>()
        };
        for disposer in disposers.into_iter().rev() {
            disposer();
        }
    }
}

struct EntryRecord {
    fiber: Arc<NodeFiber>,
}

/// Loader/module backend executing `NodePreparedPlugin` activations.
pub struct NodeDynamicRuntimeBackend {
    contributions: Arc<dyn NativeDynamicContributionBackend>,
    modules: Mutex<HashMap<String, DynamicModuleRegistration>>,
    entries: Mutex<HashMap<String, EntryRecord>>,
    next_entry: AtomicUsize,
}

impl NodeDynamicRuntimeBackend {
    pub fn new(contributions: Arc<dyn NativeDynamicContributionBackend>) -> Self {
        Self {
            contributions,
            modules: Mutex::new(HashMap::new()),
            entries: Mutex::new(HashMap::new()),
            next_entry: AtomicUsize::new(1),
        }
    }

    async fn activate(
        contributions: Arc<dyn NativeDynamicContributionBackend>,
        registration: DynamicModuleRegistration,
        fiber: Arc<NodeFiber>,
        completion: tokio::sync::watch::Sender<Option<Result<(), CordisErrorDetails>>>,
    ) {
        let result = Self::activate_inner(contributions, registration, fiber.clone()).await;
        if result.is_ok() {
            let _ = completion.send(Some(Ok(())));
        } else {
            let error = result
                .err()
                .unwrap_or_else(|| CordisErrorDetails::new("unknown activation failure"));
            let _ = completion.send(Some(Err(error)));
        }
    }

    async fn activate_inner(
        contributions: Arc<dyn NativeDynamicContributionBackend>,
        registration: DynamicModuleRegistration,
        fiber: Arc<NodeFiber>,
    ) -> Result<(), CordisErrorDetails> {
        let plugin = registration
            .plugin
            .as_any()
            .downcast_ref::<NodePreparedPlugin>()
            .cloned()
            .ok_or_else(|| {
                CordisErrorDetails::new(
                    "NodeDynamicRuntimeBackend can only mount plugins prepared by NodeClientHalfEvaluator",
                )
            })?;
        let report = plugin
            .apply(
                fiber.activation_id.clone(),
                Value::Null,
                Value::Object(serde_json::Map::new()),
            )
            .await?;
        let guard = DynamicCordisGuard::new(
            registration.pkg.clone(),
            registration.plugin.inject_names(),
            registration.ledger.clone(),
            registration.hooks.clone(),
        );
        let mut by_component = HashMap::<String, ContributionDisposer>::new();
        let mut theme_disposers = HashMap::<String, ContributionDisposer>::new();
        let mut service_disposers = HashMap::<String, ContributionDisposer>::new();
        let operations = report.operations.as_array().cloned().unwrap_or_default();
        for operation in operations {
            let operation_type = operation.get("type").and_then(Value::as_str).unwrap_or("");
            match operation_type {
                "registerSlot" | "registerFactory" => {
                    let factory = operation_type == "registerFactory";
                    let options = operation.get("options").cloned().unwrap_or(Value::Null);
                    let component_token = operation
                        .get("componentToken")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let slot_name = options.get("name").and_then(Value::as_str).unwrap_or("");
                    let kind = contributions.slot_kind(slot_name);
                    let prepared = guard
                        .prepare_slot_registration(factory, &options, kind.as_deref())
                        .map_err(|rejection| CordisErrorDetails::new(rejection.message))?;
                    let disposer = if factory {
                        contributions
                            .register_factory(prepared.rewritten_options.clone(), &component_token)
                    } else {
                        contributions
                            .register_slot(prepared.rewritten_options.clone(), &component_token)
                    }
                    .map_err(CordisErrorDetails::new)?;
                    let numeric_identity = component_token
                        .rsplit('-')
                        .next()
                        .and_then(|part| part.parse::<u64>().ok())
                        .unwrap_or_default();
                    guard.accepted_slot_registration(prepared, numeric_identity);
                    by_component.insert(component_token, disposer);
                }
                "disposeSlot" | "disposeFactory" => {
                    if let Some(token) = operation.get("componentToken").and_then(Value::as_str) {
                        if let Some(disposer) = by_component.remove(token) {
                            disposer();
                        }
                    }
                }
                "overrideThemeTokens" => {
                    let source = guard
                        .prepare_theme_override(
                            operation
                                .get("sourceIsObject")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            operation
                                .get("tokensPresent")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        )
                        .map_err(|rejection| CordisErrorDetails::new(rejection.message))?;
                    let tokens = operation.get("tokens").cloned().unwrap_or(Value::Null);
                    let token = operation
                        .get("themeToken")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let disposer = contributions
                        .override_theme_tokens(&source, tokens)
                        .map_err(CordisErrorDetails::new)?;
                    theme_disposers.insert(token, disposer);
                }
                "removeThemeTokens" => {
                    if let Some(token) = operation.get("themeToken").and_then(Value::as_str) {
                        if let Some(disposer) = theme_disposers.remove(token) {
                            disposer();
                        }
                    }
                }
                "provideService" => {
                    let name = operation.get("name").and_then(Value::as_str).unwrap_or("");
                    let value = operation.get("value").cloned().unwrap_or(Value::Null);
                    let token = operation
                        .get("serviceToken")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let disposer = contributions
                        .provide_service(name, value)
                        .map_err(CordisErrorDetails::new)?;
                    service_disposers.insert(token, disposer);
                }
                "unprovideService" => {
                    if let Some(token) = operation.get("serviceToken").and_then(Value::as_str) {
                        if let Some(disposer) = service_disposers.remove(token) {
                            disposer();
                        }
                    }
                }
                _ => {}
            }
        }
        fiber
            .disposers
            .lock()
            .expect("node fiber disposers poisoned")
            .extend(
                by_component
                    .into_values()
                    .chain(theme_disposers.into_values())
                    .chain(service_disposers.into_values()),
            );
        Ok(())
    }
}

#[async_trait]
impl DynamicRuntimeBackend for NodeDynamicRuntimeBackend {
    fn invalidate_module(&self, module_id: &str) {
        self.modules
            .lock()
            .expect("node runtime modules poisoned")
            .remove(module_id);
    }

    fn has_module_loader_sink(&self) -> bool {
        true
    }

    fn register_module(
        &self,
        module_id: &str,
        registration: DynamicModuleRegistration,
    ) -> Result<(), String> {
        let mut modules = self.modules.lock().expect("node runtime modules poisoned");
        if modules.contains_key(module_id) {
            return Err(format!("module factory {module_id} is already registered"));
        }
        modules.insert(module_id.to_owned(), registration);
        Ok(())
    }

    async fn create_entry(&self, module_id: &str) -> Result<String, String> {
        let registration = self
            .modules
            .lock()
            .expect("node runtime modules poisoned")
            .get(module_id)
            .cloned()
            .ok_or_else(|| format!("no factory for {module_id}"))?;
        let entry_id = format!("entry-{}", self.next_entry.fetch_add(1, Ordering::Relaxed));
        let (sender, receiver) = tokio::sync::watch::channel(None);
        let plugin = registration
            .plugin
            .as_any()
            .downcast_ref::<NodePreparedPlugin>()
            .cloned()
            .ok_or_else(|| {
                "NodeDynamicRuntimeBackend can only mount plugins prepared by NodeClientHalfEvaluator".to_owned()
            })?;
        let fiber = Arc::new(NodeFiber {
            inject: registration.plugin.inject_names(),
            completion: receiver,
            plugin,
            activation_id: entry_id.clone(),
            disposers: Mutex::new(Vec::new()),
            disposed: AtomicBool::new(false),
        });
        self.entries
            .lock()
            .expect("node runtime entries poisoned")
            .insert(
                entry_id.clone(),
                EntryRecord {
                    fiber: fiber.clone(),
                },
            );
        tokio::spawn(Self::activate(
            self.contributions.clone(),
            registration,
            fiber,
            sender,
        ));
        Ok(entry_id)
    }

    fn resolve_fiber(&self, entry_id: &str) -> Option<Arc<dyn DynamicFiber>> {
        self.entries
            .lock()
            .expect("node runtime entries poisoned")
            .get(entry_id)
            .map(|entry| entry.fiber.clone() as Arc<dyn DynamicFiber>)
    }

    fn remove_entry(&self, entry_id: &str) {
        self.entries
            .lock()
            .expect("node runtime entries poisoned")
            .remove(entry_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u096b::evaluator::{ClientHalfEvaluator, DynamicCordisClosureEnv};
    use crate::units::u096b::node_evaluator::{
        NodeClientHalfEvaluator, NodeDynamicEvaluatorConfig,
    };
    use crate::units::u096c::runtime::DynamicGuardHooks;
    use crate::units::u096c::wire::{
        CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
        DynamicCordisPackage, SessionId,
    };

    #[tokio::test]
    async fn node_backend_activates_buffered_legacy_contributions() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let evaluator = NodeClientHalfEvaluator::new(NodeDynamicEvaluatorConfig::default());
        let prepared = evaluator
            .evaluate(
                CordisDynamicPluginId::new("p"),
                r#"return {
                    name: 'legacy',
                    inject: ['slots', 'theme'],
                    apply(ctx) {
                        const removeSlot = ctx.slots.register({ name: 'chat.header', key: 'self' }, {})
                        const removeTheme = ctx.theme.overrideTokens('mine', { '--x': { light: 'a', dark: 'b' } })
                        ctx.provide('legacyService', { answer: 42 })
                        removeSlot()
                        removeTheme()
                    }
                }"#
                .to_owned(),
                DynamicCordisClosureEnv {
                    invoke: Arc::new(|_method, _args| Box::pin(async { Ok(Value::Null) })),
                    note_error: Arc::new(|_| {}),
                    styles: crate::units::u096b::evaluator::DynamicCordisStyles::new(
                        CordisDynamicPluginId::new("p"),
                    ),
                },
            )
            .await
            .expect("legacy plugin must evaluate");
        let contributions = Arc::new(InMemoryDynamicContributionBackend::default());
        let backend = NodeDynamicRuntimeBackend::new(contributions.clone());
        let registration = DynamicModuleRegistration {
            plugin: prepared,
            pkg: DynamicCordisPackage {
                plugin_id: CordisDynamicPluginId::new("p"),
                package_id: CordisDynamicPackageId::new("pkg"),
                plugin_run_id: CordisDynamicPluginRunId::new("run"),
                name: "legacy".to_owned(),
            },
            agent_id: SessionId::new("agent"),
            ledger: Arc::new(Mutex::new(Vec::new())),
            hooks: DynamicGuardHooks::new(Arc::new(|_| {}), Arc::new(|| 0), Arc::new(|_| {})),
        };
        backend
            .register_module("dyn/p", registration)
            .expect("module registration");
        let entry = backend.create_entry("dyn/p").await.expect("entry");
        let fiber = backend.resolve_fiber(&entry).expect("fiber");
        fiber.await_activation().await.expect("activation");
        assert_eq!(
            contributions.operations(),
            vec![
                "slot:chat.header".to_owned(),
                "theme:p.pkg".to_owned(),
                "provide:legacyService".to_owned()
            ]
        );
        fiber.dispose().await;
    }
}
