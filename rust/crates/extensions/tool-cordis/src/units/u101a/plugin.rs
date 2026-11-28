//! Cordis plugin rows for process-global providers and the per-session tool.

use super::config::ConfigSchemaProjectorFactory;
use super::facades::{
    CordisInspectFacade, CordisInspectHandle, CordisToolsHandle, RegistrationDisposer,
};
use super::providers::{
    HostCordisInspectProviderRegistration, HostInspectProviderDeps, host_inspect_providers,
};
use super::tool::CordisInspectTool;
use async_trait::async_trait;
use dsh_cordis::{Context, Plugin};
use dsh_prelude::anyhow::{Result, anyhow};
use std::sync::Arc;

pub const HOST_PLUGIN_NAME: &str = "cordis-inspect-providers";
pub const HOST_PLUGIN_INJECT: [&str; 2] = ["cordisInspect", "tools"];
pub const SESSION_PLUGIN_NAME: &str = "tool-cordis";
pub const SESSION_PLUGIN_INJECT: [&str; 2] = ["tools", "cordisInspect"];

/// Pure Host-runtime dependencies that the TypeScript module imports from app-boot.
///
/// They are constructor inputs because the app-boot lane is independently owned;
/// the plugin's Cordis injection surface remains exactly `cordisInspect` and `tools`.
pub struct HostProviderEnvironment {
    pub projector_factory: Arc<dyn ConfigSchemaProjectorFactory>,
    pub runtime_version: Arc<dyn Fn() -> String + Send + Sync>,
}

/// Owned registration group for the five process-global Host providers.
///
/// Disposal is newest-first, matching the LIFO order of the individual Cordis
/// effects in the TypeScript host row. Drop performs the same rollback if a
/// later activation step fails before the group is transferred into an effect.
pub struct HostProvidersRegistration {
    disposers: Vec<Box<dyn RegistrationDisposer>>,
}

impl std::fmt::Debug for HostProvidersRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostProvidersRegistration")
            .field("pending", &self.disposers.len())
            .finish()
    }
}

impl HostProvidersRegistration {
    pub fn dispose(&mut self) {
        while let Some(disposer) = self.disposers.pop() {
            disposer.dispose();
        }
    }
}

impl Drop for HostProvidersRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn rollback(disposers: &mut Vec<Box<dyn RegistrationDisposer>>) {
    while let Some(disposer) = disposers.pop() {
        disposer.dispose();
    }
}

/// Register providers in oracle order and roll back newest-first on failure.
pub fn register_host_providers(
    registry: &dyn CordisInspectFacade,
    providers: Vec<HostCordisInspectProviderRegistration>,
) -> Result<HostProvidersRegistration, String> {
    let mut disposers = Vec::new();
    for provider in providers {
        match registry.register(provider) {
            Ok(disposer) => disposers.push(disposer),
            Err(error) => {
                rollback(&mut disposers);
                return Err(error);
            }
        }
    }
    Ok(HostProvidersRegistration { disposers })
}

/// Host-plane registration of the first-party Cordis inspect providers.
pub struct CordisInspectProvidersPlugin {
    environment: Arc<HostProviderEnvironment>,
}

impl CordisInspectProvidersPlugin {
    pub fn new(environment: HostProviderEnvironment) -> Self {
        Self {
            environment: Arc::new(environment),
        }
    }
}

#[async_trait]
impl Plugin for CordisInspectProvidersPlugin {
    fn name(&self) -> &'static str {
        HOST_PLUGIN_NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let inspect = ctx
            .get::<CordisInspectHandle>("cordisInspect")
            .ok_or_else(|| anyhow!("{HOST_PLUGIN_NAME} requires injected service cordisInspect"))?;
        let tools = ctx
            .get::<CordisToolsHandle>("tools")
            .ok_or_else(|| anyhow!("{HOST_PLUGIN_NAME} requires injected service tools"))?;

        let loader_ctx = ctx.clone();
        let loader_lookup = Arc::new(move || {
            loader_ctx
                .get::<super::config::LiveLoaderHandle>("loader")
                .map(|handle| handle.0.clone())
        });
        let schema_tools = tools.0.clone();
        let deps = HostInspectProviderDeps {
            loader_lookup,
            projector_factory: self.environment.projector_factory.clone(),
            runtime_version: self.environment.runtime_version.clone(),
            tool_schemas: Arc::new(move |agent| schema_tools.schemas(agent)),
        };
        let providers = host_inspect_providers(deps);
        let registration = register_host_providers(inspect.0.as_ref(), providers)
            .map_err(|message| anyhow!("{message}"))?;
        ctx.effect(move || async move {
            let mut registration = registration;
            registration.dispose();
        })?;
        Ok(())
    }
}

/// Agent-scoped registration of the model-facing inspection tool.
pub struct ToolCordisPlugin;

impl ToolCordisPlugin {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for ToolCordisPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for ToolCordisPlugin {
    fn name(&self) -> &'static str {
        SESSION_PLUGIN_NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let tools = ctx
            .get::<CordisToolsHandle>("tools")
            .ok_or_else(|| anyhow!("{SESSION_PLUGIN_NAME} requires injected service tools"))?;
        let inspect = ctx
            .get::<CordisInspectHandle>("cordisInspect")
            .ok_or_else(|| {
                anyhow!("{SESSION_PLUGIN_NAME} requires injected service cordisInspect")
            })?;
        let registration = tools
            .register_cordis_inspect(CordisInspectTool::new(inspect.0.clone()))
            .map_err(|message| anyhow!("{message}"))?;
        ctx.effect(move || async move {
            registration.dispose();
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u101a::config::{
        AcceptsMissing, ConfigSchemaProjector, NativeConfigProjection, NativeConfigSchema,
        SharedConfigSchemaProjectorFactory,
    };
    use crate::units::u101a::errors::InspectQueryFailure;
    use crate::units::u101a::facades::{
        AbortSignal, AgentHandle, CordisInspectProviderView, CordisToolsFacade, InspectPlatform,
    };
    use async_trait::async_trait;
    use dsh_cordis::Runtime;
    use serde_json::{Map, Value};
    use std::sync::Mutex;

    struct Projector;

    #[async_trait]
    impl ConfigSchemaProjector for Projector {
        async fn project(
            &self,
            _native: &NativeConfigSchema,
            _prefix: &str,
        ) -> Result<NativeConfigProjection, String> {
            Ok(NativeConfigProjection {
                schema: Map::from_iter([("type".to_owned(), Value::String("object".to_owned()))]),
                definitions: Map::new(),
                accepts_missing: AcceptsMissing::Unknown,
                limitations: vec![],
            })
        }
    }

    struct InspectRegistry {
        providers: Arc<Mutex<Vec<String>>>,
    }

    struct InspectDisposer {
        providers: Arc<Mutex<Vec<String>>>,
        id: String,
    }

    impl RegistrationDisposer for InspectDisposer {
        fn dispose(self: Box<Self>) {
            let mut providers = self.providers.lock().unwrap();
            if let Some(position) = providers.iter().position(|id| id == &self.id) {
                providers.remove(position);
            }
        }
    }

    #[async_trait]
    impl CordisInspectFacade for InspectRegistry {
        fn register(
            &self,
            registration: HostCordisInspectProviderRegistration,
        ) -> Result<Box<dyn RegistrationDisposer>, String> {
            let id = registration.manifest.id;
            let mut providers = self.providers.lock().unwrap();
            if providers.contains(&id) {
                return Err(format!(
                    "Host Cordis inspect provider \"{id}\" is already registered"
                ));
            }
            providers.push(id.clone());
            drop(providers);
            Ok(Box::new(InspectDisposer {
                providers: self.providers.clone(),
                id,
            }))
        }

        fn list(&self) -> Vec<CordisInspectProviderView> {
            vec![]
        }

        async fn query(
            &self,
            _platform: InspectPlatform,
            _provider: &str,
            _method: &str,
            _input: Option<Value>,
            _agent: AgentHandle,
            _signal: AbortSignal,
        ) -> Result<Value, InspectQueryFailure> {
            unreachable!()
        }
    }

    struct ToolsRegistry {
        registered: Arc<Mutex<bool>>,
    }

    struct ToolDisposer {
        registered: Arc<Mutex<bool>>,
    }

    impl RegistrationDisposer for ToolDisposer {
        fn dispose(self: Box<Self>) {
            *self.registered.lock().unwrap() = false;
        }
    }

    impl CordisToolsFacade for ToolsRegistry {
        fn register_cordis_inspect(
            &self,
            _tool: CordisInspectTool,
        ) -> Result<Box<dyn RegistrationDisposer>, String> {
            *self.registered.lock().unwrap() = true;
            Ok(Box::new(ToolDisposer {
                registered: self.registered.clone(),
            }))
        }

        fn schemas(&self, _agent: &AgentHandle) -> Value {
            serde_json::json!([])
        }
    }

    struct Services {
        providers: Arc<Mutex<Vec<String>>>,
        tool_registered: Arc<Mutex<bool>>,
    }

    #[async_trait]
    impl Plugin for Services {
        fn name(&self) -> &'static str {
            "test-services"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide(
                "cordisInspect",
                Arc::new(CordisInspectHandle::new(Arc::new(InspectRegistry {
                    providers: self.providers.clone(),
                }))),
            )?;
            ctx.provide(
                "tools",
                Arc::new(CordisToolsHandle::new(Arc::new(ToolsRegistry {
                    registered: self.tool_registered.clone(),
                }))),
            )?;
            Ok(())
        }
    }

    fn environment() -> HostProviderEnvironment {
        HostProviderEnvironment {
            projector_factory: Arc::new(SharedConfigSchemaProjectorFactory::new(Arc::new(
                Projector,
            ))),
            runtime_version: Arc::new(|| "0.2.3-alpha.2".to_owned()),
        }
    }

    #[tokio::test]
    async fn host_plugin_registers_and_withdraws_first_party_providers() {
        let providers = Arc::new(Mutex::new(vec![]));
        let tool_registered = Arc::new(Mutex::new(false));
        let mut runtime = Runtime::new();
        runtime
            .mount(&Services {
                providers: providers.clone(),
                tool_registered,
            })
            .await
            .unwrap();
        runtime
            .mount(&CordisInspectProvidersPlugin::new(environment()))
            .await
            .unwrap();
        assert_eq!(
            providers.lock().unwrap().as_slice(),
            ["Service", "Event", "Config", "Runtime", "Tool"]
        );
        runtime.shutdown().await;
        assert!(providers.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn session_plugin_registers_and_withdraws_single_tool() {
        let providers = Arc::new(Mutex::new(vec![]));
        let tool_registered = Arc::new(Mutex::new(false));
        let mut runtime = Runtime::new();
        runtime
            .mount(&Services {
                providers,
                tool_registered: tool_registered.clone(),
            })
            .await
            .unwrap();
        runtime.mount(&ToolCordisPlugin::new()).await.unwrap();
        assert!(*tool_registered.lock().unwrap());
        runtime.shutdown().await;
        assert!(!*tool_registered.lock().unwrap());
    }
}
