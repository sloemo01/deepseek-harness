//! Construction of the pi-ai provider one configured route registers.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::models::{api_key_auth_descriptor, create_provider};
use super::pi::{PiCost, PiModel, PiProvider};
use crate::units::u084a::model::{PiAiCatalogProvider, PiAiModel};

/// Wire protocols a configured route may name, most-reached first. These are
/// exactly the protocols whose complete configuration is an endpoint, key, and
/// headers in the TypeScript implementation.
pub fn supported_protocols() -> Vec<&'static str> {
    vec![
        "openai-completions",
        "openai-responses",
        "anthropic-messages",
        "google-generative-ai",
    ]
}

/// Api-key auth descriptor for a route the harness authenticates itself.
/// Resolution is request-time: a missing key is deliberately not reported as
/// configured here, because individual protocols own whether authentication
/// is mandatory.
pub fn harness_api_key_auth(name: &str) -> Value {
    api_key_auth_descriptor(name)
}

/// The resolved route facts provider construction reads.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSpec {
    pub provider: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    pub models: Vec<PiModel>,
    #[serde(rename = "namesCredential")]
    pub names_credential: bool,
}

fn object_has_non_null(value: &Value, key: &str) -> bool {
    value.get(key).is_some_and(|member| !member.is_null())
}

/// The auth one route resolves its credential through. Catalog auth is
/// retained unless the catalog offers no api-key method and this profile does
/// name a credential; then the harness method is added beside the catalog's.
pub fn route_auth(spec: &ProviderSpec, catalog: Option<&PiProvider>) -> Value {
    let Some(catalog) = catalog else {
        return harness_api_key_auth(&spec.display_name);
    };
    if object_has_non_null(&catalog.auth, "apiKey") || !spec.names_credential {
        return catalog.auth.clone();
    }
    let mut auth = catalog.auth.clone();
    if let Some(object) = auth.as_object_mut() {
        if let Some(api_key) = harness_api_key_auth(&spec.display_name)
            .get("apiKey")
            .cloned()
        {
            object.insert("apiKey".into(), api_key);
        }
    }
    auth
}

/// Reuse an installed catalog provider with this route's models and identity.
/// `implementation` retains the catalog dispatch identity opaquely; dynamic
/// catalog refresh is deliberately absent because settings own this catalog.
pub fn reuse_catalog_provider(base: &PiProvider, spec: &ProviderSpec) -> PiProvider {
    PiProvider {
        id: spec.provider.clone(),
        name: spec.display_name.clone(),
        base_url: spec.base_url.clone().or_else(|| base.base_url.clone()),
        auth: route_auth(spec, Some(base)),
        models: spec.models.clone(),
        implementation: base
            .implementation
            .clone()
            .or_else(|| Some(base.id.clone())),
    }
}

/// Build the pi-ai provider for one route when its catalog provider is known.
/// Passing `None` is correct for a hand-declared route; catalog integration
/// passes the installed provider so dispatch behavior is reused rather than
/// reconstructed.
pub fn build_provider_with_catalog(
    spec: &ProviderSpec,
    catalog: Option<&PiProvider>,
) -> Result<PiProvider, String> {
    if catalog.is_some() && spec.api.is_none() {
        return Ok(reuse_catalog_provider(catalog.expect("checked"), spec));
    }
    let supported = supported_protocols();
    let Some(api) = spec.api.as_deref().filter(|api| supported.contains(api)) else {
        return Err(format!(
            "llm-pi-ai: provider \"{}\" names api \"{}\", which this build cannot serve; supported protocols are {}",
            spec.provider,
            spec.api.as_deref().unwrap_or(""),
            supported.join(", ")
        ));
    };
    Ok(create_provider(super::models::StaticProviderOptions {
        id: spec.provider.clone(),
        name: spec.display_name.clone(),
        base_url: spec.base_url.clone(),
        auth: route_auth(spec, catalog),
        models: spec.models.clone(),
        api: api.into(),
    }))
}

/// Build a hand-declared provider without catalog integration. This is the
/// exact custom-route path; catalog routes must use
/// [`build_provider_with_catalog`] once the catalog seam is available.
pub fn build_provider(spec: &ProviderSpec) -> Result<PiProvider, String> {
    build_provider_with_catalog(spec, None)
}

/// Structured error used by catalog/profile resolution. The TypeScript class
/// carries no code; retaining a distinct type lets deferred resolution filter
/// exactly these failures.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PiAiCatalogError(pub String);

impl PiAiCatalogError {
    pub fn invalid(provider: &str, detail: impl AsRef<str>) -> Self {
        Self(format!(
            "llm-pi-ai: provider \"{provider}\" {}",
            detail.as_ref()
        ))
    }
}

/// Convert one embedded catalog model into the runtime model vocabulary.
///
/// Field-for-field over the snapshot: typed runtime fields are lifted out of
/// the model's retained upstream members, and everything the runtime does not
/// type stays in `extra`, mirroring the oracle's spread-not-enumerate rule.
/// Catalog metadata the configuration surface cannot restate — per-model
/// request headers are the live example — survives materialization only
/// because this conversion is total.
pub fn pi_model_from_catalog(model: &PiAiModel) -> PiModel {
    let mut extra = model.extra.clone();
    let cost = extra
        .remove("cost")
        .and_then(|value| serde_json::from_value::<PiCost>(value).ok())
        .unwrap_or_else(PiModel::zero_cost);
    let headers = extra
        .remove("headers")
        .and_then(|value| serde_json::from_value::<BTreeMap<String, String>>(value).ok());
    let thinking_level_map = extra
        .remove("thinkingLevelMap")
        .and_then(|value| serde_json::from_value::<BTreeMap<String, Option<String>>>(value).ok());
    let input_limits = extra.remove("inputLimits");
    let model_type = extra
        .remove("type")
        .and_then(|value| value.as_str().map(str::to_owned));
    let prompt_cache = extra.remove("promptCache");
    let sampling_params = extra.remove("samplingParams");
    let sampling_params_by_thinking_level = extra.remove("samplingParamsByThinkingLevel");
    let compat = extra
        .remove("compat")
        .and_then(|value| serde_json::from_value::<Map<String, Value>>(value).ok());
    PiModel {
        id: model.id.clone(),
        name: model.name.clone(),
        api: model.api.clone(),
        provider: model.provider.clone(),
        base_url: model.base_url.clone().unwrap_or_default(),
        input: model
            .input
            .iter()
            .map(|modality| modality.as_str().into())
            .collect(),
        input_limits,
        cost,
        headers,
        model_type,
        reasoning: model.reasoning,
        thinking_level_map,
        prompt_cache,
        context_window: model.context_window.unwrap_or_default() as u64,
        max_tokens: model.max_tokens.unwrap_or_default() as u64,
        sampling_params,
        sampling_params_by_thinking_level,
        compat,
        extra,
    }
}

/// Convert one embedded catalog provider into the runtime provider vocabulary.
///
/// The auth descriptor is structural only: pi-ai's resolution behavior stays
/// upstream, while presence and display names — the facts `routeAuth` and the
/// configurable-provider directory read — are reproduced exactly.
pub fn pi_provider_from_catalog(provider: &PiAiCatalogProvider) -> PiProvider {
    let mut converted = pi_provider_descriptor_from_catalog(provider);
    converted.models = provider
        .chat_models
        .iter()
        .map(pi_model_from_catalog)
        .collect();
    converted
}

/// The catalog provider descriptor without its models, for surfaces that read
/// only endpoint and auth facts. Keeping the models out is what lets those
/// surfaces stay cheap over a thousand-model snapshot.
pub fn pi_provider_descriptor_from_catalog(provider: &PiAiCatalogProvider) -> PiProvider {
    let mut auth = Map::new();
    if let Some(name) = &provider.api_key_name {
        auth.insert("apiKey".into(), json!({ "name": name }));
    }
    if provider.has_oauth {
        auth.insert(
            "oauth".into(),
            json!({ "name": provider.oauth_name.clone().unwrap_or_default() }),
        );
    }
    PiProvider {
        id: provider.id.clone(),
        name: provider.name.clone(),
        base_url: provider.base_url.clone(),
        auth: Value::Object(auth),
        models: Vec::new(),
        implementation: Some(provider.id.clone()),
    }
}

/// Serialize provider construction facts in the same shape diagnostics and
/// tests use when comparing registrations.
pub fn provider_fact(provider: &PiProvider) -> Value {
    json!({
        "id": provider.id,
        "name": provider.name,
        "baseUrl": provider.base_url,
        "implementation": provider.implementation,
        "models": provider.models,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::units::u084c::pi::PiCost;

    fn model(api: &str) -> PiModel {
        PiModel {
            id: "m".into(),
            name: "m".into(),
            api: api.into(),
            provider: "p".into(),
            base_url: "https://example.test/v1".into(),
            input: vec!["text".into()],
            input_limits: None,
            cost: PiCost {
                input: 0.0,
                output: 0.0,
                cache_read: 0.0,
                cache_write: 0.0,
                total: None,
            },
            headers: None,
            model_type: None,
            reasoning: false,
            thinking_level_map: None,
            prompt_cache: None,
            context_window: 1,
            max_tokens: 1,
            sampling_params: None,
            sampling_params_by_thinking_level: None,
            compat: None,
            extra: Default::default(),
        }
    }

    fn spec() -> ProviderSpec {
        ProviderSpec {
            provider: "route".into(),
            display_name: "Route".into(),
            api: Some("openai-completions".into()),
            base_url: Some("https://example.test/v1".into()),
            models: vec![model("openai-completions")],
            names_credential: true,
        }
    }

    #[test]
    fn supported_protocol_order_is_stable() {
        assert_eq!(supported_protocols()[0], "openai-completions");
        assert_eq!(supported_protocols().len(), 4);
    }

    #[test]
    fn hand_declared_provider_uses_harness_auth_and_protocol() {
        let provider = build_provider(&spec()).unwrap();
        assert_eq!(
            provider.implementation.as_deref(),
            Some("openai-completions")
        );
        assert!(provider.auth.get("apiKey").is_some());
    }

    #[test]
    fn catalog_reuse_preserves_implementation_and_catalog_auth() {
        let catalog = PiProvider {
            id: "catalog".into(),
            name: "Catalog".into(),
            base_url: Some("https://catalog.example".into()),
            auth: json!({"apiKey":{"name":"Catalog key"},"oauth":{"name":"Catalog oauth"}}),
            models: vec![],
            implementation: Some("native-catalog".into()),
        };
        let mut spec = spec();
        spec.api = None;
        let provider = build_provider_with_catalog(&spec, Some(&catalog)).unwrap();
        assert_eq!(provider.implementation.as_deref(), Some("native-catalog"));
        assert!(provider.auth.get("oauth").is_some());
    }
}
