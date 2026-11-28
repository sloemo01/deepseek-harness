use super::{NativeFactory, Registry};
use dsh_cordis::{Context, Plugin, Runtime, js_bridge::{EvalScope, JsBridge}};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde_json::Value,
};
use dsh_preset_agent_preset::units::u102a as declaration;
use dsh_preset_agent_preset_registry::units::u103b::{
    self as presets, PresetMounter, RegistryPlugin,
};
use dsh_preset_persona::units::u103b as persona;
use std::sync::Arc;

struct PresetRegistryFactory(Arc<dyn PresetMounter>);

impl NativeFactory for PresetRegistryFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let default = config["default"]
            .as_str()
            .ok_or_else(|| anyhow!("agent preset registry requires a default preset id"))?;
        let selected = match &config["selectedDefault"] {
            Value::Null => None,
            Value::String(value) => Some(value.clone()),
            _ => {
                return Err(anyhow!(
                    "agent preset registry selectedDefault must be a string"
                ));
            }
        };
        Ok(Arc::new(RegistryPlugin(Arc::new(presets::Registry::new(
            self.0.clone(),
            default.to_owned(),
            selected,
        )))))
    }
}

/// Register declaration factories that need no launch-process implementation.
///
/// These rows may appear inside declarative preset documents even when the
/// preset registry itself is supplied later by the runtime owner.
pub fn register_preset_declarations(registry: &mut Registry) {
    registry.register_default(
        "@deepseek-ai/dsh-agent-preset",
        Arc::new(declaration::Factory::default()),
    );
    registry.register_default(
        "@deepseek-ai/dsh-persona",
        Arc::new(persona::Factory::default()),
    );
}

/// Native factories take precedence over the legacy module resolver for these rows.
pub fn register_presets(registry: &mut Registry, mounter: Arc<dyn PresetMounter>) -> Result<()> {
    registry.register(
        "@deepseek-ai/dsh-agent-preset-registry",
        Arc::new(PresetRegistryFactory(mounter)),
    )?;
    register_preset_declarations(registry);
    Ok(())
}


/// Seeds a scoped preset runtime with the service implementations visible to
/// the registry activation. Values are shared `Arc`s, not payload copies; the
/// child runtime's service map itself is private, so services mounted by the
/// preset cannot leak into the host realm.
struct ServiceSnapshotProvider(
    Vec<(std::borrow::Cow<'static, str>, Arc<dyn std::any::Any + Send + Sync>)>,
);

#[async_trait]
impl Plugin for ServiceSnapshotProvider {
    fn name(&self) -> &'static str {
        "agent-preset/service-snapshot"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        for (key, value) in &self.0 {
            // The Loader's own bridge provider is mounted before this provider;
            // preserving it avoids a false ServiceOccupied error while all host
            // services become visible to preset consumers.
            if ctx.has(key.as_ref()) {
                continue;
            }
            ctx.provide_erased(key.clone(), value.clone())?;
        }
        Ok(())
    }
}

fn assign_entry_ids(rows: &mut [Value], preset: &str, path: &mut Vec<usize>) {
    for (index, row) in rows.iter_mut().enumerate() {
        path.push(index + 1);
        let generated = format!(
            "{preset}:{}",
            path.iter().map(usize::to_string).collect::<Vec<_>>().join(".")
        );
        if let Some(object) = row.as_object_mut() {
            let needs_generated_id = match object.get("id") {
                None => true,
                Some(Value::String(id)) => id.is_empty(),
                _ => false,
            };
            if needs_generated_id {
                object.insert("id".to_owned(), Value::String(generated));
            }
            if object.get("group").and_then(Value::as_bool) == Some(true) {
                if let Some(children) = object
                    .get_mut("config")
                    .and_then(Value::as_array_mut)
                {
                    assign_entry_ids(children, preset, path);
                }
            }
        }
        path.pop();
    }
}

/// Prepare declarative preset rows for the Rust flat activation engine.
///
/// The TypeScript EntryTree accepts omitted ids and generates stable tree
/// keys. The Rust activation engine requires an id for diagnostics, so the
/// production mounter derives deterministic path ids inside the preset
/// namespace. Existing explicit ids are authoritative and duplicates remain
/// loader errors.
pub fn prepare_preset_entries(preset: &str, plugins: &Value) -> Result<Vec<Value>> {
    let mut rows = plugins
        .as_array()
        .cloned()
        .ok_or_else(|| anyhow!("the composition must be a top-level list of plugin rows"))?;
    assign_entry_ids(&mut rows, preset, &mut Vec::new());
    Ok(rows)
}

/// Native scoped Loader mounter used by production boot.
pub struct LoaderPresetMounter {
    registry: super::Registry,
    bridge: Arc<dyn JsBridge>,
    base_scope: EvalScope,
}

impl LoaderPresetMounter {
    pub fn new(
        registry: super::Registry,
        bridge: Arc<dyn JsBridge>,
        base_scope: EvalScope,
    ) -> Self {
        Self {
            registry,
            bridge,
            base_scope,
        }
    }
}

struct LoaderMountedPreset {
    runtime: std::sync::Mutex<Option<Runtime>>,
    diagnostics: Vec<String>,
}

impl LoaderMountedPreset {
    fn new(booted: dsh_vendor_loader::units::u101b::Booted) -> Self {
        let diagnostics = booted
            .warnings
            .iter()
            .map(|warning| {
                let detail = warning
                    .message
                    .strip_prefix("missing required services: ")
                    .map_or_else(
                        || warning.message.clone(),
                        |missing| format!("waiting for {missing}"),
                    );
                format!("{} ({}): {detail}", warning.id, warning.name)
            })
            .collect();
        Self {
            runtime: std::sync::Mutex::new(Some(booted.runtime)),
            diagnostics,
        }
    }
}

#[async_trait]
impl presets::MountedPreset for LoaderMountedPreset {
    async fn diagnostic(&self) -> Option<String> {
        (!self.diagnostics.is_empty()).then(|| self.diagnostics.join("\n"))
    }

    fn bind(&self, _agent: &Context) -> Result<()> {
        // Scope parentage is owned by the registry so that replacement and
        // inheritance share one exact-revision ledger. The mounted runtime is
        // already independent; no per-agent activation is copied.
        Ok(())
    }

    async fn dispose(&self) {
        let runtime = self.runtime.lock().unwrap().take();
        if let Some(runtime) = runtime {
            runtime.shutdown().await;
        }
    }

    fn service(&self, key: &str) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
        self.runtime
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|runtime| runtime.get_erased(key))
    }

    fn leaked_services(&self) -> Vec<String> {
        // Child runtimes have a private service map. Host services are copied
        // into the map as immutable Arc references; preset-owned services never
        // write back into the host map, so a root-realm leak is impossible in
        // this runtime model.
        Vec::new()
    }
}

#[async_trait]
impl PresetMounter for LoaderPresetMounter {
    async fn mount(
        &self,
        ctx: &Context,
        definition: &presets::Definition,
    ) -> Result<Arc<dyn presets::MountedPreset>> {
        let snapshot = ServiceSnapshotProvider(ctx.erased_service_snapshot());
        let rows = prepare_preset_entries(&definition.id, &definition.plugins)?;
        let booted = dsh_vendor_loader::units::u101b::activate_with(
            rows,
            &self.registry,
            self.bridge.clone(),
            self.base_scope.clone(),
            &[],
            &[&snapshot],
        )
        .await?;
        let failed = booted
            .warnings
            .iter()
            .filter(|warning| !warning.message.starts_with("missing required services: "))
            .map(|warning| format!("{} ({}): {}", warning.id, warning.name, warning.message))
            .collect::<Vec<_>>();
        if !failed.is_empty() {
            let mut runtime = Some(booted.runtime);
            if let Some(runtime) = runtime.take() {
                runtime.shutdown().await;
            }
            return Err(anyhow!(failed.join("\n")));
        }
        Ok(Arc::new(LoaderMountedPreset::new(booted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::{
        Context, Runtime,
        js_bridge::{DisabledJsBridge, EvalScope},
    };
    use dsh_prelude::{async_trait, futures::executor::block_on, serde_json::json};
    use dsh_vendor_loader::units::u101b::activate;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Mount(AtomicUsize);

    #[async_trait]
    impl presets::MountedPreset for Mount {
        async fn diagnostic(&self) -> Option<String> {
            None
        }
        fn bind(&self, _: &Context) -> Result<()> {
            Ok(())
        }
        async fn dispose(&self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    struct Mounter(Arc<Mount>);

    #[async_trait]
    impl PresetMounter for Mounter {
        async fn mount(
            &self,
            _: &Context,
            definition: &presets::Definition,
        ) -> Result<Arc<dyn presets::MountedPreset>> {
            assert_eq!(definition.plugins[0]["disabled"]["__jsExpr"], "false");
            Ok(self.0.clone())
        }
    }

    struct Agent(Arc<presets::Registry>);

    #[async_trait]
    impl Plugin for Agent {
        fn name(&self) -> &'static str {
            "agent"
        }
        async fn apply(&self, ctx: &Context) -> Result<()> {
            assert_eq!(self.0.bind(None, ctx).await?, "standard");
            Ok(())
        }
    }

    #[test]
    fn declarative_preset_retains_mounted_revision_and_defers_child_expression() {
        block_on(async {
            let mount = Arc::new(Mount::default());
            let mut registry = Registry::default();
            register_presets(&mut registry, Arc::new(Mounter(mount.clone()))).unwrap();
            let entries = vec![
                json!({"id":"definition", "name":"@deepseek-ai/dsh-agent-preset",
                    "config":{"id":"standard","plugins":[{"name":"child", "disabled":{"__jsExpr":"false"}}]}}),
                json!({"id":"registry", "name":"@deepseek-ai/dsh-agent-preset-registry","config":{"default":"standard"}}),
            ];
            let loaded = activate(
                entries,
                &registry,
                Arc::new(DisabledJsBridge::default()),
                EvalScope::default(),
                &["definition".to_owned()],
            )
            .await
            .unwrap();
            let presets = loaded
                .runtime
                .get::<presets::Registry>(presets::SERVICE)
                .unwrap();
            assert!(presets.roster().await[0].is_default);
            assert!(
                presets
                    .document("standard")
                    .unwrap()
                    .content
                    .contains("!!js")
            );
            let mut agent = Runtime::new();
            agent.mount(&Agent(presets.clone())).await.unwrap();
            loaded.runtime.shutdown().await;
            assert!(presets.roster().await.is_empty());
            assert_eq!(mount.0.load(Ordering::Relaxed), 0);
            agent.shutdown().await;
            assert_eq!(mount.0.load(Ordering::Relaxed), 1);
        });
    }
}
