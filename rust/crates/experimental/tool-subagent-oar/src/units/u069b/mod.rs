//! Rust port of `packages/experimental/tool-subagent-oar` (unit `u069b`).
//!
//! One delegation tool selects a configured external provider for each task.
//! The subagent service and tool registry are cross-lane; this crate
//! implements the complete tool contract — exact model-visible text,
//! parameter schema, config validation, provider-capability rejection, and
//! activation routing — behind narrow facades.

use std::collections::HashMap;

use dsh_prelude::serde_json::{Value, json};

/// Default model-facing tool name.
pub const DEFAULT_TOOL_NAME: &str = "subagent_oar";

/// Exact model-visible tool description — a contract with the model.
pub const TOOL_DESCRIPTION: &str = "Delegate a self-contained task to a configured external agent. Choose its runtime for each call. The child works in its own context and does not see this conversation. This tool returns the child's name; a later completion notice includes its final answer. The child does not accept follow-up messages. Start independent tasks together and continue useful work while they run. When only waiting for their results remains, end your turn instead of polling.";

/// Description of the `runtime` parameter.
pub const RUNTIME_DESCRIPTION: &str = "Configured external runtime for this task.";
/// Description of the `description` parameter.
pub const DESCRIPTION_DESCRIPTION: &str = "A short description of the delegated task, for display.";
/// Description of the `name` parameter.
pub const NAME_DESCRIPTION: &str = "Optional short name for the subagent, unique among the subagents you create: lower-case letters, digits, and hyphens, starting with a letter, at most 32 characters; lead is reserved for the root agent. Omitted names default to agent-1, agent-2, and so on.";
/// Description of the `prompt` parameter.
pub const PROMPT_DESCRIPTION: &str =
    "The complete, self-contained task. Include all context the external agent needs.";

/// Deployment-owned runtime choices exposed by the external delegation tool.
#[derive(Debug, Clone)]
pub struct Config {
    /// Model-visible runtime aliases mapped to registered subagent provider names.
    pub providers: HashMap<String, String>,
    /// Model-facing tool name (default `subagent_oar`).
    pub tool_name: Option<String>,
}

/// Resolve the model-facing tool name: the configured `toolName`, or the
/// `subagent_oar` default when omitted (`toolName` defaults in the schema).
pub fn resolve_tool_name(config: &Config) -> &str {
    config.tool_name.as_deref().unwrap_or(DEFAULT_TOOL_NAME)
}

/// Message of the `ToolContextUnavailableError` raised when the executor runs
/// without a calling agent (`exec.agent === undefined` in the source).
pub const TOOL_CONTEXT_UNAVAILABLE_MESSAGE: &str = "subagent_oar requires a calling agent";

/// The tool is concurrency safe (`isConcurrencySafe: () => true`); parallel
/// calls start independent activations.
pub const IS_CONCURRENCY_SAFE: bool = true;

/// Validate deployment config exactly as the plugin's apply does: at least
/// one runtime alias, none empty.
pub fn validate_config(config: &Config) -> Result<HashMap<String, String>, String> {
    let providers = config.providers.clone();
    if providers.is_empty() || providers.keys().any(|runtime| runtime.trim().is_empty()) {
        return Err(
            "subagent_oar: providers must contain at least one non-empty runtime alias".to_string(),
        );
    }
    Ok(providers)
}

/// The parameter schema, with the `runtime` enum filled from the configured
/// aliases — the parameter enum admits only keys from this immutable
/// configuration.
pub fn parameters_schema(providers: &HashMap<String, String>) -> Value {
    let mut runtimes: Vec<&String> = providers.keys().collect();
    runtimes.sort();
    json!({
        "runtime": {
            "type": "string",
            "required": true,
            "enum": runtimes,
            "description": RUNTIME_DESCRIPTION,
        },
        "description": {
            "type": "string",
            "required": true,
            "description": DESCRIPTION_DESCRIPTION,
        },
        "name": {
            "type": "string",
            "description": NAME_DESCRIPTION,
        },
        "prompt": {
            "type": "string",
            "required": true,
            "description": PROMPT_DESCRIPTION,
        },
    })
}

/// The output schema: an activation carrying the child's name.
pub fn output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "kind": { "type": "string", "required": true, "const": "activation" },
            "name": { "type": "string", "required": true },
        },
    })
}

/// Render the activation result as model-visible text.
pub fn render_output(name: &str) -> String {
    format!("started subagent {name}")
}

/// Tool arguments as the executor receives them.
#[derive(Debug, Clone)]
pub struct SubagentOarArgs {
    /// Selected runtime alias.
    pub runtime: String,
    /// Short task description for display.
    pub description: String,
    /// Optional explicit child name.
    pub name: Option<String>,
    /// Complete self-contained task prompt.
    pub prompt: String,
}

/// Capability flags of the provider selected for one call.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProviderCapabilities {
    /// Whether the provider exists in the registry.
    pub exists: bool,
    /// Whether it supports continuable preparation.
    pub prepare_continuable: bool,
    /// Whether it inherits the parent's conversation context.
    pub inherits_parent_context: bool,
}

/// The error code of the capability rejection, matching `SubagentError`.
pub const UNSUPPORTED_CAPABILITY: &str = "UNSUPPORTED_CAPABILITY";
/// Message of the capability rejection.
pub const UNSUPPORTED_CAPABILITY_MESSAGE: &str =
    "subagent_oar requires a one-shot provider with independent conversation context";

/// Validate the provider selected for one call. `subagent_oar` requires a
/// one-shot provider with independent conversation context: a provider that
/// prepares continuable sessions or inherits parent context is rejected.
pub fn check_provider(capabilities: ProviderCapabilities) -> Result<(), (String, String)> {
    if capabilities.exists
        && (capabilities.prepare_continuable || capabilities.inherits_parent_context)
    {
        return Err((
            UNSUPPORTED_CAPABILITY.to_string(),
            UNSUPPORTED_CAPABILITY_MESSAGE.to_string(),
        ));
    }
    Ok(())
}

/// Narrow facade of the subagent activation service (`ctx.subagents`).
#[dsh_prelude::async_trait]
pub trait SubagentActivations: Send + Sync {
    /// Start a one-shot activation; returns the child's final name.
    async fn start_activation(
        &self,
        provider: &str,
        label: &str,
        name: Option<&str>,
        prompt_text: &str,
    ) -> Result<String, String>;

    /// Capability lookup for a provider name.
    fn provider_capabilities(&self, provider: &str) -> ProviderCapabilities;
}

/// The activation result of one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    /// Always `activation` — the discriminant of the output schema.
    pub kind: &'static str,
    /// The child's final name.
    pub name: String,
}

/// Execute one delegation call: resolve the provider behind the runtime
/// alias, reject continuable/context-inheriting providers, and start the
/// activation with `delivery: 'parent'`.
pub async fn execute(
    subagents: &dyn SubagentActivations,
    providers: &HashMap<String, String>,
    args: &SubagentOarArgs,
) -> Result<Activation, (String, String)> {
    // The parameter enum admits only keys from the immutable configuration.
    let provider_name = providers.get(&args.runtime).ok_or_else(|| {
        (
            "INVALID_ARGS".to_string(),
            format!("unknown runtime {}", args.runtime),
        )
    })?;
    check_provider(subagents.provider_capabilities(provider_name))?;
    let name = subagents
        .start_activation(
            provider_name,
            &args.description,
            args.name.as_deref(),
            &args.prompt,
        )
        .await
        .map_err(|message| ("SUBAGENT_ERROR".to_string(), message))?;
    Ok(Activation {
        kind: "activation",
        name,
    })
}

/// The presentation meta of an activation result.
pub fn presentation_meta(activation: &Activation) -> Value {
    json!({ "kind": activation.kind, "name": activation.name })
}

/// The generic card presentation of a call, titled by its description.
pub fn present_call(args: &SubagentOarArgs, raw: &Value) -> Value {
    json!({ "card": "generic", "title": args.description, "rawInput": raw })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn providers() -> HashMap<String, String> {
        [("claude".to_string(), "claude-code-acp".to_string())]
            .into_iter()
            .collect()
    }

    #[test]
    fn tool_name_defaults_and_overrides() {
        let default = Config {
            providers: providers(),
            tool_name: None,
        };
        assert_eq!(resolve_tool_name(&default), "subagent_oar");
        let custom = Config {
            providers: providers(),
            tool_name: Some("delegate_ext".to_string()),
        };
        assert_eq!(resolve_tool_name(&custom), "delegate_ext");
        assert!(IS_CONCURRENCY_SAFE);
        assert_eq!(
            TOOL_CONTEXT_UNAVAILABLE_MESSAGE,
            "subagent_oar requires a calling agent"
        );
    }

    #[test]
    fn empty_or_blank_aliases_reject_the_config() {
        let empty = Config {
            providers: HashMap::new(),
            tool_name: None,
        };
        assert!(validate_config(&empty).is_err());
        let blank = Config {
            providers: [("  ".to_string(), "x".to_string())].into_iter().collect(),
            tool_name: None,
        };
        let error = validate_config(&blank).expect_err("blank alias rejects");
        assert!(error.contains("at least one non-empty runtime alias"));
    }

    #[test]
    fn schema_enums_exactly_the_configured_aliases() {
        let schema = parameters_schema(&providers());
        assert_eq!(schema["runtime"]["enum"], json!(["claude"]));
        assert_eq!(schema["runtime"]["required"], true);
        assert!(schema["name"].get("required").is_none());
    }

    #[test]
    fn continuable_providers_are_rejected() {
        for capabilities in [
            ProviderCapabilities {
                exists: true,
                prepare_continuable: true,
                inherits_parent_context: false,
            },
            ProviderCapabilities {
                exists: true,
                prepare_continuable: false,
                inherits_parent_context: true,
            },
        ] {
            let (code, message) = check_provider(capabilities).expect_err("rejected");
            assert_eq!(code, "UNSUPPORTED_CAPABILITY");
            assert_eq!(message, UNSUPPORTED_CAPABILITY_MESSAGE);
        }
        // One-shot providers and unregistered names (deferred failure) pass.
        assert!(
            check_provider(ProviderCapabilities {
                exists: true,
                prepare_continuable: false,
                inherits_parent_context: false
            })
            .is_ok()
        );
        assert!(check_provider(ProviderCapabilities::default()).is_ok());
    }

    #[test]
    fn render_matches_the_acknowledgement_text() {
        assert_eq!(render_output("agent-1"), "started subagent agent-1");
        let activation = Activation {
            kind: "activation",
            name: "agent-1".into(),
        };
        assert_eq!(
            presentation_meta(&activation),
            json!({"kind": "activation", "name": "agent-1"})
        );
    }
}
