//! Projection of the live LLM registry into the browser model catalog.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::wire::{
    ModelCatalog, ModelCatalogFailure, ModelCatalogModel, ModelProviderGroup, ModelReasoning,
    ModelReasoningEffort, ModelSelection,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures::future::join_all;
use dsh_prelude::serde_json::Value;

/// Provider identity advertised by the LLM registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmProviderInfo {
    pub id: String,
    pub name: String,
}

/// Model identity and display metadata before exact route resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmModelListEntry {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub badge: Option<Value>,
}

/// Reasoning metadata returned by exact model-route resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmResolvedReasoning {
    pub efforts: Vec<ModelReasoningEffort>,
    pub default_effort: Option<String>,
}

/// Exact model metadata needed by the Session Controller.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmResolvedModel {
    pub reasoning: Option<LlmResolvedReasoning>,
    pub input_modalities: Option<Vec<String>>,
}

/// Narrow seam the Session Controller needs from the LLM registry.
///
/// Integration point: the Rust LLM registry unit must provide an adapter with
/// these exact semantics. Provider failures are isolated per provider when
/// building a catalog, while exact availability checks surface the failure as
/// `session/model-unavailable`.
#[async_trait]
pub trait LlmRegistryFacade: Send + Sync {
    fn list_providers(&self) -> Vec<LlmProviderInfo>;
    async fn list_models(&self, provider: &str) -> Result<Vec<LlmModelListEntry>, String>;
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModel, String>;
}

/// Settings facade used only for provider credential discovery.
pub trait SettingsFacade: Send + Sync {
    /// Return redacted settings as namespace -> arbitrary JSON value.
    fn describe_redacted(&self) -> Vec<(String, Value)>;
}

/// Credentials facade used only for provider credential discovery.
#[async_trait]
pub trait CredentialsFacade: Send + Sync {
    async fn configured(&self, credential_ref: &str) -> bool;
}

/// Configurable provider credential path supplied by the LLM registry owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurableProviderSettings {
    pub provider: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
}

/// Build the browser model catalog without requiring a Session.
pub async fn build_model_catalog(
    llm: &dyn LlmRegistryFacade,
    default_selection: &ModelSelection,
) -> ModelCatalog {
    let providers = llm.list_providers();
    let loaded = join_all(
        providers
            .iter()
            .map(|provider| load_provider_group(llm, provider)),
    )
    .await;
    let mut groups = Vec::new();
    let mut failures = Vec::new();
    for (provider, result) in providers.into_iter().zip(loaded) {
        match result {
            Ok(group) if !group.models.is_empty() => groups.push(group),
            Ok(_) => {}
            Err(message) => failures.push(ModelCatalogFailure {
                id: provider.id,
                name: provider.name,
                message,
            }),
        }
    }
    ModelCatalog {
        default: default_selection.clone(),
        routable_providers: groups.iter().map(|group| group.id.clone()).collect(),
        groups,
        failures,
    }
}

async fn load_provider_group(
    llm: &dyn LlmRegistryFacade,
    provider: &LlmProviderInfo,
) -> Result<ModelProviderGroup, String> {
    let models = llm.list_models(&provider.id).await?;
    let entries = join_all(models.into_iter().map(|model| async move {
        let resolved = llm.resolve_model_info(&provider.id, &model.id).await?;
        let reasoning = resolved.reasoning.map(|reasoning| ModelReasoning {
            efforts: reasoning.efforts,
            default_effort: reasoning.default_effort,
        });
        Ok::<ModelCatalogModel, String>(ModelCatalogModel {
            id: model.id,
            name: model.name,
            description: model.description,
            reasoning,
            badge: model.badge,
        })
    }))
    .await
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;
    Ok(ModelProviderGroup {
        id: provider.id.clone(),
        name: provider.name.clone(),
        models: entries,
    })
}

/// Check a GUI selection against the current available provider catalog.
pub async fn model_available(
    llm: &dyn LlmRegistryFacade,
    selection: &ModelSelection,
) -> RemoteResult<bool> {
    if !llm
        .list_providers()
        .iter()
        .any(|provider| provider.id == selection.provider)
    {
        return Ok(false);
    }
    let models = llm
        .list_models(&selection.provider)
        .await
        .map_err(|message| {
            RemoteError::new(
                "session/model-unavailable",
                message,
                dsh_prelude::serde_json::json!({
                    "provider": selection.provider,
                    "model": selection.model,
                }),
            )
        })?;
    Ok(models.iter().any(|model| model.id == selection.model))
}

/// Check configured provider API-key references independently of model availability.
pub async fn has_provider_api_key(
    settings: Option<&dyn SettingsFacade>,
    credentials: Option<&dyn CredentialsFacade>,
    configurable_providers: &[ConfigurableProviderSettings],
) -> RemoteResult<bool> {
    let (Some(settings), Some(credentials)) = (settings, credentials) else {
        return Err(RemoteError::new(
            "session/provider-credentials-unavailable",
            "provider credentials are unavailable",
            dsh_prelude::serde_json::json!({}),
        ));
    };
    let namespaces = settings.describe_redacted();
    for provider in configurable_providers {
        if provider.provider == "deepseek-account" {
            continue;
        }
        let mut profile = namespaces
            .iter()
            .find(|(ns, _)| ns == &provider.settings_ns)
            .map(|(_, value)| value.clone());
        for key in &provider.settings_path {
            profile = profile.and_then(|value| value.get(key).cloned());
        }
        let Some(profile) = profile.filter(Value::is_object) else {
            continue;
        };
        let Some(reference) = profile
            .get("apiKeyEnv")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        if credentials.configured(reference).await {
            return Ok(true);
        }
    }
    Ok(false)
}
