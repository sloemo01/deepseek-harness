//! Persona overrides composed as scoped system prompt sections.

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde::Deserialize,
    serde_json::{self, Value},
};
use dsh_vendor_loader::units::u101b::NativeFactory;
use std::sync::Arc;

pub const PERSONA_PREFIX_SECTION: &str = "deployment:persona-prefix";
pub const PERSONA_SUFFIX_SECTION: &str = "deployment:persona-suffix";
pub const SERVICE: &str = "systemPrompt";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub complete: bool,
    #[serde(default = "enabled")]
    pub include_runtime_context: bool,
}

fn enabled() -> bool {
    true
}

pub struct Section<'a> {
    pub name: &'static str,
    pub order_key: &'static str,
    pub text: &'a str,
    pub complete: bool,
}

/// Prompt registry adapter for scope-owned registrations and strict rendering.
pub trait PromptRegistry: Send + Sync {
    fn section(&self, ctx: &Context, section: Section<'_>) -> Result<()>;
    fn suppress_runtime_context(&self, ctx: &Context) -> Result<()>;
}

pub struct PromptService(pub Arc<dyn PromptRegistry>);

pub struct Persona(pub Config);

#[async_trait]
impl Plugin for Persona {
    fn name(&self) -> &'static str {
        "persona"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let registry = ctx
            .get::<PromptService>(SERVICE)
            .ok_or_else(|| anyhow!("systemPrompt service is unavailable"))?;
        let config = &self.0;
        registry.0.section(
            ctx,
            Section {
                name: PERSONA_PREFIX_SECTION,
                order_key: "DEPLOYMENT_PERSONA_PREFIX",
                text: &config.prefix,
                complete: config.complete,
            },
        )?;
        registry.0.section(
            ctx,
            Section {
                name: PERSONA_SUFFIX_SECTION,
                order_key: "DEPLOYMENT_PERSONA_SUFFIX",
                text: &config.suffix,
                complete: false,
            },
        )?;
        if !config.include_runtime_context {
            registry.0.suppress_runtime_context(ctx)?;
        }
        Ok(())
    }
}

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
    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(Persona(serde_json::from_value(config)?)))
    }
}

pub mod contract;

pub use contract::{
    DEPLOYMENT_PERSONA_PREFIX_ORDER, DEPLOYMENT_PERSONA_SUFFIX_ORDER, INJECT, PLUGIN_NAME,
    PersonaConfig, PersonaRegistrations, PromptSectionRegistration, registrations,
};
