//! pi-ai adapter orchestration: immutable profile snapshots, exact reasoning
//! validation, model metadata, request headers, and the runtime seam.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::stream::BoxStream;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_llm_llm::units::u085a::{
    ContentBlock, GenerateOptions, LlmAdapter, LlmError, LlmModelInfo, LlmProviderInfo,
    LlmReasoningEffortInfo, LlmResolvedModelInfo, ModelModality, ResolvedRetryPolicy, StreamChunk,
    ToolSchema,
};

use super::catalog::{conversation_updates, supported_thinking_levels};
use super::model::PiAiModel;

/// Initially active declaration added to an Anthropic request whose projected tools are all deferred.
pub const ANTHROPIC_TOOL_UPDATE_PLACEHOLDER_NAME: &str = "DeferredToolPlaceholder";

pub fn anthropic_tool_update_placeholder() -> ToolSchema {
    ToolSchema {
        name: ANTHROPIC_TOOL_UPDATE_PLACEHOLDER_NAME.into(),
        description:
            "Reserved placeholder that keeps deferred tool loading active; never call this tool."
                .into(),
        parameters: serde_json::Map::from_iter([
            ("type".into(), serde_json::Value::String("object".into())),
            ("properties".into(), serde_json::json!({})),
        ]),
        defer_loading: None,
    }
}

/// Profile stream knobs in pi-ai's common option vocabulary.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiStreamOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budgets: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_retention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_connect_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    pub max_retries: u64,
}

fn default_true() -> bool {
    true
}

/// The resolved profile facts the adapter reads. `models` is the immutable
/// materialized catalog produced by `resolveRouteModels` in the profile unit.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPiAiProviderProfile {
    pub provider: String,
    pub display_name: String,
    #[serde(default)]
    pub models: Vec<PiAiModel>,
    #[serde(default)]
    pub configured_max_tokens: IndexMap<String, f64>,
    #[serde(default)]
    pub model_errors: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_error: Option<String>,
    /// Whether the profile resolution produced a pi provider runtime; catalogError applies only when it did not.
    #[serde(default = "default_true")]
    pub has_pi_provider: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budgets: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_retention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_connect_timeout_ms: Option<f64>,
    #[serde(default)]
    pub stream_idle_timeout_ms: f64,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_policy: Option<ResolvedRetryPolicy>,
}

/// Copy profile stream knobs into pi-ai's common option vocabulary.
pub fn profile_options(
    profile: &ResolvedPiAiProviderProfile,
    reasoning: Option<&str>,
    api_key: Option<String>,
) -> PiAiStreamOptions {
    let enabled_reasoning = reasoning.filter(|reasoning| *reasoning != "off");
    PiAiStreamOptions {
        api_key,
        reasoning: enabled_reasoning.map(str::to_owned),
        thinking_budgets: profile.thinking_budgets.clone(),
        cache_retention: profile.cache_retention.clone(),
        transport: profile.transport.clone(),
        timeout_ms: profile.timeout_ms,
        websocket_connect_timeout_ms: profile.websocket_connect_timeout_ms,
        max_retries: 0,
        ..PiAiStreamOptions::default()
    }
}

/// The profile default this exact model can take while being described.
pub fn describable_reasoning_level(model: &PiAiModel, effort: Option<&str>) -> Option<String> {
    let effort = effort?;
    supported_thinking_levels(model)
        .iter()
        .any(|level| level == effort)
        .then(|| effort.to_owned())
}

/// Validate an explicit Harness/profile effort without invoking pi-ai's clamp.
pub fn resolve_reasoning_level(
    model: &PiAiModel,
    effort: Option<&str>,
) -> Result<Option<String>, LlmError> {
    let Some(effort) = effort else {
        return Ok(None);
    };
    if supported_thinking_levels(model)
        .iter()
        .any(|level| level == effort)
    {
        return Ok(Some(effort.to_owned()));
    }
    Err(LlmError::new(
        format!(
            "pi-ai provider \"{}\" model \"{}\" does not support reasoning effort \"{effort}\"",
            model.provider, model.id
        ),
        "UNSUPPORTED_REASONING_EFFORT",
    ))
}

/// Selectable reasoning efforts for one model, or nothing when the capability is unavailable.
pub fn reasoning_info(
    model: &PiAiModel,
    default_level: Option<&str>,
) -> Option<dsh_llm_llm::units::u085a::LlmModelReasoningInfo> {
    if !model.reasoning {
        return None;
    }
    let levels = supported_thinking_levels(model);
    Some(dsh_llm_llm::units::u085a::LlmModelReasoningInfo {
        efforts: levels
            .into_iter()
            .map(|level| {
                let mut chars = level.chars();
                let first = chars
                    .next()
                    .unwrap_or_default()
                    .to_uppercase()
                    .collect::<String>();
                LlmReasoningEffortInfo {
                    id: level.clone(),
                    name: format!("{first}{}", chars.as_str()),
                    description: None,
                }
            })
            .collect(),
        default_effort: default_level.map(str::to_owned),
    })
}

/// Error category needed to reproduce the TypeError secrecy rule in Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderErrorKind {
    TypeError,
    Other,
}

/// Public diagnostic for one contributor failure.
pub fn request_header_diagnostic(kind: HeaderErrorKind, message: Option<&str>) -> String {
    match kind {
        HeaderErrorKind::TypeError => "TypeError during header preparation; check the contributing plugin's header names, values, and configuration".into(),
        HeaderErrorKind::Other => message.unwrap_or("the contributing plugin threw a non-Error value; throw an Error with a safe diagnostic").to_owned(),
    }
}

/// Immutable routing metadata passed to header preparation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiRequestHeaderContext {
    pub provider: String,
    pub model: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

fn headers_set(headers: &mut BTreeMap<String, String>, name: &str, value: &str) {
    let lowercase = name.to_ascii_lowercase();
    headers.retain(|existing, _| existing.to_ascii_lowercase() != lowercase);
    headers.insert(lowercase, value.to_owned());
}

fn valid_product_token(value: &str) -> bool {
    fn token(part: &str) -> bool {
        !part.is_empty()
            && part.chars().all(|ch| {
                ch.is_ascii_alphanumeric()
                    || matches!(
                        ch,
                        '!' | '#'
                            | '$'
                            | '%'
                            | '&'
                            | '\''
                            | '*'
                            | '+'
                            | '-'
                            | '.'
                            | '^'
                            | '_'
                            | '`'
                            | '|'
                            | '~'
                    )
            })
    }
    let parts = value.split('/').collect::<Vec<_>>();
    (parts.len() == 1 || parts.len() == 2) && parts.iter().all(|part| token(part))
}

/// Harness attribution exactly as the TypeScript adapter enforces after contributors.
pub fn attribution_user_agent() -> Result<String, LlmError> {
    let base = "deepseek-harness/0.2.3-alpha.2 (+https://github.com/deepseek-ai/deepseek-harness)";
    match std::env::var("DSH_USER_AGENT_SUFFIX") {
        Ok(suffix) if !suffix.is_empty() => {
            if !valid_product_token(&suffix) {
                return Err(LlmError::new(
                    format!(
                        "DSH_USER_AGENT_SUFFIX must be an RFC 9110 product token; got {}",
                        serde_json::to_string(&suffix)
                            .unwrap_or_else(|_| "\"<unprintable>\"".into())
                    ),
                    "REQUEST_HEADERS",
                ));
            }
            Ok(format!("{base} {suffix}"))
        }
        _ => Ok(base.to_owned()),
    }
}

/// Prepare request-owned headers without allowing contributors to replace attribution.
pub fn request_headers<F>(
    configured: Option<&BTreeMap<String, String>>,
    context: &PiAiRequestHeaderContext,
    prepare: Option<F>,
) -> Result<BTreeMap<String, String>, LlmError>
where
    F: FnOnce(
        &PiAiRequestHeaderContext,
        BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, (HeaderErrorKind, String)>,
{
    let run = || -> Result<BTreeMap<String, String>, (HeaderErrorKind, String)> {
        let mut initial = BTreeMap::new();
        for (name, value) in configured.into_iter().flatten() {
            headers_set(&mut initial, name, value);
        }
        let prepared = match prepare {
            Some(prepare) => prepare(context, initial)?,
            None => initial,
        };
        let mut headers = BTreeMap::new();
        for (name, value) in prepared {
            headers_set(&mut headers, &name, &value);
        }
        let user_agent = attribution_user_agent()
            .map_err(|error| (HeaderErrorKind::Other, error.failure.message.clone()))?;
        headers_set(&mut headers, "user-agent", &user_agent);
        Ok(headers)
    };
    run().map_err(|(kind, message)| {
        let diagnostic = request_header_diagnostic(kind, Some(&message));
        LlmError::new(
            format!(
                "pi-ai request header preparation failed for provider \"{}\": {diagnostic}",
                context.provider
            ),
            "REQUEST_HEADERS",
        )
    })
}

/// Runtime implementation owned by the pi-ai provider/model units. The adapter
/// freezes routing/auth/header choices before delegating provider I/O here.
#[async_trait]
pub trait PiAiRuntime: Send + Sync {
    async fn stream_simple(
        &self,
        model: PiAiModel,
        options: GenerateOptions,
        stream_options: PiAiStreamOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError>;
}

pub type ProfilesSnapshot = Arc<IndexMap<String, ResolvedPiAiProviderProfile>>;
pub type ProfilesFn = dyn Fn() -> ProfilesSnapshot + Send + Sync;
pub type PrepareHeadersFn = dyn Fn(
        &PiAiRequestHeaderContext,
        BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, (HeaderErrorKind, String)>
    + Send
    + Sync;
pub type ResolveApiKeyFn = dyn for<'a> Fn(
        &'a str,
        &'a ResolvedPiAiProviderProfile,
    ) -> futures::future::BoxFuture<'a, Result<Option<String>, LlmError>>
    + Send
    + Sync;

/// Constructor options for `PiAiAdapter`.
pub struct PiAiAdapterOptions {
    /// Route directory entries supplied by the plugin composition boundary.
    pub configurable_providers: Vec<dsh_llm_llm::units::u085a::LlmConfigurableProvider>,
    pub profiles: Box<ProfilesFn>,
    pub resolve_api_key: Box<ResolveApiKeyFn>,
    pub runtime: Arc<dyn PiAiRuntime>,
    /// Synchronously prepare request headers before SDK dispatch; attribution is enforced afterward.
    pub prepare_headers: Option<Box<PrepareHeadersFn>>,
}

struct PiAiSnapshot {
    profiles: ProfilesSnapshot,
}

/// pi-ai-backed multi-provider adapter. Every operation captures the whole immutable snapshot.
pub struct PiAiAdapter {
    config: PiAiAdapterOptions,
    snapshot: Mutex<Option<PiAiSnapshot>>,
}

impl PiAiAdapter {
    pub fn new(config: PiAiAdapterOptions) -> Self {
        Self {
            config,
            snapshot: Mutex::new(None),
        }
    }

    fn current(&self) -> ProfilesSnapshot {
        let profiles = (self.config.profiles)();
        let mut snapshot = self.snapshot.lock().expect("pi-ai snapshot poisoned");
        if snapshot
            .as_ref()
            .is_some_and(|snapshot| Arc::ptr_eq(&snapshot.profiles, &profiles))
        {
            return snapshot.as_ref().expect("checked").profiles.clone();
        }
        *snapshot = Some(PiAiSnapshot {
            profiles: profiles.clone(),
        });
        profiles
    }

    pub fn profile_of<'a>(
        &self,
        snapshot: &'a IndexMap<String, ResolvedPiAiProviderProfile>,
        provider: &str,
    ) -> Result<&'a ResolvedPiAiProviderProfile, LlmError> {
        snapshot.get(provider).ok_or_else(|| {
            LlmError::new(
                format!("pi-ai adapter does not own provider \"{provider}\""),
                "NO_ADAPTER",
            )
        })
    }

    pub fn model_of<'a>(
        &self,
        snapshot: &'a IndexMap<String, ResolvedPiAiProviderProfile>,
        provider: &str,
        model: &str,
    ) -> Result<&'a PiAiModel, LlmError> {
        let profile = self.profile_of(snapshot, provider)?;
        if let Some(failure) = profile
            .model_errors
            .get(model)
            .or(if profile.has_pi_provider {
                None
            } else {
                profile.catalog_error.as_ref()
            })
        {
            return Err(LlmError::new(failure.clone(), "INVALID_CONFIG"));
        }
        profile
            .models
            .iter()
            .find(|entry| entry.id == model)
            .ok_or_else(|| {
                LlmError::new(
                    format!("pi-ai provider \"{provider}\" has no configured model \"{model}\""),
                    "UNKNOWN_MODEL",
                )
            })
    }

    pub async fn list_models(&self, provider: &str) -> Result<Vec<LlmModelInfo>, LlmError> {
        let snapshot = self.current();
        let profile = self.profile_of(&snapshot, provider)?;
        if let Err(error) = (self.config.resolve_api_key)(provider, profile).await {
            if error.failure.code == "MISSING_CREDENTIAL" {
                return Ok(Vec::new());
            }
            return Err(error);
        }
        Ok(profile
            .models
            .iter()
            .map(|model| LlmModelInfo {
                provider: provider.into(),
                id: model.id.clone(),
                name: model.name.clone(),
                description: None,
                input_modalities: Some(model.input.clone()),
                badge: None,
            })
            .collect())
    }

    pub fn model_info(
        &self,
        snapshot: &IndexMap<String, ResolvedPiAiProviderProfile>,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let profile = self.profile_of(snapshot, provider)?;
        let resolved = self.model_of(snapshot, provider, model)?;
        let default_level = describable_reasoning_level(resolved, profile.reasoning.as_deref());
        let configured_max_tokens = profile.configured_max_tokens.get(model).copied();
        let (system_prompt_update, tool_update) = conversation_updates(resolved);
        Ok(LlmResolvedModelInfo {
            provider: provider.into(),
            id: model.into(),
            name: resolved.name.clone(),
            description: None,
            input_modalities: Some(resolved.input.clone()),
            badge: None,
            context: Some(dsh_llm_llm::units::u085a::LlmModelContext {
                context_window: resolved.context_window.unwrap_or(0.0) as u64,
            }),
            default_max_tokens: configured_max_tokens.map(|value| value as u64),
            reasoning: reasoning_info(resolved, default_level.as_deref()),
            system_prompt_update: system_prompt_update.map(str::to_owned),
            tool_update: tool_update.and_then(|update| match update {
                "in-history" => Some(dsh_llm_llm::units::u085a::ToolUpdate::InHistory),
                "addition-only" => Some(dsh_llm_llm::units::u085a::ToolUpdate::AdditionOnly),
                _ => None,
            }),
        })
    }

    fn prepare_stream_request(
        &self,
        mut options: GenerateOptions,
        model: &PiAiModel,
    ) -> Result<GenerateOptions, LlmError> {
        if options.stop.is_some() {
            return Err(LlmError::new(
                "llm-pi-ai does not support GenerateOptions.stop",
                "UNSUPPORTED_OPTION",
            ));
        }
        let contains_image = options
            .messages
            .iter()
            .any(|message| message.content().iter().any(ContentBlock::is_image));
        if contains_image && !model.input.contains(&ModelModality::Image) {
            return Err(LlmError::new(
                format!("pi-ai model \"{}\" does not support image input", model.id),
                "UNSUPPORTED_CONTENT",
            ));
        }
        let (_, tool_update) = conversation_updates(model);
        let tools = options.tools.clone().unwrap_or_default();
        let needs_placeholder = model.api == "anthropic-messages"
            && tool_update == Some("in-history")
            && tools.iter().all(|tool| tool.defer_loading == Some(true))
            && options.messages.iter().any(|message| {
                message.role() == "developer"
                    && message.content().iter().any(|block| {
                        matches!(
                            block,
                            ContentBlock::ToolAddition { .. } | ContentBlock::ToolRemoval { .. }
                        )
                    })
            });
        if needs_placeholder {
            let mut with_placeholder = vec![anthropic_tool_update_placeholder()];
            with_placeholder.extend(tools);
            options.tools = Some(with_placeholder);
        }
        Ok(options)
    }
}

#[async_trait]
impl LlmAdapter for PiAiAdapter {
    fn providers(&self) -> &[dsh_llm_llm::units::u085a::LlmConfigurableProvider] {
        &self.config.configurable_providers
    }

    fn provider_info(&self, provider: &str) -> Option<LlmProviderInfo> {
        let snapshot = self.current();
        Some(LlmProviderInfo {
            id: provider.into(),
            name: snapshot
                .get(provider)
                .map(|profile| profile.display_name.clone())
                .unwrap_or_else(|| provider.into()),
        })
    }

    async fn discover_models(
        &self,
        _request: &dsh_llm_llm::units::u085a::LlmModelDiscoveryRequest,
    ) -> Result<Option<Vec<dsh_llm_llm::units::u085a::LlmDiscoveredModel>>, LlmError> {
        Ok(None)
    }

    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let snapshot = self.current();
        self.model_info(&snapshot, provider, model)
    }

    async fn stream(
        &self,
        options: GenerateOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError> {
        let snapshot = self.current();
        let profile = self.profile_of(&snapshot, &options.provider)?;
        let model = self
            .model_of(&snapshot, &options.provider, &options.model)?
            .clone();
        let reasoning = resolve_reasoning_level(
            &model,
            options
                .reasoning_effort
                .as_deref()
                .or(profile.reasoning.as_deref()),
        )?;
        let api_key = (self.config.resolve_api_key)(&options.provider, profile).await?;
        let request = self.prepare_stream_request(options, &model)?;
        let mut stream_options = profile_options(profile, reasoning.as_deref(), api_key);
        stream_options.temperature = request.temperature;
        stream_options.max_tokens = request.max_tokens.map(|value| value as f64);
        stream_options.session_id = request.session_id.clone();
        let header_context = PiAiRequestHeaderContext {
            provider: request.provider.clone(),
            model: request.model.clone(),
            base_url: model.base_url.clone().unwrap_or_default(),
            session_id: request.session_id.clone(),
            purpose: request.purpose.clone(),
        };
        let prepare_headers = self.config.prepare_headers.as_deref();
        stream_options.headers = Some(request_headers(
            Some(&profile.headers),
            &header_context,
            prepare_headers.map(|prepare| {
                move |context: &PiAiRequestHeaderContext, headers: BTreeMap<String, String>| {
                    prepare(context, headers)
                }
            }),
        )?);
        self.config
            .runtime
            .stream_simple(model, request, stream_options)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn model(reasoning: bool) -> PiAiModel {
        PiAiModel {
            id: "m".into(),
            name: "M".into(),
            api: "openai-completions".into(),
            base_url: Some("https://acme.test".into()),
            provider: "p".into(),
            reasoning,
            input: vec![ModelModality::Text],
            context_window: Some(1000.0),
            max_tokens: Some(100.0),
            extra: Map::new(),
        }
    }

    #[test]
    fn non_reasoning_models_offer_no_control() {
        assert!(reasoning_info(&model(false), None).is_none());
    }

    #[test]
    fn unsupported_effort_is_exact_error() {
        let error = resolve_reasoning_level(&model(true), Some("xhigh")).unwrap_err();
        assert_eq!(error.failure.code, "UNSUPPORTED_REASONING_EFFORT");
        assert!(
            error
                .failure
                .message
                .contains("does not support reasoning effort")
        );
    }

    #[test]
    fn headers_are_case_insensitive_and_attribution_wins() {
        let context = PiAiRequestHeaderContext {
            provider: "p".into(),
            model: "m".into(),
            base_url: "https://acme.test".into(),
            session_id: None,
            purpose: None,
        };
        let configured = BTreeMap::from([
            ("X-Test".to_owned(), "one".to_owned()),
            ("user-agent".to_owned(), "evil".to_owned()),
        ]);
        let headers = request_headers(
            Some(&configured),
            &context,
            None::<
                fn(
                    &PiAiRequestHeaderContext,
                    BTreeMap<String, String>,
                ) -> Result<BTreeMap<String, String>, (HeaderErrorKind, String)>,
            >,
        )
        .unwrap();
        assert_eq!(headers.get("x-test").map(String::as_str), Some("one"));
        assert_ne!(headers.get("user-agent").map(String::as_str), Some("evil"));
    }
}
