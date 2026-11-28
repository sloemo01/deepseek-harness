//! Provider adapter registry, exact-route validation, and call preparation.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::content::{project_files_to_text, project_images_for_text_model, project_tool_updates};
use super::error::LlmError;
use super::message::RequestMessage;
use super::types::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GenerateOptions {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffortId>,
    pub messages: Vec<RequestMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolSchema>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_history: Option<ToolHistory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
    #[serde(skip)]
    pub signal: Option<CancellationToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

/// Validated facts that trigger an identical prepared call.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmCallConfig {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffortId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
}

impl LlmCallConfig {
    pub fn from_generate(options: &GenerateOptions) -> Self {
        Self {
            provider: options.provider.clone(),
            model: options.model.clone(),
            reasoning_effort: options.reasoning_effort.clone(),
            temperature: options.temperature,
            max_tokens: options.max_tokens,
            stop: options.stop.clone(),
        }
    }
}

pub fn call_config_equals(a: &LlmCallConfig, b: &LlmCallConfig) -> bool {
    if a.provider != b.provider
        || a.model != b.model
        || a.reasoning_effort != b.reasoning_effort
        || a.temperature != b.temperature
        || a.max_tokens != b.max_tokens
    {
        return false;
    }
    if a.stop.is_none() || b.stop.is_none() {
        return a.stop == b.stop;
    }
    a.stop
        .as_ref()
        .is_some_and(|left| b.stop.as_ref().is_some_and(|right| left == right))
}

/// Native streaming contract implemented by provider adapters.
#[async_trait]
pub trait LlmAdapter: Send + Sync {
    /// Non-empty route providers owned by this adapter instance.
    fn providers(&self) -> &[LlmConfigurableProvider];
    /// Display information for one owned route.
    fn provider_info(&self, provider: &str) -> Option<LlmProviderInfo>;
    /// Discover endpoint-owned models. `Ok(None)` means discovery unsupported.
    async fn discover_models(
        &self,
        request: &LlmModelDiscoveryRequest,
    ) -> Result<Option<Vec<LlmDiscoveredModel>>, LlmError>;
    /// Resolve exact-route model metadata; unknown routes/models are errors.
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError>;
    /// Optional exact pricing for already encoded request images.
    async fn price_request_images(
        &self,
        _options: &GenerateOptions,
        _images: &[RequestImageAttachment],
    ) -> Result<Option<Vec<LlmImageRequestPrice>>, LlmError> {
        Ok(None)
    }
    /// Stream one exact model call. Usage must precede finish and no chunk may follow finish.
    async fn stream(
        &self,
        options: GenerateOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError>;
}

#[derive(Default)]
struct AdapterState {
    routes: HashMap<String, Arc<dyn LlmAdapter>>,
    providers: Vec<LlmConfigurableProvider>,
    revisions: u64,
}

/// Thread-safe adapter route registry. Replacement is atomic at route-set granularity.
#[derive(Default)]
pub struct LlmAdapterRegistry {
    state: RwLock<AdapterState>,
}

pub struct AdapterRegistration {
    registry: Arc<LlmAdapterRegistry>,
    adapter: Arc<dyn LlmAdapter>,
    disposed: bool,
}

impl Drop for AdapterRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl AdapterRegistration {
    /// Replace this registration's adapter atomically; fails after disposal.
    pub fn replace(&mut self, adapter: Arc<dyn LlmAdapter>) -> Result<(), LlmError> {
        if self.disposed {
            return Err(LlmError::new(
                "llm adapter registration is disposed",
                "REGISTRATION_DISPOSED",
            ));
        }
        validate_adapter(adapter.as_ref())?;
        let mut state = self
            .registry
            .state
            .write()
            .expect("adapter registry poisoned");
        for route in self.adapter.providers() {
            state.routes.remove(&route.provider);
        }
        for route in adapter.providers() {
            state.routes.insert(route.provider.clone(), adapter.clone());
        }
        state.providers = collect_providers(state.routes.values().map(|adapter| adapter.as_ref()));
        state.revisions += 1;
        self.adapter = adapter;
        Ok(())
    }

    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        let mut state = self
            .registry
            .state
            .write()
            .expect("adapter registry poisoned");
        for route in self.adapter.providers() {
            state.routes.remove(&route.provider);
        }
        state.providers = collect_providers(state.routes.values().map(|adapter| adapter.as_ref()));
        state.revisions += 1;
    }
}

fn validate_adapter(adapter: &dyn LlmAdapter) -> Result<(), LlmError> {
    if adapter.providers().is_empty() {
        return Err(LlmError::new(
            "llm adapter must declare at least one provider",
            "INVALID_ADAPTER",
        ));
    }
    for provider in adapter.providers() {
        if provider.provider.trim().is_empty() {
            return Err(LlmError::new(
                "llm configurable provider id must be a non-empty string",
                "INVALID_ADAPTER",
            ));
        }
        if provider.display_name.trim().is_empty() {
            return Err(LlmError::new(
                "llm configurable provider displayName must be a non-empty string",
                "INVALID_ADAPTER",
            ));
        }
        if provider.settings_ns.trim().is_empty() {
            return Err(LlmError::new(
                "llm configurable provider settingsNs must be a non-empty string",
                "INVALID_ADAPTER",
            ));
        }
        if provider.settings_path.iter().any(|part| part.is_empty()) {
            return Err(LlmError::new(
                "llm configurable provider settingsPath segments must be non-empty strings",
                "INVALID_ADAPTER",
            ));
        }
        match adapter.provider_info(&provider.provider) {
            None => {
                return Err(LlmError::new(
                    format!(
                        "llm configurable provider \"{}\" has no providerInfo",
                        provider.provider
                    ),
                    "INVALID_ADAPTER",
                ));
            }
            Some(info) if info.id != provider.provider => {
                return Err(LlmError::new(
                    format!(
                        "llm configurable provider \"{}\" providerInfo.id is \"{}\"",
                        provider.provider, info.id
                    ),
                    "INVALID_ADAPTER",
                ));
            }
            Some(info) if info.id.is_empty() || info.name.is_empty() => {
                return Err(LlmError::new(
                    "llm provider info id/name must be non-empty strings",
                    "INVALID_ADAPTER",
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn collect_providers<'a>(
    adapters: impl Iterator<Item = &'a dyn LlmAdapter>,
) -> Vec<LlmConfigurableProvider> {
    let mut out: Vec<_> = adapters
        .flat_map(|adapter| adapter.providers().iter().cloned())
        .collect();
    out.sort_by(|a, b| a.provider.cmp(&b.provider));
    out.dedup_by(|a, b| a.provider == b.provider);
    out
}

impl LlmAdapterRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register an adapter and return its disposal/replacement handle.
    pub fn register(
        self: &Arc<Self>,
        adapter: Arc<dyn LlmAdapter>,
    ) -> Result<AdapterRegistration, LlmError> {
        validate_adapter(adapter.as_ref())?;
        let mut state = self.state.write().expect("adapter registry poisoned");
        for route in adapter.providers() {
            if state.routes.contains_key(&route.provider) {
                return Err(LlmError::new(
                    format!(
                        "llm adapter provider \"{}\" is already registered",
                        route.provider
                    ),
                    "DUPLICATE_ADAPTER",
                ));
            }
        }
        for route in adapter.providers() {
            state.routes.insert(route.provider.clone(), adapter.clone());
        }
        state.providers = collect_providers(state.routes.values().map(|adapter| adapter.as_ref()));
        state.revisions += 1;
        Ok(AdapterRegistration {
            registry: self.clone(),
            adapter,
            disposed: false,
        })
    }

    pub fn providers(&self) -> Vec<LlmConfigurableProvider> {
        self.state
            .read()
            .expect("adapter registry poisoned")
            .providers
            .clone()
    }

    pub fn adapter(&self, provider: &str) -> Result<Arc<dyn LlmAdapter>, LlmError> {
        self.state
            .read()
            .expect("adapter registry poisoned")
            .routes
            .get(provider)
            .cloned()
            .ok_or_else(|| {
                LlmError::new(
                    format!("no LLM adapter registered for provider \"{provider}\""),
                    "NO_ADAPTER",
                )
            })
    }

    /// Deduplicated endpoint-order model discovery across capable adapters.
    pub async fn discover_models(
        &self,
        endpoints: &[LlmModelDiscoveryRequest],
    ) -> Result<Vec<LlmDiscoveredModel>, LlmError> {
        let mut models = Vec::new();
        let mut seen = BTreeSet::new();
        for endpoint in endpoints {
            if endpoint.provider.is_none() && endpoint.base_url.is_none() {
                continue;
            }
            let adapters: Vec<Arc<dyn LlmAdapter>> = match &endpoint.provider {
                Some(provider) => vec![self.adapter(provider)?],
                None => self
                    .state
                    .read()
                    .expect("adapter registry poisoned")
                    .routes
                    .values()
                    .cloned()
                    .collect(),
            };
            let mut unique = Vec::new();
            let mut adapter_ids = BTreeSet::new();
            for adapter in adapters {
                let key = format!("{:p}", Arc::as_ptr(&adapter));
                if adapter_ids.insert(key) {
                    unique.push(adapter)
                }
            }
            let mut supported = false;
            for adapter in unique {
                let result = adapter.discover_models(endpoint).await?;
                if let Some(list) = result {
                    supported = true;
                    for model in list {
                        if model.id.is_empty() || !seen.insert(model.id.clone()) {
                            continue;
                        }
                        models.push(model);
                    }
                }
            }
            if !supported {
                return Err(LlmError::new(
                    "no registered LLM adapter supports model discovery for this endpoint",
                    "NO_DISCOVERY",
                ));
            }
        }
        Ok(models)
    }

    /// Validate and resolve exact route model facts through its owning adapter.
    pub async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let info = self
            .adapter(provider)?
            .resolve_model_info(provider, model)
            .await?;
        validate_model_info(provider, model, &info)?;
        Ok(info)
    }
}

fn validate_model_info(
    provider: &str,
    model: &str,
    info: &LlmResolvedModelInfo,
) -> Result<(), LlmError> {
    if info.provider != provider {
        return Err(LlmError::new(
            format!(
                "llm model info provider \"{}\" does not match requested provider \"{provider}\"",
                info.provider
            ),
            "INVALID_MODEL_INFO",
        ));
    }
    if info.id != model {
        return Err(LlmError::new(
            format!(
                "llm model info id \"{}\" does not match requested model \"{model}\"",
                info.id
            ),
            "INVALID_MODEL_INFO",
        ));
    }
    if info.name.is_empty() {
        return Err(LlmError::new(
            "llm model info name must be a non-empty string",
            "INVALID_MODEL_INFO",
        ));
    }
    if let Some(context) = &info.context {
        if context.context_window == 0 {
            return Err(LlmError::new(
                "llm model info contextWindow must be a positive integer",
                "INVALID_MODEL_CONTEXT",
            ));
        }
    }
    if let Some(max) = info.default_max_tokens {
        if max == 0 {
            return Err(LlmError::new(
                "llm model info defaultMaxTokens must be a positive safe integer",
                "INVALID_MODEL_MAX_TOKENS",
            ));
        }
    }
    if let Some(value) = &info.system_prompt_update {
        if !["replace", "in-history"].contains(&value.as_str()) {
            return Err(LlmError::new(
                format!("llm model info systemPromptUpdate \"{value}\" is invalid"),
                "INVALID_MODEL_INFO",
            ));
        }
    }
    if let Some(reasoning) = &info.reasoning {
        let mut seen = BTreeSet::new();
        if reasoning.efforts.is_empty() {
            return Err(LlmError::new(
                "llm model info reasoning efforts must be non-empty",
                "INVALID_MODEL_REASONING",
            ));
        }
        for effort in &reasoning.efforts {
            if effort.id.is_empty() || effort.name.is_empty() {
                return Err(LlmError::new(
                    "llm model info reasoning efforts require non-empty id/name",
                    "INVALID_MODEL_REASONING",
                ));
            }
            if !seen.insert(&effort.id) {
                return Err(LlmError::new(
                    format!(
                        "llm model info reasoning effort \"{}\" is duplicated",
                        effort.id
                    ),
                    "INVALID_MODEL_REASONING",
                ));
            }
        }
        if let Some(default) = &reasoning.default_effort {
            if !seen.contains(&default) {
                return Err(LlmError::new(
                    format!(
                        "llm model info default reasoning effort \"{default}\" is not declared"
                    ),
                    "INVALID_MODEL_REASONING",
                ));
            }
        }
    }
    Ok(())
}

/// One-shot prepared call. It validates projections once and can only be run once.
pub struct PreparedCall {
    adapter: Arc<dyn LlmAdapter>,
    options: GenerateOptions,
    config: LlmCallConfig,
    used: bool,
}

impl PreparedCall {
    pub fn options(&self) -> &GenerateOptions {
        &self.options
    }
    pub fn config(&self) -> &LlmCallConfig {
        &self.config
    }

    pub async fn run(
        &mut self,
        config: &LlmCallConfig,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError> {
        if self.used || !call_config_equals(&self.config, config) {
            return Err(LlmError::new(
                "llm prepared call is one-shot and bound to its original call config",
                "INVALID_PREPARED_CALL",
            ));
        }
        self.used = true;
        self.adapter.stream(self.options.clone()).await
    }
}

/// Project attachments/tool updates and prepare one exact adapter call.
pub async fn prepare_call(
    adapter: Arc<dyn LlmAdapter>,
    mut options: GenerateOptions,
) -> Result<PreparedCall, LlmError> {
    let route = adapter
        .resolve_model_info(&options.provider, &options.model)
        .await?;
    validate_model_info(&options.provider, &options.model, &route)?;
    let accepts_image = route
        .input_modalities
        .as_ref()
        .is_none_or(|modalities| modalities.contains(&ModelModality::Image));
    options.messages = project_files_to_text(&options.messages, |_| None);
    if !accepts_image {
        options.messages = project_images_for_text_model(&options.messages)
    }
    let projected = project_tool_updates(
        &options.messages,
        options.tools.as_deref(),
        route.tool_update,
        options.tool_history.as_ref(),
    );
    options.messages = projected.messages;
    options.tools = projected.tools;
    let config = LlmCallConfig::from_generate(&options);
    Ok(PreparedCall {
        adapter,
        options,
        config,
        used: false,
    })
}
