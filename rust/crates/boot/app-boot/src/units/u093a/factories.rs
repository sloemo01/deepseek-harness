//! Native factories for product plugins owned by finished migration units.
//!
//! Factories construct one plugin per composed row. They do not share plugin
//! instances across rows, retain activation state after disposal, or start
//! unbounded background work; row count and plugin-owned bounds therefore govern
//! their memory use.

use std::sync::Arc;

use dsh_cordis::{Context, Plugin};
use dsh_extensions_tool_cordis::units::u101a::plugin::ToolCordisPlugin;
use dsh_interaction_user_approval::units::u009c::{ApprovalConfig, ApprovalPlugin};
use dsh_llm_llm::units::u085c::{LlmRuntime, LlmServicePlugin};
use dsh_prelude::{
    anyhow::Result,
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
}
