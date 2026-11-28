//! Rust port of `packages/subagent/subagent-spawn-in-process` (unit `u036b`).
//!
//! The in-process SPAWN subagent backend: registers a provider on the subagent
//! registry that runs each child as a fresh child agent on the same cordis
//! context (its own session, own system prompt, zero parent context). It is the
//! cheapest transport, reusing the agent factory's quiescent teardown.
//!
//! The provider itself is data: child creation, depth stamping, cancellation,
//! structured-output capture, and teardown belong to the cross-lane subagent
//! runtime's local-activation machinery. This unit implements the complete
//! plugin contract — export shape, config schema, capability advertisement,
//! fresh-child preparation, and registration/disposal semantics — behind a
//! narrow registry facade because `ctx.subagents` is cross-lane.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Plugin export name (`export const name`).
pub const PLUGIN_NAME: &str = "subagent-spawn-in-process";

/// Injected services (`export const inject`). `tools` is deliberately not
/// injected: the child factory already provides it during setup, and adding it
/// here would unnecessarily change this provider's apply timing.
pub const INJECT: [&str; 1] = ["subagents"];

/// Default provider name on the subagent registry.
pub const DEFAULT_PROVIDER_NAME: &str = "spawn";

fn default_provider_name() -> String {
    DEFAULT_PROVIDER_NAME.to_string()
}

/// Plugin configuration: the registry name to register the provider under.
///
/// Mirrors the schemastery schema `z.object({ providerName: z.string().default('spawn') })`:
/// an omitted `providerName` resolves to `spawn`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Config {
    /// Provider name on the subagent registry (default `spawn`).
    #[serde(rename = "providerName", default = "default_provider_name")]
    pub provider_name: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            provider_name: default_provider_name(),
        }
    }
}

/// Parse plugin config exactly as the schemastery object schema does: unknown
/// keys are stripped, an omitted `providerName` defaults to `spawn`, a present
/// non-string `providerName` or a non-object config is a validation error.
pub fn parse_config(value: &Value) -> Result<Config, String> {
    let object = match value {
        Value::Object(object) => object,
        Value::Null => return Err("Required".to_string()),
        _ => return Err("Expected object".to_string()),
    };
    let provider_name = match object.get("providerName") {
        None | Some(Value::Null) => default_provider_name(),
        Some(Value::String(name)) => name.clone(),
        Some(_) => return Err("Expected string".to_string()),
    };
    Ok(Config { provider_name })
}

/// Serialize a resolved config back to its wire shape, as the runtime passes it.
pub fn config_json(config: &Config) -> Value {
    let mut object = Map::new();
    object.insert(
        "providerName".to_string(),
        Value::String(config.provider_name.clone()),
    );
    Value::Object(object)
}

/// Start-time options supported by a registered backend, mirroring
/// `SubagentCapabilities` from `@deepseek-ai/dsh-subagent`. The manager checks
/// every requested option before preparing a local child or starting an
/// external execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentCapabilities {
    /// Supports merged per-child agent option overrides.
    #[serde(rename = "agentOptions")]
    pub agent_options: bool,
    /// Supports selecting a preset independently of the parent's composition.
    #[serde(rename = "agentPreset")]
    pub agent_preset: bool,
    /// Supports the scoped structured-output runtime.
    #[serde(rename = "outputSchema")]
    pub output_schema: bool,
    /// Supports enforcing a recursion cap (the provider constructs the child).
    #[serde(rename = "depthLimit")]
    pub depth_limit: bool,
}

/// The spawn provider supports every start-time capability: `depthLimit` (it
/// constructs the child, so it can enforce a recursion cap), `outputSchema`
/// (the scoped structured runtime), `agentOptions` (merged over the parent
/// route). The selected preset owns persona and tool composition.
pub const SPAWN_CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
    agent_options: true,
    agent_preset: true,
    output_schema: true,
    depth_limit: true,
};

/// A provider's detached contribution to one continuable child's creation,
/// mirroring `ContinuableCreateSpec` from `@deepseek-ai/dsh-subagent`. This is
/// DATA, never a capability: the continuation manager owns the child's whole
/// lifecycle after preparation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContinuableCreateSpec {
    /// Unmodified completed-turn prefix of the parent's log, contiguous from
    /// seq 0 with lossless JSON and balanced steps and turns; absent for a
    /// fresh child. Session events are cross-lane durable JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<Vec<Value>>,
}

/// The spawn provider. A spawned child starts fresh — it never sees the parent
/// conversation — so it contributes no seed and declares no `start` method:
/// the presence of continuable preparation selects local activation execution
/// in the subagent runtime.
#[derive(Clone, Debug)]
pub struct SpawnInProcessProvider {
    /// Unique registry name (e.g. `spawn`).
    name: String,
}

impl SpawnInProcessProvider {
    /// Create the provider registered under `name`.
    pub fn new(name: impl Into<String>) -> Self {
        SpawnInProcessProvider { name: name.into() }
    }

    /// Unique registry name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The start-time features this provider supports.
    pub fn capabilities(&self) -> SubagentCapabilities {
        SPAWN_CAPABILITIES
    }

    /// Whether the child sees the parent's completed-turn prefix. A spawned
    /// child starts fresh, so this is always `false`. Descriptive, not a
    /// service-validated start capability: the model-facing tool derives
    /// truthful wording from it.
    pub fn inherits_parent_context(&self) -> bool {
        false
    }

    /// The provider has no static provider/model route: its route derives from
    /// the parent, so consumers merge tool/model overrides over the parent
    /// route directly.
    pub fn agent_route_defaults(&self) -> Option<(String, String)> {
        None
    }

    /// Contribute the detached creation inputs for one continuable child. A
    /// spawned child starts fresh, so it contributes no seed; the continuation
    /// manager owns every later operation on it.
    pub async fn prepare_continuable(&self) -> ContinuableCreateSpec {
        ContinuableCreateSpec { seed: None }
    }

    /// The provider advertises continuable creation, so local activation
    /// execution owns the child; it never executes through `start` and does
    /// not accept subsequent messages through a run handle.
    pub fn has_start(&self) -> bool {
        false
    }
}

/// Narrow facade of the subagent provider registry (`ctx.subagents`). The
/// cross-lane runtime implements it; registration contributions prove disposal
/// by unregistering exactly the registered provider.
pub trait SubagentProviderRegistry: Send + Sync {
    /// Register the provider under its name, replacing any same-named entry.
    fn register_provider(&self, provider: SpawnInProcessProvider);

    /// Remove the provider registered under `name`, if still present.
    fn unregister_provider(&self, name: &str);

    /// Look up a registered provider by name.
    fn provider(&self, name: &str) -> Option<SpawnInProcessProvider>;
}

/// The registration fiber handle returned by [`apply`]. Disposing it
/// unregisters the provider — the HMR-safety contract. Disposal is idempotent.
pub struct ProviderFiber {
    registry: Arc<dyn SubagentProviderRegistry>,
    provider_name: String,
    disposed: AtomicBool,
}

impl ProviderFiber {
    /// Unregister the provider exactly once; later calls are no-ops.
    pub fn dispose(&self) {
        if !self.disposed.swap(true, Ordering::SeqCst) {
            self.registry.unregister_provider(&self.provider_name);
        }
    }

    /// Whether this fiber has been disposed.
    pub fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }
}

impl Drop for ProviderFiber {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// The plugin apply: register the spawn provider on the subagent registry
/// under the configured name. The returned fiber owns the registration;
/// disposing it unregisters the provider, mirroring the cordis effect that
/// disposes the `registerProvider` handle with the plugin fiber.
pub fn apply(registry: Arc<dyn SubagentProviderRegistry>, config: &Config) -> ProviderFiber {
    registry.register_provider(SpawnInProcessProvider::new(config.provider_name.clone()));
    ProviderFiber {
        registry,
        provider_name: config.provider_name.clone(),
        disposed: AtomicBool::new(false),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;
    use dsh_prelude::serde_json::json;

    /// In-memory registry test double.
    #[derive(Default)]
    struct MemoryRegistry {
        providers: Mutex<HashMap<String, SpawnInProcessProvider>>,
    }

    impl SubagentProviderRegistry for MemoryRegistry {
        fn register_provider(&self, provider: SpawnInProcessProvider) {
            self.providers
                .lock()
                .expect("registry lock")
                .insert(provider.name().to_string(), provider);
        }

        fn unregister_provider(&self, name: &str) {
            self.providers.lock().expect("registry lock").remove(name);
        }

        fn provider(&self, name: &str) -> Option<SpawnInProcessProvider> {
            self.providers
                .lock()
                .expect("registry lock")
                .get(name)
                .cloned()
        }
    }

    #[test]
    fn export_shape_matches_the_namespace_plugin() {
        assert_eq!(PLUGIN_NAME, "subagent-spawn-in-process");
        assert_eq!(INJECT, ["subagents"]);
    }

    #[test]
    fn config_defaults_provider_name_to_spawn() {
        assert_eq!(Config::default().provider_name, "spawn");
        let parsed = parse_config(&json!({})).expect("empty object parses");
        assert_eq!(parsed.provider_name, "spawn");
    }

    #[test]
    fn config_parse_strips_unknown_keys_and_keeps_explicit_names() {
        let parsed = parse_config(&json!({"providerName": "custom", "extra": 1}))
            .expect("extra keys are stripped");
        assert_eq!(parsed.provider_name, "custom");
        assert_eq!(config_json(&parsed), json!({"providerName": "custom"}));
    }

    #[test]
    fn config_parse_rejects_wrong_types() {
        assert!(parse_config(&json!({"providerName": 42})).is_err());
        assert!(parse_config(&json!("not an object")).is_err());
        assert!(parse_config(&Value::Null).is_err());
    }

    #[test]
    fn provider_advertises_every_start_time_capability() {
        let provider = SpawnInProcessProvider::new("spawn");
        assert_eq!(
            provider.capabilities(),
            SubagentCapabilities {
                agent_options: true,
                agent_preset: true,
                output_schema: true,
                depth_limit: true,
            }
        );
        // The capability map serializes with the seam's exact field names.
        assert_eq!(
            dsh_prelude::serde_json::to_value(provider.capabilities()).expect("serializes"),
            json!({
                "agentOptions": true,
                "agentPreset": true,
                "outputSchema": true,
                "depthLimit": true,
            })
        );
    }

    #[test]
    fn spawned_child_never_inherits_parent_context() {
        let provider = SpawnInProcessProvider::new("spawn");
        assert!(!provider.inherits_parent_context());
        assert!(provider.agent_route_defaults().is_none());
        assert!(!provider.has_start());
    }

    #[test]
    fn prepare_continuable_contributes_no_seed() {
        let provider = SpawnInProcessProvider::new("spawn");
        let spec = dsh_prelude::futures::executor::block_on(provider.prepare_continuable());
        assert!(spec.seed.is_none());
        assert_eq!(
            dsh_prelude::serde_json::to_value(&spec).expect("serializes"),
            json!({})
        );
    }

    #[test]
    fn apply_registers_under_the_configured_name() {
        let registry = Arc::new(MemoryRegistry::default());
        let fiber = apply(
            registry.clone(),
            &Config {
                provider_name: "spawn".to_string(),
            },
        );
        let provider = registry.provider("spawn").expect("registered");
        assert_eq!(provider.name(), "spawn");
        assert!(!fiber.is_disposed());
    }

    #[test]
    fn disposing_the_fiber_unregisters_the_provider() {
        let registry = Arc::new(MemoryRegistry::default());
        let fiber = apply(registry.clone(), &Config::default());
        assert!(registry.provider("spawn").is_some());
        fiber.dispose();
        assert!(registry.provider("spawn").is_none());
        assert!(fiber.is_disposed());
        // Disposal is idempotent.
        fiber.dispose();
        assert!(registry.provider("spawn").is_none());
    }

    #[test]
    fn dropping_the_fiber_unregisters_the_provider() {
        let registry = Arc::new(MemoryRegistry::default());
        {
            let _fiber = apply(registry.clone(), &Config::default());
            assert!(registry.provider("spawn").is_some());
        }
        assert!(registry.provider("spawn").is_none());
    }

    #[test]
    fn custom_provider_names_register_and_unregister_exactly() {
        let registry = Arc::new(MemoryRegistry::default());
        let fiber = apply(
            registry.clone(),
            &Config {
                provider_name: "spawn-custom".to_string(),
            },
        );
        assert!(registry.provider("spawn-custom").is_some());
        assert!(registry.provider("spawn").is_none());
        fiber.dispose();
        assert!(registry.provider("spawn-custom").is_none());
    }
}
