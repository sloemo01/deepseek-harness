//! Native factories for product plugins owned by finished migration units.
//!
//! Factories construct one plugin per composed row. They do not share plugin
//! instances across rows, retain activation state after disposal, or start
//! unbounded background work; row count and plugin-owned bounds therefore govern
//! their memory use.

use std::sync::Arc;

use dsh_client_modules::units::u137b::{ClientModuleRegistry, release_for_version};
use dsh_cordis::{Context, Plugin};
use dsh_core_agent::LiveAgentRegistry;
use dsh_core_agent_loop::units::u029a::{
    ConfiguredAgentIdentity, DEFAULT_MAX_PARALLEL_TOOL_CALLS, assert_agent_max_tokens,
    validate_configured_agents,
};
use dsh_core_session::units::u023a::SessionStore;
use dsh_core_session::{SESSION_FORMAT_VERSION, SessionHeader};
use dsh_core_system_prompt::units::u042a::{
    PromptSection, SystemPrompt,
    render::{
        DEPLOYMENT_PERSONA_PREFIX_ORDER, DEPLOYMENT_PERSONA_SUFFIX_ORDER, HARNESS_IDENTITY_ORDER,
        PERSONA_PREFIX_SECTION, PERSONA_SUFFIX_SECTION,
    },
};
use dsh_core_tools::units::u022a::ToolRegistry;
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
use dsh_session_session_projection::integration::{
    SessionProjectionRuntime, TurnOutlineRegistrationAdapter,
};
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

struct SessionStorePlugin {
    store: SessionStore,
}

#[async_trait]
impl Plugin for SessionStorePlugin {
    fn name(&self) -> &'static str {
        "session"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("sessions", Arc::new(self.store.clone()))?;
        Ok(())
    }
}

struct SessionStoreFactory;

impl NativeFactory for SessionStoreFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(SessionStorePlugin {
            store: SessionStore::new(),
        }))
    }
}

struct AgentRegistryPlugin {
    registry: LiveAgentRegistry,
}

#[async_trait]
impl Plugin for AgentRegistryPlugin {
    fn name(&self) -> &'static str {
        "agent"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("agents", Arc::new(self.registry.clone()))?;
        Ok(())
    }
}

struct AgentRegistryFactory([String; 1]);

impl NativeFactory for AgentRegistryFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(AgentRegistryPlugin {
            registry: LiveAgentRegistry::new(),
        }))
    }
}

struct SessionProjectionPlugin {
    service: Arc<dsh_session_session_turn_outline::units::u032b::SessionProjectionRegistryService>,
}

#[async_trait]
impl Plugin for SessionProjectionPlugin {
    fn name(&self) -> &'static str {
        "session-projection"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("sessionProjections", self.service.clone())?;
        Ok(())
    }
}

struct SessionProjectionFactory;

impl NativeFactory for SessionProjectionFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        let runtime = SessionProjectionRuntime::new();
        runtime
            .register_ready_units()
            .map_err(dsh_prelude::anyhow::Error::msg)?;
        Ok(Arc::new(SessionProjectionPlugin {
            service: Arc::new(TurnOutlineRegistrationAdapter::new(runtime).into_service()),
        }))
    }
}

#[derive(Debug, dsh_prelude::serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SystemPromptConfig {
    #[serde(default = "default_true")]
    include_harness_identity: bool,
    #[serde(default = "default_true")]
    include_runtime_context: bool,
    #[serde(default)]
    persona_prefix: String,
    #[serde(default)]
    persona_suffix: String,
}

impl Default for SystemPromptConfig {
    fn default() -> Self {
        Self {
            include_harness_identity: true,
            include_runtime_context: true,
            persona_prefix: String::new(),
            persona_suffix: String::new(),
        }
    }
}

struct SystemPromptPlugin {
    service: SystemPrompt,
    config: SystemPromptConfig,
}

#[async_trait]
impl Plugin for SystemPromptPlugin {
    fn name(&self) -> &'static str {
        "system-prompt"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("systemPrompt", Arc::new(self.service.clone()))?;
        if self.config.include_harness_identity {
            self.service.section(
                ctx,
                None,
                PromptSection::static_text(
                    "harness:identity",
                    HARNESS_IDENTITY_ORDER,
                    "You are an AI agent powered by DeepSeek Harness.",
                ),
            )?;
        }
        self.service.section(
            ctx,
            None,
            PromptSection::static_text(
                PERSONA_PREFIX_SECTION,
                DEPLOYMENT_PERSONA_PREFIX_ORDER,
                self.config.persona_prefix.clone(),
            ),
        )?;
        self.service.section(
            ctx,
            None,
            PromptSection::static_text(
                PERSONA_SUFFIX_SECTION,
                DEPLOYMENT_PERSONA_SUFFIX_ORDER,
                self.config.persona_suffix.clone(),
            ),
        )?;
        if !self.config.include_runtime_context {
            self.service.suppress_runtime_context(ctx, None)?;
        }
        Ok(())
    }
}

struct SystemPromptFactory([String; 1]);

impl NativeFactory for SystemPromptFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config = if config.is_null() {
            SystemPromptConfig::default()
        } else {
            serde_json::from_value(config)?
        };
        Ok(Arc::new(SystemPromptPlugin {
            service: SystemPrompt::new(),
            config,
        }))
    }
}

struct ToolsPlugin {
    registry: Arc<ToolRegistry>,
}

#[async_trait]
impl Plugin for ToolsPlugin {
    fn name(&self) -> &'static str {
        "tools"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("tools", self.registry.clone())?;
        Ok(())
    }
}

/// Native execution plugin for the mounting scope, ported from
/// `packages/core/tool-executor-native`. The oracle `apply` selects the native
/// executor on the `tools` service; the Rust `ToolRegistry` owns execution
/// through `execution_pipeline` directly, so the scope-selection indirection
/// has no slot to reproduce. The plugin still requires `tools` so activation
/// ordering matches the oracle inject contract, and verifies the service is
/// the canonical registry before mounting.
struct NativeToolExecutorPlugin;

#[async_trait]
impl Plugin for NativeToolExecutorPlugin {
    fn name(&self) -> &'static str {
        "native-tool-executor"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.get::<ToolRegistry>("tools")
            .ok_or_else(|| anyhow!("native-tool-executor requires the tools service"))?;
        Ok(())
    }
}

struct ToolExecutorNativeFactory([String; 1]);

impl NativeFactory for ToolExecutorNativeFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(NativeToolExecutorPlugin))
    }
}

struct ToolsFactory([String; 1]);

impl NativeFactory for ToolsFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(ToolsPlugin {
            registry: Arc::new(ToolRegistry::new()),
        }))
    }
}

#[derive(Debug, Clone, Default, dsh_prelude::serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AgentLoopConfig {
    agents: Vec<ConfiguredAgent>,
    max_parallel_tool_calls: Option<u64>,
}

#[derive(Debug, Clone, dsh_prelude::serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ConfiguredAgent {
    id: String,
    session_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    max_tokens: Option<u64>,
    cwd: Option<String>,
    resume_session_id: Option<String>,
}

impl Default for ConfiguredAgent {
    fn default() -> Self {
        Self {
            id: String::new(),
            session_id: None,
            provider: None,
            model: None,
            reasoning_effort: None,
            max_tokens: None,
            cwd: None,
            resume_session_id: None,
        }
    }
}

/// Native agent-factory service shell. Configured-agent materialization uses
/// the canonical live Session and Agent registries; turn driving remains owned
/// by the agent-loop runtime lane.
pub struct NativeAgentLoopService {
    agents: Arc<LiveAgentRegistry>,
    sessions: Arc<SessionStore>,
    max_parallel_tool_calls: u64,
}

impl NativeAgentLoopService {
    pub fn agents(&self) -> &LiveAgentRegistry {
        &self.agents
    }

    pub fn sessions(&self) -> &SessionStore {
        &self.sessions
    }

    pub fn max_parallel_tool_calls(&self) -> u64 {
        self.max_parallel_tool_calls
    }
}

struct AgentLoopPlugin {
    config: AgentLoopConfig,
}

#[async_trait]
impl Plugin for AgentLoopPlugin {
    fn name(&self) -> &'static str {
        "agent-loop"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let agents = ctx.get::<LiveAgentRegistry>("agents").ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!("agent-loop requires injected service agents")
        })?;
        let sessions = ctx.get::<SessionStore>("sessions").ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!("agent-loop requires injected service sessions")
        })?;
        let service = Arc::new(NativeAgentLoopService {
            agents,
            sessions,
            max_parallel_tool_calls: self
                .config
                .max_parallel_tool_calls
                .unwrap_or(DEFAULT_MAX_PARALLEL_TOOL_CALLS as u64),
        });
        ctx.provide("agentLoop", service.clone())?;
        for configured in &self.config.agents {
            if configured
                .resume_session_id
                .as_deref()
                .is_some_and(|id| !id.is_empty())
            {
                if !ctx.has("sessionPersistence") {
                    return Err(dsh_prelude::anyhow::anyhow!(
                        "cannot resume: session persistence is not configured (load a dsh-session-persistence backend)"
                    ));
                }
                return Err(dsh_prelude::anyhow::anyhow!(
                    "configured agent resume is not implemented by the native agent-loop yet"
                ));
            }
            let session_id = configured.session_id.clone().unwrap_or_else(|| {
                format!(
                    "{}-session-{}",
                    configured.id,
                    dsh_prelude::uuid::Uuid::new_v4()
                )
            });
            let header = SessionHeader {
                version: SESSION_FORMAT_VERSION,
                id: session_id.into(),
                created_at: dsh_prelude::chrono::Utc::now().timestamp_millis().max(0) as u64,
                is_seeded: false,
                cwd: configured.cwd.clone(),
                parent_session: None,
                origin: None,
                delegation_depth: Some(0),
                agent_preset: None,
            };
            let session = service
                .sessions
                .create(header, Vec::new())
                .map_err(|error| dsh_prelude::anyhow::anyhow!(error.to_string()))?;
            let options = dsh_core_agent::units::u031b::AgentOptions {
                provider: configured.provider.clone(),
                model: configured.model.clone(),
                reasoning_effort: configured.reasoning_effort.clone(),
                max_tokens: configured.max_tokens,
            };
            service
                .agents
                .activate(session, options)
                .map_err(|error| dsh_prelude::anyhow::anyhow!(error.to_string()))?;
        }
        Ok(())
    }
}

struct AgentLoopFactory([String; 6]);

impl NativeFactory for AgentLoopFactory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        let config: AgentLoopConfig = serde_json::from_value(config)?;
        let identities: Vec<_> = config
            .agents
            .iter()
            .map(|agent| ConfiguredAgentIdentity {
                id: &agent.id,
                session_id: agent.session_id.as_deref(),
                resume_session_id: agent.resume_session_id.as_deref(),
            })
            .collect();
        validate_configured_agents(&identities)?;
        if config.max_parallel_tool_calls == Some(0) {
            return Err(dsh_prelude::anyhow::anyhow!(
                "maxParallelToolCalls must be a positive integer"
            ));
        }
        for agent in &config.agents {
            assert_agent_max_tokens(agent.max_tokens)?;
        }
        Ok(Arc::new(AgentLoopPlugin { config }))
    }
}

/// Install factories whose complete runtime implementation is present in the
/// Rust workspace. Launcher-registered test doubles still win because every
/// binding is a default.
pub fn register_core_factories(registry: &mut Registry) {
    registry.register_default("@deepseek-ai/dsh-session", Arc::new(SessionStoreFactory));
    registry.register_default(
        "@deepseek-ai/dsh-session-projection",
        Arc::new(SessionProjectionFactory),
    );
    registry.register_default(
        "@deepseek-ai/dsh-agent",
        Arc::new(AgentRegistryFactory(["sessionProjections".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-system-prompt",
        Arc::new(SystemPromptFactory(["sessionProjections".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-tools",
        Arc::new(ToolsFactory(["systemPrompt".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-tool-executor-native",
        Arc::new(ToolExecutorNativeFactory(["tools".into()])),
    );
    registry.register_default(
        "@deepseek-ai/dsh-agent-loop",
        Arc::new(AgentLoopFactory([
            "agents".into(),
            "sessions".into(),
            "llm".into(),
            "tools".into(),
            "systemPrompt".into(),
            "sessionProjections".into(),
        ])),
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::js_bridge::{DisabledJsBridge, EvalScope};
    use dsh_session_session_turn_outline::units::u032b::SessionProjectionRegistryService;
    use dsh_vendor_loader::units::u101b::{LoaderService, activate};

    #[dsh_prelude::tokio::test]
    async fn core_service_chain_activates_with_oracle_inject_order() {
        let mut registry = Registry::default();
        register_core_factories(&mut registry);
        let boot = activate(
            vec![
                serde_json::json!({"id":"agent-loop","name":"@deepseek-ai/dsh-agent-loop","config":{"agents":[]}}),
                serde_json::json!({"id":"tools","name":"@deepseek-ai/dsh-tools"}),
                serde_json::json!({"id":"system-prompt","name":"@deepseek-ai/dsh-system-prompt","config":{"personaPrefix":""}}),
                serde_json::json!({"id":"agent","name":"@deepseek-ai/dsh-agent"}),
                serde_json::json!({"id":"session-projection","name":"@deepseek-ai/dsh-session-projection"}),
                serde_json::json!({"id":"session","name":"@deepseek-ai/dsh-session"}),
                serde_json::json!({"id":"llm","name":"@deepseek-ai/dsh-llm"}),
            ],
            &registry,
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["agent-loop".into()],
        )
        .await
        .expect("core service chain boots");

        assert!(boot.active.contains(&"agent-loop".to_owned()));
        assert!(boot.runtime.get::<SessionStore>("sessions").is_some());
        assert!(boot.runtime.get::<LiveAgentRegistry>("agents").is_some());
        assert!(boot.runtime.get::<ToolRegistry>("tools").is_some());
        assert!(boot.runtime.get::<SystemPrompt>("systemPrompt").is_some());
        assert!(
            boot.runtime
                .get::<SessionProjectionRegistryService>("sessionProjections")
                .is_some()
        );
        assert!(boot.runtime.get::<LoaderService>("loader").is_some());
        let loader = boot.runtime.get::<LoaderService>("loader").unwrap();
        let entries = loader.entries();
        let agent_loop = entries
            .iter()
            .find(|entry| entry.id == "agent-loop")
            .expect("loader exposes agent-loop");
        assert!(agent_loop.fiber_live);
        assert!(!agent_loop.disabled);
        assert!(!agent_loop.is_tree);
        boot.runtime.shutdown().await;
    }
}
