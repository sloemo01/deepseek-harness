//! Exact route-catalog materialization semantics from `packages/llm/llm-pi-ai/src/catalog.ts`.

use std::error::Error;
use std::fmt::{Display, Formatter};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::model::{PiAiModality, PiAiModel, THINKING_LEVELS, catalog_models, catalog_provider};

/// Wire-compatibility switches exactly as configured, preserving declaration order.
pub type PiAiCompatProfile = IndexMap<String, Value>;

/// Selectable reasoning efforts: keys are levels and values their wire spellings.
pub type PiAiReasoningEfforts = IndexMap<String, Value>;

/// Tri-state needed because a valueless YAML/schemastery member arrives as null,
/// while an absent member means inheritance.
#[derive(Clone, Debug, PartialEq)]
pub enum ReasoningEffortsSetting {
    Absent,
    Null,
    False,
    Declared(PiAiReasoningEfforts),
    Other(Value),
}

impl Default for ReasoningEffortsSetting {
    fn default() -> Self {
        Self::Absent
    }
}

impl Serialize for ReasoningEffortsSetting {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent | Self::Null => Value::Null.serialize(serializer),
            Self::False => false.serialize(serializer),
            Self::Declared(map) => map.serialize(serializer),
            Self::Other(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ReasoningEffortsSetting {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(match value {
            Value::Null => Self::Null,
            Value::Bool(false) => Self::False,
            Value::Object(object) => Self::Declared(object.into_iter().collect()),
            other => Self::Other(other),
        })
    }
}

/// One configured model entry: an id plus the catalog fields it overrides.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiModelProfile {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<PiAiModality>>,
    #[serde(default, skip_serializing_if = "ReasoningEffortsSetting::is_absent")]
    pub reasoning_efforts: ReasoningEffortsSetting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
}

impl ReasoningEffortsSetting {
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

/// Customization of one installed catalog model; the id lives in the override dict key.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiModelOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<PiAiModality>>,
    #[serde(default, skip_serializing_if = "ReasoningEffortsSetting::is_absent")]
    pub reasoning_efforts: ReasoningEffortsSetting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    /// Unknown keys are retained at the parser boundary so a smuggled `id` is rejected loudly.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PiAiModelOverride {
    fn with_id(&self, id: String) -> PiAiModelProfile {
        PiAiModelProfile {
            id,
            name: self.name.clone(),
            context_window: self.context_window,
            max_tokens: self.max_tokens,
            input: self.input.clone(),
            reasoning_efforts: self.reasoning_efforts.clone(),
            compat: self.compat.clone(),
        }
    }
}

/// Route-level facts model materialization reads.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RouteCatalogRequest {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<PiAiModelProfile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_overrides: Option<IndexMap<String, PiAiModelOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    pub default_context_window: f64,
    pub default_max_tokens: f64,
    pub default_input: Vec<PiAiModality>,
}

/// An expected configuration failure that stored-catalog reads may retain for repair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PiAiCatalogError(pub String);

impl Display for PiAiCatalogError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PiAiCatalogError {}

fn invalid<T>(provider: &str, detail: impl AsRef<str>) -> Result<T, PiAiCatalogError> {
    Err(PiAiCatalogError(format!(
        "llm-pi-ai: provider \"{provider}\" {}",
        detail.as_ref()
    )))
}

/// Absent and empty modality lists both state no answer.
pub fn declared_input(configured: Option<&[PiAiModality]>) -> Option<Vec<PiAiModality>> {
    configured
        .filter(|input| !input.is_empty())
        .map(<[_]>::to_vec)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompatDisposition {
    Offer,
    Withhold,
}

const COMPLETIONS_COMPAT_GATE: &[(&str, CompatDisposition)] = &[
    ("supportsStore", CompatDisposition::Offer),
    ("supportsDeveloperRole", CompatDisposition::Offer),
    ("supportsReasoningEffort", CompatDisposition::Offer),
    ("supportsUsageInStreaming", CompatDisposition::Offer),
    ("supportsFinishReason", CompatDisposition::Offer),
    ("maxTokensField", CompatDisposition::Offer),
    ("requiresToolResultName", CompatDisposition::Offer),
    ("requiresAssistantAfterToolResult", CompatDisposition::Offer),
    ("requiresThinkingAsText", CompatDisposition::Offer),
    (
        "requiresReasoningContentOnAssistantMessages",
        CompatDisposition::Offer,
    ),
    ("thinkingFormat", CompatDisposition::Offer),
    ("chatTemplateKwargs", CompatDisposition::Offer),
    ("chatTemplateArgs", CompatDisposition::Offer),
    ("supportsThinkingTokenBudget", CompatDisposition::Offer),
    ("thinkingTokenBudgetField", CompatDisposition::Offer),
    ("vllmPriority", CompatDisposition::Offer),
    ("supportsStrictMode", CompatDisposition::Offer),
    ("cacheControlFormat", CompatDisposition::Offer),
    ("supportsLongCacheRetention", CompatDisposition::Offer),
    ("openRouterRouting", CompatDisposition::Withhold),
    ("vercelGatewayRouting", CompatDisposition::Withhold),
    ("zaiToolStream", CompatDisposition::Withhold),
    ("supportsOpenAIGrammarTools", CompatDisposition::Withhold),
    ("sendSessionAffinityHeaders", CompatDisposition::Withhold),
    (
        "supportsMidConvoSystemMessages",
        CompatDisposition::Withhold,
    ),
    ("supportsMidConvoToolAdditions", CompatDisposition::Withhold),
    ("sessionAffinityFormat", CompatDisposition::Withhold),
];

const RESPONSES_COMPAT_GATE: &[(&str, CompatDisposition)] = &[
    ("supportsDeveloperRole", CompatDisposition::Offer),
    ("supportsMaxOutputTokens", CompatDisposition::Offer),
    ("supportsStrictMode", CompatDisposition::Offer),
    ("supportsLongCacheRetention", CompatDisposition::Offer),
    ("sessionAffinityFormat", CompatDisposition::Withhold),
    ("supportsOpenAIGrammarTools", CompatDisposition::Withhold),
    ("supportsAdditionalTools", CompatDisposition::Withhold),
    ("supportsToolSearch", CompatDisposition::Withhold),
    (
        "supportsExplicitPromptCacheMode",
        CompatDisposition::Withhold,
    ),
    (
        "supportsMidConvoSystemMessages",
        CompatDisposition::Withhold,
    ),
    ("supportsMidConvoEffort", CompatDisposition::Withhold),
];

const ANTHROPIC_COMPAT_GATE: &[(&str, CompatDisposition)] = &[
    ("supportsEagerToolInputStreaming", CompatDisposition::Offer),
    ("supportsLongCacheRetention", CompatDisposition::Offer),
    ("supportsCacheControlOnTools", CompatDisposition::Offer),
    ("supportsTemperature", CompatDisposition::Offer),
    ("forceAdaptiveThinking", CompatDisposition::Offer),
    ("allowEmptySignature", CompatDisposition::Offer),
    ("supportsStrictTools", CompatDisposition::Offer),
    ("sendSessionAffinityHeaders", CompatDisposition::Withhold),
    ("sessionAffinityFormat", CompatDisposition::Withhold),
    (
        "supportsMidConvoSystemMessages",
        CompatDisposition::Withhold,
    ),
    ("supportsMidConvoToolChanges", CompatDisposition::Withhold),
    ("supportsMidConvoEffort", CompatDisposition::Withhold),
    ("allowedFallbackModels", CompatDisposition::Withhold),
];

const BEDROCK_COMPAT_GATE: &[(&str, CompatDisposition)] =
    &[("supportsStrictMode", CompatDisposition::Offer)];

const MISTRAL_COMPAT_GATE: &[(&str, CompatDisposition)] = &[(
    "supportsMidConvoSystemMessages",
    CompatDisposition::Withhold,
)];

const COMPAT_GATES: &[(&str, &[(&str, CompatDisposition)])] = &[
    ("mistral-conversations", MISTRAL_COMPAT_GATE),
    ("openai-completions", COMPLETIONS_COMPAT_GATE),
    ("openai-responses", RESPONSES_COMPAT_GATE),
    ("azure-openai-responses", RESPONSES_COMPAT_GATE),
    ("openai-codex-responses", RESPONSES_COMPAT_GATE),
    ("anthropic-messages", ANTHROPIC_COMPAT_GATE),
    ("bedrock-converse-stream", BEDROCK_COMPAT_GATE),
];

/// The compat gate of one resolved protocol.
fn compat_gate(api: &str) -> Option<&'static [(&'static str, CompatDisposition)]> {
    COMPAT_GATES
        .iter()
        .find_map(|(name, gate)| (*name == api).then_some(*gate))
}

/// The compat entries carrying a value, in declaration order.
pub fn configured_compat_entries(compat: Option<&PiAiCompatProfile>) -> Vec<(String, Value)> {
    compat
        .into_iter()
        .flatten()
        .filter(|(_, value)| !(value.is_object() && value.as_object().is_some_and(Map::is_empty)))
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect()
}

/// Protocols offering one compat field, in gate order.
pub fn compat_protocols(field: &str) -> Vec<String> {
    COMPAT_GATES
        .iter()
        .filter(|(_, gate)| {
            gate.iter().any(|(name, disposition)| {
                *name == field && *disposition == CompatDisposition::Offer
            })
        })
        .map(|(api, _)| (*api).to_owned())
        .collect()
}

/// The compat fields one protocol offers.
pub fn offered_compat_fields(api: &str) -> Vec<String> {
    compat_gate(api)
        .into_iter()
        .flatten()
        .filter(|(_, disposition)| *disposition == CompatDisposition::Offer)
        .map(|(field, _)| (*field).to_owned())
        .collect()
}

/// Every offered field name, deduplicated, in gate order.
pub fn all_offered_compat_fields() -> Vec<String> {
    let mut fields = Vec::<String>::new();
    for (api, _) in COMPAT_GATES {
        for field in offered_compat_fields(api) {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
    }
    fields
}

fn compat_declared(field: &str) -> bool {
    COMPAT_GATES
        .iter()
        .any(|(_, gate)| gate.iter().any(|(name, _)| *name == field))
}

/// Reject a compat key no protocol offers, before any protocol is resolved.
pub fn assert_offered_compat_fields(
    provider: &str,
    site: &str,
    compat: Option<&PiAiCompatProfile>,
) -> Result<(), PiAiCatalogError> {
    for (field, value) in compat.into_iter().flatten() {
        if compat_protocols(field).is_empty() {
            if compat_declared(field) {
                return invalid(
                    provider,
                    format!(
                        "{site} sets compat \"{field}\", which is not configurable here: pi-ai's installed catalog sets it for the vendors that need it, so name that provider as the route instead"
                    ),
                );
            }
            return invalid(
                provider,
                format!(
                    "{site} sets compat \"{field}\", which no wire protocol declares; the configurable switches are {}",
                    all_offered_compat_fields().join(", ")
                ),
            );
        }
        if value.is_null() {
            return invalid(
                provider,
                format!(
                    "{site} sets compat \"{field}\" with no value; give it one, or remove the key to leave the field to the next layer — the installed catalog entry, then pi-ai's own detection"
                ),
            );
        }
    }
    Ok(())
}

/// The one wire protocol a catalog route's shipped models agree on.
pub fn shared_catalog_api(defaults: &IndexMap<String, PiAiModel>) -> Option<String> {
    let mut apis = Vec::<&str>::new();
    for model in defaults.values() {
        if !apis.contains(&model.api.as_str()) {
            apis.push(model.api.as_str());
        }
    }
    (apis.len() == 1).then(|| apis[0].to_owned())
}

struct ModelReasoning {
    reasoning: bool,
    thinking_level_map: Option<IndexMap<String, Value>>,
}

fn resolve_model_reasoning(
    provider: &str,
    entry: &PiAiModelProfile,
    base: Option<&PiAiModel>,
) -> Result<ModelReasoning, PiAiCatalogError> {
    match &entry.reasoning_efforts {
        ReasoningEffortsSetting::Absent => Ok(ModelReasoning {
            reasoning: base.is_some_and(|base| base.reasoning),
            thinking_level_map: None,
        }),
        ReasoningEffortsSetting::False => Ok(ModelReasoning {
            reasoning: false,
            thinking_level_map: None,
        }),
        ReasoningEffortsSetting::Null => invalid(
            provider,
            format!(
                "model \"{}\" has an empty reasoningEfforts; declare the offered levels, set false for a non-reasoning model, or omit the field to keep the installed catalog's capability",
                entry.id
            ),
        ),
        ReasoningEffortsSetting::Declared(efforts) => {
            if efforts.is_empty() {
                return invalid(
                    provider,
                    format!(
                        "model \"{}\" has an empty reasoningEfforts; declare the offered levels, set false for a non-reasoning model, or omit the field to keep the installed catalog's capability",
                        entry.id
                    ),
                );
            }
            let mut declared = Vec::new();
            for level in THINKING_LEVELS {
                if let Some(wire) = efforts.get(level) {
                    declared.push((level, wire));
                }
            }
            for (level, wire) in &declared {
                if wire.is_null() {
                    if *level != "off" {
                        return invalid(
                            provider,
                            format!(
                                "model \"{}\" reasoningEfforts.{level} needs the wire value dispatch should send; only \"off\" may leave it empty",
                                entry.id
                            ),
                        );
                    }
                } else if wire.as_str().is_some_and(str::is_empty) {
                    return invalid(
                        provider,
                        format!(
                            "model \"{}\" reasoningEfforts.{level} must not be an empty string",
                            entry.id
                        ),
                    );
                }
            }
            if !declared.iter().any(|(level, _)| *level != "off") {
                return invalid(
                    provider,
                    format!(
                        "model \"{}\" reasoningEfforts offers no level beyond \"off\"; declare a thinking level, or set reasoningEfforts to false for a non-reasoning model",
                        entry.id
                    ),
                );
            }
            let mut map = IndexMap::new();
            for level in THINKING_LEVELS {
                match efforts.get(level) {
                    None => {
                        map.insert(level.to_owned(), Value::Null);
                    }
                    Some(wire) if !wire.is_null() => {
                        map.insert(level.to_owned(), wire.clone());
                    }
                    _ => {}
                }
            }
            Ok(ModelReasoning {
                reasoning: true,
                thinking_level_map: Some(map),
            })
        }
        // Outside the typed union. Treat it exactly like the shapeless empty
        // declaration path rather than silently applying provider detection.
        ReasoningEffortsSetting::Other(_) => invalid(
            provider,
            format!(
                "model \"{}\" has an empty reasoningEfforts; declare the offered levels, set false for a non-reasoning model, or omit the field to keep the installed catalog's capability",
                entry.id
            ),
        ),
    }
}

fn resolve_model_compat(
    provider: &str,
    entry: &PiAiModelProfile,
    route: Option<&PiAiCompatProfile>,
    base: Option<&PiAiModel>,
    api: &str,
) -> Result<Option<IndexMap<String, Value>>, PiAiCatalogError> {
    let gate = compat_gate(api);
    let mut configured = IndexMap::<String, Value>::new();
    for (field, value) in configured_compat_entries(route) {
        let offered = gate.is_some_and(|gate| {
            gate.iter().any(|(name, disposition)| {
                *name == field && *disposition == CompatDisposition::Offer
            })
        });
        if offered {
            configured.insert(field, value);
        }
    }
    if let Some(entry_compat) = &entry.compat {
        for (field, value) in configured_compat_entries(Some(entry_compat)) {
            let offered = gate.is_some_and(|gate| {
                gate.iter().any(|(name, disposition)| {
                    *name == field && *disposition == CompatDisposition::Offer
                })
            });
            if !offered {
                let offered_fields = offered_compat_fields(api);
                return invalid(
                    provider,
                    format!(
                        "model \"{}\" sets compat \"{field}\", but its api is \"{api}\", which does not take it; that switch exists on {}, and \"{api}\" offers {}",
                        entry.id,
                        compat_protocols(&field).join(", "),
                        if offered_fields.is_empty() {
                            "no configurable compat".to_owned()
                        } else {
                            offered_fields.join(", ")
                        }
                    ),
                );
            }
            configured.insert(field, value);
        }
    }
    if configured.is_empty() {
        return Ok(None);
    }
    let mut merged = IndexMap::new();
    if base.is_some_and(|base| base.api == api) {
        if let Some(inherited) = base.and_then(PiAiModel::compat) {
            for (field, value) in inherited {
                merged.insert(field.clone(), value.clone());
            }
        }
    }
    for (field, value) in configured {
        merged.insert(field, value);
    }
    Ok(Some(merged))
}

/// One route's materialized catalog, plus the request caps its profile chose.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RouteCatalog {
    pub models: Vec<PiAiModel>,
    pub model_errors: IndexMap<String, String>,
    pub configured_max_tokens: IndexMap<String, f64>,
}

/// Strict writes reject every error; deferred reads retain model diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogValidation {
    Strict,
    Deferred,
}

impl Default for CatalogValidation {
    fn default() -> Self {
        Self::Strict
    }
}

fn positive_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value > 0.0
}

fn no_cost() -> Value {
    json!({"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0})
}

/// Materialize one route's catalog by merging installed catalog defaults under configured entries.
pub fn resolve_route_models(
    request: &RouteCatalogRequest,
    validation: CatalogValidation,
) -> Result<RouteCatalog, PiAiCatalogError> {
    let provider = request.provider.as_str();
    let defaults = catalog_models(provider);
    let provider_base_url =
        catalog_provider(provider).and_then(|provider| provider.base_url.as_deref());
    let configured = request.models.clone().unwrap_or_default();
    let overrides = request.model_overrides.clone().unwrap_or_default();
    let mut model_errors = IndexMap::<String, String>::new();

    for (id, model_override) in &overrides {
        if id.is_empty() {
            return invalid(
                provider,
                "has a modelOverrides entry with an empty model id",
            );
        }
        if defaults.is_empty() {
            return invalid(
                provider,
                format!(
                    "sets modelOverrides for \"{id}\", but the installed catalog does not describe this route; a declared route spells every model out in its models list"
                ),
            );
        }
        if !configured.is_empty() {
            return invalid(
                provider,
                format!(
                    "sets modelOverrides for \"{id}\" beside a models list; models already replaces the served catalog, so declare the fields on its entries"
                ),
            );
        }
        if !defaults.contains_key(id) {
            let message = format!(
                "modelOverrides names \"{id}\", which the installed catalog does not describe"
            );
            if validation == CatalogValidation::Strict {
                return invalid(provider, message);
            }
            model_errors.insert(
                id.clone(),
                format!("llm-pi-ai: provider \"{provider}\" {message}"),
            );
        }
        if model_override.extra.contains_key("id") {
            return invalid(
                provider,
                format!("modelOverrides entry \"{id}\" sets \"id\", which is the dict key"),
            );
        }
    }

    let entries: Vec<PiAiModelProfile> = if !configured.is_empty() {
        configured
    } else {
        defaults
            .values()
            .map(|model| {
                overrides
                    .get(&model.id)
                    .map(|entry| entry.with_id(model.id.clone()))
                    .unwrap_or(PiAiModelProfile {
                        id: model.id.clone(),
                        name: None,
                        context_window: None,
                        max_tokens: None,
                        input: None,
                        reasoning_efforts: ReasoningEffortsSetting::Absent,
                        compat: None,
                    })
            })
            .collect()
    };
    if entries.is_empty() {
        return invalid(
            provider,
            "resolves no models; the installed catalog does not describe this route, so its models must be listed in configuration",
        );
    }

    let route_api = shared_catalog_api(&defaults);
    assert_offered_compat_fields(provider, "route", request.compat.as_ref())?;
    let mut seen = Vec::<String>::new();
    let mut configured_max_tokens = IndexMap::<String, f64>::new();

    let resolve_entry = |entry: &PiAiModelProfile,
                         seen: &mut Vec<String>,
                         configured_max_tokens: &mut IndexMap<String, f64>|
     -> Result<PiAiModel, PiAiCatalogError> {
        assert_offered_compat_fields(
            provider,
            &format!("model \"{}\"", entry.id),
            entry.compat.as_ref(),
        )?;
        if entry.id.is_empty() {
            return invalid(provider, "has a model with an empty id");
        }
        if seen.contains(&entry.id) {
            return invalid(
                provider,
                format!("lists model \"{}\" more than once", entry.id),
            );
        }
        seen.push(entry.id.clone());
        let base = defaults.get(&entry.id);
        let api = request
            .api
            .clone()
            .or_else(|| base.map(|base| base.api.clone()))
            .or_else(|| route_api.clone());
        let Some(api) = api else {
            return invalid(
                provider,
                format!(
                    "model \"{}\" needs an api; the installed catalog does not describe it, so set the route's api to the wire protocol its endpoint speaks",
                    entry.id
                ),
            );
        };
        let base_url = request
            .base_url
            .clone()
            .or_else(|| base.and_then(|base| base.base_url.clone()))
            .or_else(|| provider_base_url.map(str::to_owned));
        let Some(base_url) = base_url else {
            return invalid(
                provider,
                format!(
                    "model \"{}\" needs a baseURL; the installed catalog does not describe this route",
                    entry.id
                ),
            );
        };
        let context_window = entry
            .context_window
            .or_else(|| base.and_then(|base| base.context_window))
            .unwrap_or(request.default_context_window);
        if !positive_integer(context_window) {
            return invalid(
                provider,
                format!(
                    "model \"{}\" contextWindow must be a positive integer",
                    entry.id
                ),
            );
        }
        let max_tokens = entry
            .max_tokens
            .or_else(|| base.and_then(|base| base.max_tokens))
            .unwrap_or(request.default_max_tokens);
        if !positive_integer(max_tokens) {
            return invalid(
                provider,
                format!(
                    "model \"{}\" maxTokens must be a positive integer",
                    entry.id
                ),
            );
        }
        if let Some(max) = entry.max_tokens {
            configured_max_tokens.insert(entry.id.clone(), max);
        }

        let mut model = base.cloned().unwrap_or(PiAiModel {
            id: entry.id.clone(),
            name: entry.id.clone(),
            api: api.clone(),
            base_url: Some(base_url.clone()),
            provider: provider.to_owned(),
            reasoning: false,
            input: Vec::new(),
            context_window: None,
            max_tokens: None,
            extra: Map::new(),
        });
        model.id = entry.id.clone();
        model.name = entry
            .name
            .clone()
            .or_else(|| base.map(|base| base.name.clone()))
            .unwrap_or_else(|| entry.id.clone());
        model.api = api.clone();
        model.provider = provider.to_owned();
        model.base_url = Some(base_url);
        model.input = declared_input(entry.input.as_deref())
            .or_else(|| base.map(|base| base.input.clone()))
            .unwrap_or_else(|| request.default_input.clone());
        if model.cost().is_none() {
            model.extra.insert("cost".into(), no_cost());
        }
        model.context_window = Some(context_window);
        model.max_tokens = Some(max_tokens);

        let reasoning = resolve_model_reasoning(provider, entry, base)?;
        model.set_reasoning_resolution(reasoning.reasoning, reasoning.thinking_level_map);
        if let Some(compat) =
            resolve_model_compat(provider, entry, request.compat.as_ref(), base, &api)?
        {
            model.set_compat(compat);
        }
        Ok(model)
    };

    let mut models = Vec::new();
    for entry in &entries {
        let mut entry_seen = seen.clone();
        match resolve_entry(entry, &mut entry_seen, &mut configured_max_tokens) {
            Ok(model) => {
                seen = entry_seen;
                models.push(model);
            }
            Err(error) => {
                if validation == CatalogValidation::Strict {
                    return Err(error);
                }
                seen = entry_seen;
                model_errors.insert(entry.id.clone(), error.0);
            }
        }
    }

    // A later duplicate invalidates the id, including an earlier resolved entry.
    let serviceable_models: Vec<_> = models
        .into_iter()
        .filter(|model| !model_errors.contains_key(&model.id))
        .collect();
    for (field, _) in configured_compat_entries(request.compat.as_ref()) {
        let takers = compat_protocols(&field);
        if serviceable_models
            .iter()
            .any(|model| takers.contains(&model.api))
        {
            continue;
        }
        return invalid(
            provider,
            format!(
                "sets compat \"{field}\", but no model on the route speaks a protocol that takes it; it exists on {}",
                takers.join(", ")
            ),
        );
    }
    Ok(RouteCatalog {
        models: serviceable_models,
        configured_max_tokens,
        model_errors,
    })
}

/// Selectable reasoning levels from pi-ai's public model metadata, in escalation order.
pub fn supported_thinking_levels(model: &PiAiModel) -> Vec<String> {
    if !model.reasoning {
        return vec!["off".into()];
    }
    THINKING_LEVELS
        .iter()
        .filter(|level| {
            let mapped = model.thinking_level_map().and_then(|map| map.get(**level));
            if mapped.is_some_and(Value::is_null) {
                return false;
            }
            if **level == "xhigh" || **level == "max" {
                return mapped.is_some();
            }
            true
        })
        .map(|level| (*level).to_owned())
        .collect()
}

/// Transcript update modes implied by protocol compat flags.
pub fn conversation_updates(model: &PiAiModel) -> (Option<&'static str>, Option<&'static str>) {
    let Some(compat) = model.compat() else {
        return (None, None);
    };
    if compat
        .get("supportsMidConvoSystemMessages")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return (None, None);
    }
    let tool_update = if model.api == "anthropic-messages"
        && compat
            .get("supportsMidConvoToolChanges")
            .and_then(Value::as_bool)
            == Some(true)
    {
        Some("in-history")
    } else if model.api == "openai-completions"
        && compat
            .get("supportsMidConvoToolAdditions")
            .and_then(Value::as_bool)
            == Some(true)
    {
        Some("addition-only")
    } else if matches!(
        model.api.as_str(),
        "openai-responses" | "azure-openai-responses" | "openai-codex-responses"
    ) && (compat
        .get("supportsAdditionalTools")
        .and_then(Value::as_bool)
        == Some(true)
        || compat.get("supportsToolSearch").and_then(Value::as_bool) == Some(true))
    {
        Some("addition-only")
    } else {
        None
    };
    (Some("in-history"), tool_update)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u084a::model::catalog_models;

    fn request(provider: &str, models: Vec<PiAiModelProfile>) -> RouteCatalogRequest {
        RouteCatalogRequest {
            provider: provider.into(),
            api: Some("openai-completions".into()),
            base_url: Some("https://acme.test".into()),
            models: Some(models),
            model_overrides: None,
            compat: None,
            default_context_window: 1_000_000.0,
            default_max_tokens: 128_000.0,
            default_input: vec![PiAiModality::Text],
        }
    }

    fn entry(id: &str) -> PiAiModelProfile {
        PiAiModelProfile {
            id: id.into(),
            name: None,
            context_window: None,
            max_tokens: None,
            input: None,
            reasoning_efforts: ReasoningEffortsSetting::Absent,
            compat: None,
        }
    }

    #[test]
    fn catalog_exposes_installed_providers_and_models_in_order() {
        let ids = super::super::model::catalog_provider_ids();
        assert_eq!(ids.first().map(String::as_str), Some("amazon-bedrock"));
        assert!(ids.contains(&"deepseek".to_owned()));
        let deepseek = catalog_models("deepseek");
        assert!(deepseek.contains_key("deepseek-flash"));
        assert_eq!(deepseek["deepseek-flash"].api, "openai-completions");
    }

    #[test]
    fn capacities_and_modalities_fall_back_in_oracle_order() {
        let mut seeing = entry("seeing");
        seeing.input = Some(vec![PiAiModality::Text, PiAiModality::Image]);
        let catalog = resolve_route_models(
            &request("acme", vec![entry("bare"), seeing]),
            CatalogValidation::Strict,
        )
        .unwrap();
        assert_eq!(catalog.models[0].context_window, Some(1_000_000.0));
        assert_eq!(catalog.models[0].max_tokens, Some(128_000.0));
        assert_eq!(catalog.models[0].input, vec![PiAiModality::Text]);
        assert_eq!(
            catalog.models[1].input,
            vec![PiAiModality::Text, PiAiModality::Image]
        );
    }

    #[test]
    fn reasoning_map_pins_undeclared_levels_unsupported() {
        let mut model = entry("m");
        model.reasoning_efforts = ReasoningEffortsSetting::Declared(IndexMap::from([
            ("off".to_owned(), Value::Null),
            ("high".to_owned(), Value::String("high".into())),
        ]));
        let catalog =
            resolve_route_models(&request("acme", vec![model]), CatalogValidation::Strict).unwrap();
        let map = catalog.models[0].thinking_level_map().unwrap();
        assert!(!map.contains_key("off"));
        assert_eq!(map.get("high"), Some(&Value::String("high".into())));
        assert_eq!(map.get("low"), Some(&Value::Null));
    }

    #[test]
    fn duplicate_invalidates_both_entries_in_deferred_mode() {
        let result = resolve_route_models(
            &request("acme", vec![entry("m"), entry("m")]),
            CatalogValidation::Deferred,
        )
        .unwrap();
        assert!(result.models.is_empty());
        assert!(result.model_errors.contains_key("m"));
    }

    #[test]
    fn unknown_compat_is_rejected_with_offered_vocabulary() {
        let mut model = entry("m");
        model.compat = Some(IndexMap::from([(
            "supportsDevelperRole".to_owned(),
            Value::Bool(false),
        )]));
        let error = resolve_route_models(&request("acme", vec![model]), CatalogValidation::Strict)
            .unwrap_err();
        assert!(error.0.contains("no wire protocol declares"));
        assert!(error.0.contains("supportsDeveloperRole"));
    }
}
