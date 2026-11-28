//! Native factories for product plugins owned by finished migration units.
//!
//! Factories construct one plugin per composed row. They do not share plugin
//! instances across rows, retain activation state after disposal, or start
//! unbounded background work; row count and plugin-owned bounds therefore govern
//! their memory use.

use std::sync::Arc;

use dsh_client_modules::units::u137b::{ClientModuleRegistry, release_for_version};
use dsh_cordis::{Context, Plugin};
use dsh_extensions_tool_cordis::units::u101a::plugin::ToolCordisPlugin;
use dsh_host_webserver::units::u007c::{WebServer, WebServerConfig};
use dsh_interaction_user_approval::units::u009c::{ApprovalConfig, ApprovalPlugin};
use dsh_llm_llm::units::u085c::{LlmRuntime, LlmServicePlugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde_json::{self, Value},
};
use dsh_session_session_checkpoint_policy::units::u038a::SessionCheckpointPolicyPlugin;
use dsh_session_session_telemetry_otel::units::u036a::{
    Config as SessionTelemetryConfig, OpenTelemetryBackendDependencies,
    OpenTelemetrySessionBackendPlugin,
};
use dsh_session_session_turn_outline::units::u032b::TurnOutlinePlugin;
use dsh_spill_spill::units::u029b::{self as spill, SpillStore};
use dsh_spill_spill_local::units::u038b::{Config as SpillConfig, LocalSpillStore};
use dsh_vendor_loader::units::u101b::{NativeFactory, Registry};

struct LlmFactory;
struct WebServerFactory;

impl NativeFactory for WebServerFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config: WebServerConfig = serde_json::from_value(config)?;
        Ok(Arc::new(WebServerPlugin { config }))
    }
}

struct WebServerPlugin {
    config: WebServerConfig,
}

#[async_trait]
impl Plugin for WebServerPlugin {
    fn name(&self) -> &'static str {
        "webserver"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let server = WebServer::new(self.config.clone())?;
        ctx.provide("webServer", server)?;
        Ok(())
    }
}

/// Native `webApp` projection. The socket owner records its bound port on the
/// `webServer` service after listen; URL consumers therefore read a live fact
/// rather than an activation-time guess.
struct WebAppService {
    server: Arc<WebServer>,
    public_url: Option<String>,
}

impl WebAppService {
    fn advertised_url(&self) -> std::result::Result<String, String> {
        if let Some(public_url) = &self.public_url {
            return Ok(public_url.clone());
        }
        self.server.origin().map_err(|error| error.to_string())
    }
}

struct WebRuntimePlugin {
    config: WebRuntimeConfig,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebRuntimeConfig {
    #[serde(default)]
    public_url: Option<String>,
    #[serde(default = "default_true")]
    surface_context: bool,
    #[serde(default = "default_true")]
    open_browser: bool,
    #[serde(default = "default_true")]
    print_url: bool,
}

fn default_true() -> bool {
    true
}

#[async_trait]
impl Plugin for WebRuntimePlugin {
    fn name(&self) -> &'static str {
        "web-runtime"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let server = ctx
            .get::<WebServer>("webServer")
            .ok_or_else(|| anyhow!("web-runtime requires webServer"))?;
        ctx.provide(
            "webApp",
            Arc::new(WebAppService {
                server,
                public_url: self.config.public_url.clone(),
            }),
        )?;
        Ok(())
    }
}

struct WebRuntimeFactory([String; 1]);

impl NativeFactory for WebRuntimeFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let mut config: WebRuntimeConfig = serde_json::from_value(config)?;
        if config.public_url.as_ref().is_some_and(|url| url.is_empty()) {
            config.public_url = None;
        }
        Ok(Arc::new(WebRuntimePlugin { config }))
    }
}

struct ClientModulesPlugin {
    registry: Arc<ClientModuleRegistry>,
}

#[async_trait]
impl Plugin for ClientModulesPlugin {
    fn name(&self) -> &'static str {
        "client-modules"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("clientModules", self.registry.clone())?;
        Ok(())
    }
}

struct ClientModulesFactory;

impl NativeFactory for ClientModulesFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        let registry =
            ClientModuleRegistry::new_arc(release_for_version(env!("CARGO_PKG_VERSION")))
                .map_err(|error| anyhow!("{error}"))?;
        Ok(Arc::new(ClientModulesPlugin { registry }))
    }
}

struct ConnectionPlugin;

#[async_trait]
impl Plugin for ConnectionPlugin {
    fn name(&self) -> &'static str {
        "connection"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        dsh_client_connection::units::u139b::service::apply(ctx, None)
            .map_err(|error| anyhow!("{error}"))
    }
}

struct ConnectionFactory;

impl NativeFactory for ConnectionFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(ConnectionPlugin))
    }
}

impl NativeFactory for LlmFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(LlmServicePlugin::new(LlmRuntime::new())))
    }
}

struct ApprovalFactory;

impl NativeFactory for ApprovalFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config: ApprovalConfig = serde_json::from_value(config)?;
        Ok(Arc::new(ApprovalPlugin::new(config)))
    }
}

struct CheckpointPolicyFactory([String; 4]);

impl NativeFactory for CheckpointPolicyFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(SessionCheckpointPolicyPlugin::new()))
    }
}

struct TurnOutlineFactory([String; 1]);

impl NativeFactory for TurnOutlineFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(TurnOutlinePlugin))
    }
}

struct ToolCordisFactory([String; 2]);

impl NativeFactory for ToolCordisFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(ToolCordisPlugin::new()))
    }
}

struct SessionTelemetryFactory([String; 2]);

impl NativeFactory for SessionTelemetryFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config: SessionTelemetryConfig = serde_json::from_value(config)?;
        Ok(Arc::new(OpenTelemetrySessionBackendPlugin::new(
            config,
            OpenTelemetryBackendDependencies::default(),
        )))
    }
}

struct LocalSpillPlugin {
    store: Arc<LocalSpillStore>,
}

#[async_trait]
impl Plugin for LocalSpillPlugin {
    fn name(&self) -> &'static str {
        "spill-local"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        spill::provide(ctx, self.store.clone() as Arc<dyn SpillStore>)?;
        if self.store.config.cleanup_period_days > 0 {
            let store = self.store.clone();
            let sweep = dsh_prelude::tokio::task::spawn_blocking(move || {
                store.run_cleanup(&|message| {
                    dsh_prelude::tracing::warn!("spill-local cleanup: {message}");
                });
            });
            ctx.effect(move || async move {
                if let Err(error) = sweep.await {
                    dsh_prelude::tracing::warn!(
                        "spill-local cleanup sweep failed to join: {error}"
                    );
                }
            })?;
        }
        Ok(())
    }
}

struct SpillFactory;

impl NativeFactory for SpillFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config: SpillConfig = serde_json::from_value(config)?;
        Ok(Arc::new(LocalSpillPlugin {
            store: Arc::new(LocalSpillStore::new(config)?),
        }))
    }
}

/// Install factories whose complete runtime implementation is present in the
/// Rust workspace. Launcher-registered test doubles still win because every
/// binding is a default.
pub fn register_core_factories(registry: &mut Registry) {
    registry.register_default("@deepseek-ai/dsh-llm", Arc::new(LlmFactory));
    registry.register_default("@deepseek-ai/dsh-user-approval", Arc::new(ApprovalFactory));
    registry.register_default(
        "@deepseek-ai/dsh-session-checkpoint-policy",
        Arc::new(CheckpointPolicyFactory([
            "llm".into(),
            "sessions".into(),
            "tools".into(),
            "sessionPersistence".into(),
        ])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-session-turn-outline",
        Arc::new(TurnOutlineFactory(["sessionProjections".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-tool-cordis",
        Arc::new(ToolCordisFactory(["tools".into(), "cordisInspect".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-session-telemetry-otel",
        Arc::new(SessionTelemetryFactory(["sessions".into(), "otel".into()])),
    );
    registry.register_default("@deepseek-ai/dsh-spill-local", Arc::new(SpillFactory));
    registry.register_default(
        "@deepseek-ai/dsh-host-webserver",
        Arc::new(WebServerFactory),
    );
    registry.register_default(
        "@deepseek-ai/dsh-web-app",
        Arc::new(WebRuntimeFactory(["webServer".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-client-modules",
        Arc::new(ClientModulesFactory),
    );
    registry.register_default(
        "@deepseek-ai/dsh-client-connection",
        Arc::new(ConnectionFactory),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::js_bridge::DisabledJsBridge;
    use dsh_prelude::serde_json::json;

    struct StartupProvider;

    #[async_trait]
    impl Plugin for StartupProvider {
        fn name(&self) -> &'static str {
            "test-web-startup"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide("webStartup", Arc::new(()))?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn web_connection_rows_boot_natively() {
        let entries = vec![
            json!({
                "id": "webserver",
                "name": "@deepseek-ai/dsh-host-webserver",
                "inject": ["webStartup"],
                "config": {
                    "host": "127.0.0.1",
                    "port": 0,
                    "tls": null,
                    "compression": "gzip",
                    "compressionLevel": 1,
                    "compressionThresholdBytes": 1024
                }
            }),
            json!({
                "id": "web-runtime",
                "name": "@deepseek-ai/dsh-web-app",
                "inject": ["webStartup"],
                "config": {
                    "publicUrl": null,
                    "surfaceContext": true,
                    "openBrowser": false,
                    "printUrl": false
                }
            }),
            json!({
                "id": "modules",
                "name": "@deepseek-ai/dsh-client-modules"
            }),
            json!({
                "id": "connection",
                "name": "@deepseek-ai/dsh-client-connection",
                "inject": ["webStartup"],
                "config": { "trustedHosts": [] }
            }),
        ];
        let tree = dsh_vendor_include::units::u102a::compose(entries, Vec::new(), |_, _| {})
            .expect("test entries compose");
        let root = tempfile::tempdir().unwrap();
        let composition = super::super::Composition {
            name: "desktop".into(),
            directory: root.path().to_owned(),
            tree,
            layers: Vec::new(),
            warnings: Vec::new(),
            skipped_bundles: Vec::new(),
        };
        let environment = super::super::environment(root.path(), root.path(), Vec::new(), |_| {})
            .expect("empty environment");
        let booted = super::super::boot_with(
            composition,
            &Registry::default(),
            Arc::new(DisabledJsBridge::new()),
            &environment,
            root.path(),
            root.path(),
            &[
                "webserver".into(),
                "web-runtime".into(),
                "modules".into(),
                "connection".into(),
            ],
            &[&StartupProvider],
        )
        .await
        .expect("web rows boot without a JavaScript bridge");
        for service in ["webServer", "webApp", "clientModules", "connection"] {
            assert!(
                booted.runtime.has(service),
                "missing composed service {service}"
            );
        }
        assert!(booted.active.iter().any(|row| row == "webserver"));
        assert!(booted.active.iter().any(|row| row == "web-runtime"));
        assert!(booted.active.iter().any(|row| row == "modules"));
        assert!(booted.active.iter().any(|row| row == "connection"));
        booted.runtime.shutdown().await;
    }
}
