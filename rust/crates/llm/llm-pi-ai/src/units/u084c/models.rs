//! pi-ai model collection helpers translated from `models.ts`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use dsh_llm_llm::units::u085a::ToolUpdate;

use super::pi::{PiModel, PiProvider, THINKING_LEVELS};

/// Input accepted by the static, single-protocol providers this package builds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StaticProviderOptions {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "baseUrl")]
    pub base_url: Option<String>,
    pub auth: Value,
    pub models: Vec<PiModel>,
    /// Stable protocol implementation key; integration resolves it to the
    /// native streaming implementation for the named wire protocol.
    pub api: String,
}

/// A mutable provider collection mirroring pi-ai's `MutableModels` surface.
///
/// Runtime streaming hooks are integration-owned; the collection owns provider
/// registration order, replacement, and lookup exactly as pi-ai's model store
/// does for the operations this adapter uses.
#[derive(Clone, Debug, Default)]
pub struct MutableModels {
    providers: BTreeMap<String, PiProvider>,
}

impl MutableModels {
    pub fn clear_providers(&mut self) {
        self.providers.clear();
    }

    pub fn set_provider(&mut self, provider: PiProvider) {
        self.providers.insert(provider.id.clone(), provider);
    }

    pub fn provider(&self, id: &str) -> Option<&PiProvider> {
        self.providers.get(id)
    }

    pub fn providers(&self) -> impl Iterator<Item = &PiProvider> {
        self.providers.values()
    }

    pub fn len(&self) -> usize {
        self.providers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}

/// Create an empty pi-ai collection without importing or initializing the
/// installed catalog. This preserves the important `models.ts` behavior:
/// `builtinModels()` is immediately cleared before use.
pub fn create_models() -> MutableModels {
    MutableModels::default()
}

/// Create the static, single-protocol provider used by configured custom
/// routes. Dispatch delegates through `api` at the integration boundary; the
/// value object itself retains the exact identity, endpoint, auth, and models.
pub fn create_provider(input: StaticProviderOptions) -> PiProvider {
    PiProvider {
        id: input.id,
        name: input.name,
        base_url: input.base_url,
        auth: input.auth,
        models: input.models,
        implementation: Some(input.api),
    }
}

/// Resolve selectable reasoning levels from pi-ai's public model metadata.
/// Missing base levels are supported on a reasoning model; `xhigh` and `max`
/// are supported only when their mapping exists and is not null.
pub fn get_supported_thinking_levels(model: &PiModel) -> Vec<String> {
    if !model.reasoning {
        return vec!["off".into()];
    }
    THINKING_LEVELS
        .iter()
        .filter(|level| {
            let mapped = model
                .thinking_level_map
                .as_ref()
                .and_then(|map| map.get(**level));
            if mapped.is_some_and(|value| value.is_none()) {
                return false;
            }
            if **level == "xhigh" || **level == "max" {
                mapped.is_some()
            } else {
                true
            }
        })
        .map(|level| (*level).to_owned())
        .collect()
}

/// Transcript update modes resolved from exact protocol compatibility flags.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationUpdates {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<ToolUpdate>,
}

/// Resolve transcript update modes from the exact model's protocol
/// capabilities. Mid-conversation system messages are the gate; tool updates
/// then follow the protocol-specific addition rules.
pub fn conversation_updates(model: &PiModel) -> ConversationUpdates {
    if !model.compat_flag("supportsMidConvoSystemMessages") {
        return ConversationUpdates::default();
    }
    let mut updates = ConversationUpdates {
        system_prompt_update: Some("in-history".into()),
        tool_update: None,
    };
    if model.api == "anthropic-messages" && model.compat_flag("supportsMidConvoToolChanges") {
        updates.tool_update = Some(ToolUpdate::InHistory);
    } else if model.api == "openai-completions"
        && model.compat_flag("supportsMidConvoToolAdditions")
    {
        updates.tool_update = Some(ToolUpdate::AdditionOnly);
    } else if matches!(
        model.api.as_str(),
        "openai-responses" | "azure-openai-responses" | "openai-codex-responses"
    ) && (model.compat_flag("supportsAdditionalTools")
        || model.compat_flag("supportsToolSearch"))
    {
        updates.tool_update = Some(ToolUpdate::AdditionOnly);
    }
    updates
}

/// pi-ai api-key auth descriptor used by harness-authenticated routes.
pub fn api_key_auth_descriptor(name: &str) -> Value {
    json!({
        "apiKey": {
            "name": name,
            "resolution": "harness-request-override"
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;

    fn model(api: &str, compat: &[(&str, bool)]) -> PiModel {
        PiModel {
            id: "m".into(),
            name: "m".into(),
            api: api.into(),
            provider: "p".into(),
            base_url: "https://example.test".into(),
            input: vec!["text".into()],
            input_limits: None,
            cost: PiModel::zero_cost(),
            headers: None,
            model_type: None,
            reasoning: true,
            thinking_level_map: None,
            prompt_cache: None,
            context_window: 1,
            max_tokens: 1,
            sampling_params: None,
            sampling_params_by_thinking_level: None,
            compat: Some(
                compat
                    .iter()
                    .map(|(key, value)| ((*key).into(), Value::Bool(*value)))
                    .collect::<Map<_, _>>(),
            ),
            extra: Map::new(),
        }
    }

    #[test]
    fn thinking_levels_follow_pi_ai_defaults() {
        let mut m = model("openai-completions", &[]);
        assert_eq!(
            get_supported_thinking_levels(&m),
            vec!["off", "minimal", "low", "medium", "high"]
        );
        m.thinking_level_map = Some(
            [("xhigh".to_owned(), Some("ultra".to_owned()))]
                .into_iter()
                .collect(),
        );
        assert!(get_supported_thinking_levels(&m).contains(&"xhigh".to_owned()));
        assert!(!get_supported_thinking_levels(&m).contains(&"max".to_owned()));
    }

    #[test]
    fn conversation_update_modes_match_protocol_rules() {
        let anthropic = model(
            "anthropic-messages",
            &[
                ("supportsMidConvoSystemMessages", true),
                ("supportsMidConvoToolChanges", true),
            ],
        );
        let updates = conversation_updates(&anthropic);
        assert_eq!(updates.system_prompt_update.as_deref(), Some("in-history"));
        assert_eq!(updates.tool_update, Some(ToolUpdate::InHistory));

        let responses = model(
            "openai-responses",
            &[
                ("supportsMidConvoSystemMessages", true),
                ("supportsAdditionalTools", true),
            ],
        );
        assert_eq!(
            conversation_updates(&responses).tool_update,
            Some(ToolUpdate::AdditionOnly)
        );
    }
}
