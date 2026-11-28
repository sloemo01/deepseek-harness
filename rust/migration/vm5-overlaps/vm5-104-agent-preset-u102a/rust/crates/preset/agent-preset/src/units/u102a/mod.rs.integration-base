//! Cordis plugin for declarative agent preset definitions.

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde_json::{self, Value},
};
use dsh_preset_agent_preset_registry::units::u103b::{Definition, Registry, SERVICE};
use dsh_vendor_loader::units::u101b::NativeFactory;
use std::sync::Arc;

pub struct Factory([String; 1]);

impl Default for Factory {
    fn default() -> Self {
        Self([SERVICE.to_owned()])
    }
}

impl NativeFactory for Factory {
    fn required_services(&self) -> &[String] {
        &self.0
    }
    fn defers_config_interpolation(&self) -> bool {
        true
    }
    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(AgentPreset(serde_json::from_value(config)?)))
    }
}

pub struct AgentPreset(pub Definition);

#[async_trait]
impl Plugin for AgentPreset {
    fn name(&self) -> &'static str {
        "agent-preset"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let registry = ctx
            .get::<Registry>(SERVICE)
            .ok_or_else(|| anyhow!("agentPresets service is unavailable"))?;
        registry.register(ctx, self.0.clone()).await
    }
}

pub mod contract;

pub use contract::{
    AgentPresetDefinition, AgentPresetLifecycle, DOC_DECORATION_CLIENT_JS, DOC_DECORATION_INDEX_JS,
    INJECT, PRESERVES_ENTRY_GROUP, validate_definition,
};
