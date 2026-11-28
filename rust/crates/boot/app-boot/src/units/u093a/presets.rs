use super::{NativeFactory, Registry};
use dsh_cordis::Plugin;
use dsh_prelude::{
    anyhow::{Result, anyhow},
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
        async fn bind(&self, _: &Context) -> Result<()> {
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
