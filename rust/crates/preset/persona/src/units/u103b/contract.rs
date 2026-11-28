//! Migration unit `u103b`: composable persona prompt overrides.
//!
//! The plugin contributes two ordinary scoped system-prompt sections. Disposal
//! is owned by the system-prompt registry in the integrating crate; this unit
//! models the exact registration payload and defaults.

// Section names and centrally allocated orders are owned by
// `dsh-core-system-prompt`; re-exported here exactly as the oracle's persona
// package re-exports them from `@deepseek-ai/dsh-system-prompt`.
pub use dsh_core_system_prompt::units::u042a::{PERSONA_PREFIX_SECTION, PERSONA_SUFFIX_SECTION};
pub use dsh_core_system_prompt::units::u042a::render::{
    DEPLOYMENT_PERSONA_PREFIX_ORDER, DEPLOYMENT_PERSONA_SUFFIX_ORDER,
};
/// Cordis plugin name.
pub const PLUGIN_NAME: &str = "persona";
/// Required prompt registry injection.
pub const INJECT: [&str; 1] = ["systemPrompt"];

/// Runtime configuration for one persona row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaConfig {
    /// Persona prose/template rendered as the prefix section.
    pub prefix: String,
    /// Persona suffix template; omitted and empty both shadow the deployment suffix away.
    pub suffix: String,
    /// Make the prefix the complete system prompt, suppressing every other section.
    pub complete: bool,
    /// Whether dynamic runtime-context snapshots remain enabled in this scope.
    pub include_runtime_context: bool,
}

impl PersonaConfig {
    /// Validate and default the schemastery shape.
    pub fn new(
        prefix: impl Into<String>,
        suffix: Option<String>,
        complete: Option<bool>,
        include_runtime_context: Option<bool>,
    ) -> Result<Self, String> {
        let prefix = prefix.into();
        // The oracle schema requires the key, but it does not reject empty
        // prose because empty text intentionally drops the section at render.
        Ok(Self {
            prefix,
            suffix: suffix.unwrap_or_default(),
            complete: complete.unwrap_or(false),
            include_runtime_context: include_runtime_context.unwrap_or(true),
        })
    }
}

/// One system-prompt section contribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptSectionRegistration {
    pub name: &'static str,
    pub order: i64,
    pub text: String,
    pub complete: bool,
}

/// Exact effects produced by mounting a persona row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaRegistrations {
    pub prefix: PromptSectionRegistration,
    pub suffix: PromptSectionRegistration,
    pub suppress_runtime_context: bool,
}

/// Build the two scoped section registrations in the same order as `apply`.
pub fn registrations(config: &PersonaConfig) -> PersonaRegistrations {
    PersonaRegistrations {
        prefix: PromptSectionRegistration {
            name: PERSONA_PREFIX_SECTION,
            order: DEPLOYMENT_PERSONA_PREFIX_ORDER,
            text: config.prefix.clone(),
            complete: config.complete,
        },
        suffix: PromptSectionRegistration {
            name: PERSONA_SUFFIX_SECTION,
            order: DEPLOYMENT_PERSONA_SUFFIX_ORDER,
            text: config.suffix.clone(),
            complete: false,
        },
        suppress_runtime_context: !config.include_runtime_context,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_schema() {
        let config = PersonaConfig::new("You are careful.", None, None, None).unwrap();
        assert_eq!(config.suffix, "");
        assert!(!config.complete);
        assert!(config.include_runtime_context);
    }

    #[test]
    fn suppression_is_registration_effect() {
        let config = PersonaConfig::new("x", Some("tail".into()), Some(true), Some(false)).unwrap();
        let effect = registrations(&config);
        assert!(effect.prefix.complete);
        assert_eq!(effect.suffix.text, "tail");
        assert!(effect.suppress_runtime_context);
    }
}
