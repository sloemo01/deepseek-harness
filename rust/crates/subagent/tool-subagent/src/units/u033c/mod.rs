//! Delegation-tool model, preset, and route-discovery semantics.
//!
//! Cordis registry/session wiring belongs to the integration adapter. This unit
//! owns the deterministic model-facing behavior and exposes narrow facades for
//! the LLM runtime, cancellation, provider state, and volatile Host settings.

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

pub const PLUGIN_NAME: &str = "tool-subagent";
pub const DEFAULT_TOOL_NAME: &str = "subagent";
pub const LIST_MODELS_TOOL_NAME: &str = "list_subagent_models";
pub const MODEL_SELECTION_SETTINGS_NAME: &str = "subagent-model-selection-settings";
/// Released log-only Session event discriminator retained for readers. Current
/// releases neither append nor consume it; delegation samples the Host setting.
pub const SUBAGENT_MODEL_SELECTION_POLICY_EVENT: &str = "subagent/model-selection-policy";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentModelSelectionPolicyEvent {
    #[serde(rename = "allowedModels")]
    pub allowed_models: Vec<AllowedModelRoute>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedModelRoute {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSelectionPolicy {
    pub routes: Vec<AllowedModelRoute>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(
        default,
        rename = "reasoningEffort",
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort: Option<String>,
    #[serde(default, rename = "maxTokens", skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationModelRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Structured errors with the exact public name, code, and message shape used
/// by the TypeScript harness errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentToolError {
    InvalidModelSelectionSettings(String),
    ModelSelectionDisabled(String),
    ModelRouteNotAllowed(String),
    PresetSelectionDisabled(String),
    PresetNotAllowed(String),
    LlmProviderNotFound(String),
    ProviderChanged(String),
    Args(String),
    ContextUnavailable(String),
    Config(String),
    Runtime(String),
}

impl SubagentToolError {
    pub fn args(violations: &[String]) -> Self {
        Self::Args(format!("invalid arguments: {}", violations.join("; ")))
    }
    pub fn name(&self) -> &'static str {
        match self {
            Self::InvalidModelSelectionSettings(_)
            | Self::ModelSelectionDisabled(_)
            | Self::ModelRouteNotAllowed(_)
            | Self::PresetSelectionDisabled(_)
            | Self::PresetNotAllowed(_)
            | Self::LlmProviderNotFound(_)
            | Self::ProviderChanged(_) => "SubagentError",
            Self::Args(_) => "ToolArgsError",
            Self::ContextUnavailable(_) => "ToolContextUnavailableError",
            Self::Config(_) | Self::Runtime(_) => "Error",
        }
    }
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidModelSelectionSettings(_) => "INVALID_MODEL_SELECTION_SETTINGS",
            Self::ModelSelectionDisabled(_) => "MODEL_SELECTION_DISABLED",
            Self::ModelRouteNotAllowed(_) => "MODEL_ROUTE_NOT_ALLOWED",
            Self::PresetSelectionDisabled(_) => "PRESET_SELECTION_DISABLED",
            Self::PresetNotAllowed(_) => "PRESET_NOT_ALLOWED",
            Self::LlmProviderNotFound(_) => "LLM_PROVIDER_NOT_FOUND",
            Self::ProviderChanged(_) => "PROVIDER_CHANGED",
            Self::Args(_) => "INVALID_ARGS",
            Self::ContextUnavailable(_) => "TOOL_CONTEXT_UNAVAILABLE",
            Self::Config(_) | Self::Runtime(_) => "ERROR",
        }
    }
    pub fn message(&self) -> &str {
        match self {
            Self::InvalidModelSelectionSettings(m)
            | Self::ModelSelectionDisabled(m)
            | Self::ModelRouteNotAllowed(m)
            | Self::PresetSelectionDisabled(m)
            | Self::PresetNotAllowed(m)
            | Self::LlmProviderNotFound(m)
            | Self::ProviderChanged(m)
            | Self::Args(m)
            | Self::ContextUnavailable(m)
            | Self::Config(m)
            | Self::Runtime(m) => m,
        }
    }
    fn invalid_settings(message: impl Into<String>) -> Self {
        Self::InvalidModelSelectionSettings(message.into())
    }
}
impl std::fmt::Display for SubagentToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}
impl std::error::Error for SubagentToolError {}
pub type ToolSubagentResult<T> = Result<T, SubagentToolError>;

pub fn model_route_key(route: &AllowedModelRoute) -> String {
    format!("{}\0{}", route.provider, route.model)
}

fn validate_route_sequence(routes: Vec<AllowedModelRoute>) -> ToolSubagentResult<()> {
    let mut seen = BTreeSet::new();
    for route in routes {
        if route.provider.is_empty() || route.model.is_empty() {
            return Err(SubagentToolError::invalid_settings(
                "subagent model selection requires non-empty provider and model ids",
            ));
        }
        if !seen.insert(model_route_key(&route)) {
            return Err(SubagentToolError::invalid_settings(format!(
                "subagent model selection repeats route \"{}/{}\"",
                route.provider, route.model
            )));
        }
    }
    Ok(())
}

/// Validate already decoded routes; retained from the initial Rust API.
pub fn assert_allowed_model_routes(routes: &[AllowedModelRoute]) -> ToolSubagentResult<()> {
    validate_route_sequence(routes.to_vec())
}

/// Validate an untrusted durable/configuration value exactly as the TypeScript
/// assertion does, including rejection of non-arrays, arrays-as-routes, and
/// non-string or empty ids.
pub fn assert_allowed_model_routes_value(routes: &Value) -> ToolSubagentResult<()> {
    let Value::Array(candidates) = routes else {
        return Err(SubagentToolError::invalid_settings(
            "subagent model selection requires an array of routes",
        ));
    };
    let mut decoded = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if !candidate.is_object() {
            return Err(SubagentToolError::invalid_settings(
                "subagent model selection requires non-empty provider and model ids",
            ));
        }
        let route = AllowedModelRoute {
            provider: candidate
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
            model: candidate
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
        };
        decoded.push(route);
    }
    validate_route_sequence(decoded)
}

pub fn has_text(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

pub fn delegation_model_request(args: &DelegationModelRequest) -> DelegationModelRequest {
    DelegationModelRequest {
        provider: args
            .provider
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
        model: args
            .model
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
        reasoning_effort: args
            .reasoning_effort
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
    }
}

pub fn has_delegation_model_request(request: &DelegationModelRequest) -> bool {
    request.provider.is_some() || request.model.is_some() || request.reasoning_effort.is_some()
}

const ROUTE_DISCOVERY_HINT: &str = " Call `list_subagent_models` to see the routes you may select.";

pub fn assert_allowed_model_selection(
    policy: Option<&ModelSelectionPolicy>,
    parent_options: &AgentOptions,
    route: &AllowedModelRoute,
    route_discovery_visible: bool,
) -> ToolSubagentResult<()> {
    let allowed = match policy {
        None => {
            parent_options.provider.as_deref() == Some(route.provider.as_str())
                && parent_options.model.as_deref() == Some(route.model.as_str())
        }
        Some(policy) => policy.routes.iter().any(|candidate| candidate == route),
    };
    if allowed {
        return Ok(());
    }
    let mut message = format!(
        "child LLM route \"{}/{}\" is not allowed by the current subagent model selection setting",
        route.provider, route.model
    );
    if policy.is_none() {
        message.push_str("; while subagent model selection is disabled, explicit selection is limited to the parent route");
    }
    message.push('.');
    if route_discovery_visible {
        message.push_str(ROUTE_DISCOVERY_HINT);
    }
    Err(SubagentToolError::ModelRouteNotAllowed(message))
}

/// Merge explicit selection over child defaults. Provider/model are atomic;
/// omitted effort clears inherited effort so the selected model default applies.
pub fn requested_agent_options(
    configured: Option<&AgentOptions>,
    request: &DelegationModelRequest,
    enabled: bool,
    policy: Option<&ModelSelectionPolicy>,
    parent_options: &AgentOptions,
    route_discovery_visible: bool,
) -> ToolSubagentResult<Option<AgentOptions>> {
    if !has_delegation_model_request(request) {
        return Ok(configured.cloned());
    }
    if !enabled {
        return Err(SubagentToolError::ModelSelectionDisabled(
            "child model selection is disabled for this tool instance".into(),
        ));
    }
    let hint = if route_discovery_visible {
        ROUTE_DISCOVERY_HINT
    } else {
        ""
    };
    let (Some(provider), Some(model)) = (request.provider.clone(), request.model.clone()) else {
        let violation = if request.reasoning_effort.is_none() {
            format!("child LLM `provider` and `model` must be supplied together.{hint}")
        } else {
            format!(
                "child LLM `reasoning_effort` requires both `provider` and `model`; supply both or omit all three fields.{hint}"
            )
        };
        return Err(SubagentToolError::args(&[violation]));
    };
    let route = AllowedModelRoute { provider, model };
    assert_allowed_model_selection(policy, parent_options, &route, route_discovery_visible)?;
    let mut merged = configured.cloned().unwrap_or_default();
    merged.provider = Some(route.provider);
    merged.model = Some(route.model);
    merged.reasoning_effort = request.reasoning_effort.clone();
    Ok(Some(merged))
}

pub fn has_configured_llm_selection(options: Option<&AgentOptions>) -> bool {
    options
        .is_some_and(|o| o.provider.is_some() || o.model.is_some() || o.reasoning_effort.is_some())
}

pub trait CancellationSignal: Sync {
    fn abort_error(&self) -> Option<String>;
}
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCancellation;
impl CancellationSignal for NoCancellation {
    fn abort_error(&self) -> Option<String> {
        None
    }
}
fn throw_if_aborted(signal: &dyn CancellationSignal) -> ToolSubagentResult<()> {
    match signal.abort_error() {
        Some(e) => Err(SubagentToolError::Runtime(e)),
        None => Ok(()),
    }
}

#[async_trait]
pub trait LlmRuntimeFacade: Sync {
    fn list_providers(&self) -> Vec<LlmProviderInfo>;
    async fn list_models(&self, provider: &str) -> Result<Vec<LlmModelInfo>, String>;
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: &dyn CancellationSignal,
    ) -> Result<LlmModelInfo, String>;
    async fn resolve_call_config(
        &self,
        provider: &str,
        model: &str,
        reasoning_effort: Option<&str>,
        signal: &dyn CancellationSignal,
    ) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmProviderInfo {
    pub id: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningEffortInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReasoningInfo {
    pub efforts: Vec<ReasoningEffortInfo>,
    #[serde(
        default,
        rename = "defaultEffort",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmModelInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ModelReasoningInfo>,
}

/// Live Host model-selection service seam. Keeping this as a trait preserves
/// the oracle's lazy read: invalid volatile settings are sampled only when an
/// enabled delegation call explicitly selects a route.
pub trait HostModelSelectionFacade: Sync {
    fn allowed_routes(&self) -> ToolSubagentResult<Option<Vec<AllowedModelRoute>>>;
}

/// Overlay child Agent options in JavaScript object-spread order: configured
/// tool fields win over provider route defaults, while omitted fields retain
/// the provider default.
pub fn overlay_agent_options(base: &AgentOptions, overlay: Option<&AgentOptions>) -> AgentOptions {
    let mut merged = base.clone();
    if let Some(overlay) = overlay {
        if overlay.provider.is_some() {
            merged.provider = overlay.provider.clone();
        }
        if overlay.model.is_some() {
            merged.model = overlay.model.clone();
        }
        if overlay.reasoning_effort.is_some() {
            merged.reasoning_effort = overlay.reasoning_effort.clone();
        }
        if overlay.max_tokens.is_some() {
            merged.max_tokens = overlay.max_tokens;
        }
    }
    merged
}

pub struct ChildAgentOptionsResolutionInput<'a> {
    pub configured_agent_options: Option<&'a AgentOptions>,
    pub provider_route_defaults: Option<&'a AgentOptions>,
    pub model_selection_enabled: bool,
    pub host_model_selection: Option<&'a dyn HostModelSelectionFacade>,
    pub parent_options: &'a AgentOptions,
    pub route_discovery_visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildAgentOptionsResolution {
    pub model_request: DelegationModelRequest,
    pub configured_child_agent_options: Option<AgentOptions>,
    pub requested_child_agent_options: Option<AgentOptions>,
    pub requires_route_preflight: bool,
    pub inherit_parent_reasoning_effort: bool,
}

/// Perform the delegation executor's deterministic route-selection phase in
/// exact order: normalize model arguments, lazily sample Host authorization
/// only for an explicit enabled selection, merge provider defaults under tool
/// config, then authorize and merge the request.
pub fn resolve_child_agent_options_for_delegation(
    input: ChildAgentOptionsResolutionInput<'_>,
    raw_request: &DelegationModelRequest,
) -> ToolSubagentResult<ChildAgentOptionsResolution> {
    let model_request = delegation_model_request(raw_request);
    let has_request = has_delegation_model_request(&model_request);
    let routes = if input.model_selection_enabled && has_request {
        match input.host_model_selection {
            Some(selection) => selection.allowed_routes()?,
            None => None,
        }
    } else {
        None
    };
    let policy = routes.map(|routes| ModelSelectionPolicy { routes });
    let requires_route_preflight =
        has_request || has_configured_llm_selection(input.configured_agent_options);
    let configured_child_agent_options =
        match (requires_route_preflight, input.provider_route_defaults) {
            (true, Some(defaults)) => Some(overlay_agent_options(
                defaults,
                input.configured_agent_options,
            )),
            _ => input.configured_agent_options.cloned(),
        };
    let requested_child_agent_options = requested_agent_options(
        configured_child_agent_options.as_ref(),
        &model_request,
        input.model_selection_enabled,
        policy.as_ref(),
        input.parent_options,
        input.route_discovery_visible,
    )?;
    Ok(ChildAgentOptionsResolution {
        inherit_parent_reasoning_effort: input.provider_route_defaults.is_none() && !has_request,
        model_request,
        configured_child_agent_options,
        requested_child_agent_options,
        requires_route_preflight,
    })
}

pub async fn preflight_child_llm_route(
    llm: &dyn LlmRuntimeFacade,
    parent_options: &AgentOptions,
    requested: Option<&AgentOptions>,
    signal: &dyn CancellationSignal,
    inherit_parent_reasoning_effort: bool,
) -> ToolSubagentResult<()> {
    let provider = requested
        .and_then(|o| o.provider.clone())
        .or_else(|| parent_options.provider.clone());
    let model = requested
        .and_then(|o| o.model.clone())
        .or_else(|| parent_options.model.clone());
    let (Some(provider), Some(model)) = (provider, model) else {
        return Err(SubagentToolError::ContextUnavailable(
            "cannot select child LLM values without an effective provider and model".into(),
        ));
    };
    let route_changed = parent_options.provider.as_deref() != Some(provider.as_str())
        || parent_options.model.as_deref() != Some(model.as_str());
    let effort = requested
        .and_then(|o| o.reasoning_effort.clone())
        .or_else(|| {
            (inherit_parent_reasoning_effort && !route_changed)
                .then(|| parent_options.reasoning_effort.clone())
                .flatten()
        });
    llm.resolve_call_config(&provider, &model, effort.as_deref(), signal)
        .await
        .map_err(SubagentToolError::Runtime)
}

/// Execute the delegation preflight phase exactly when route resolution is
/// required. Pure inherited routing deliberately does not require the LLM service.
pub async fn preflight_delegation_route_if_required(
    llm: Option<&dyn LlmRuntimeFacade>,
    parent_options: &AgentOptions,
    resolution: &ChildAgentOptionsResolution,
    signal: &dyn CancellationSignal,
) -> ToolSubagentResult<()> {
    if !resolution.requires_route_preflight {
        return Ok(());
    }
    let Some(llm) = llm else {
        return Err(missing_llm_for_delegation_error());
    };
    preflight_child_llm_route(
        llm,
        parent_options,
        resolution.requested_child_agent_options.as_ref(),
        signal,
        resolution.inherit_parent_reasoning_effort,
    )
    .await
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentModelSelectionConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, rename = "allowedModels")]
    pub allowed_models: Vec<AllowedModelRoute>,
}
impl SubagentModelSelectionConfig {
    pub fn allowed_routes(&self) -> ToolSubagentResult<Option<Vec<AllowedModelRoute>>> {
        if !self.enabled {
            return Ok(None);
        }
        assert_allowed_model_routes(&self.allowed_models)?;
        if self.allowed_models.is_empty() {
            return Err(SubagentToolError::invalid_settings(
                "enabled subagent model selection requires at least one allowed model",
            ));
        }
        Ok(Some(self.allowed_models.clone()))
    }
}

impl HostModelSelectionFacade for SubagentModelSelectionConfig {
    fn allowed_routes(&self) -> ToolSubagentResult<Option<Vec<AllowedModelRoute>>> {
        self.allowed_routes()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSubagentModelsRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
pub fn list_subagent_models_request(
    provider: Option<&str>,
    model: Option<&str>,
) -> ListSubagentModelsRequest {
    ListSubagentModelsRequest {
        provider: provider.filter(|v| !v.is_empty()).map(str::to_owned),
        model: model.filter(|v| !v.is_empty()).map(str::to_owned),
    }
}

pub const LIST_SUBAGENT_MODELS_DESCRIPTION: &str = "Inspect the routes available for explicit subagent model selection. No arguments: authorized providers. `provider`: that provider's authorized models. `provider` + `model`: that model and its reasoning efforts.";

pub fn model_line(provider: &str, model: &LlmModelInfo) -> String {
    format!(
        "{provider}/{} — {}{}",
        model.id,
        model.name,
        model
            .description
            .as_deref()
            .map(|d| format!(": {d}"))
            .unwrap_or_default()
    )
}

pub fn registered_provider<'a>(
    providers: &'a [LlmProviderInfo],
    policy: &ModelSelectionPolicy,
    provider_id: &str,
) -> ToolSubagentResult<&'a LlmProviderInfo> {
    if let Some(provider) = providers
        .iter()
        .find(|candidate| candidate.id == provider_id)
    {
        return Ok(provider);
    }
    let available = providers
        .iter()
        .filter(|candidate| {
            policy
                .routes
                .iter()
                .any(|route| route.provider == candidate.id)
        })
        .map(|candidate| candidate.id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let available = if available.is_empty() {
        "(none)".into()
    } else {
        available
    };
    Err(SubagentToolError::LlmProviderNotFound(format!(
        "LLM provider \"{provider_id}\" is not registered; available providers: {available}"
    )))
}

pub struct ModelDiscoveryInput<'a> {
    pub has_calling_agent: bool,
    /// None means disabled/absent; Some(Err) preserves invalid-Host-setting ordering.
    pub selection_routes: Option<ToolSubagentResult<Vec<AllowedModelRoute>>>,
    pub parent_options: AgentOptions,
    pub llm: Option<&'a dyn LlmRuntimeFacade>,
    pub signal: &'a dyn CancellationSignal,
}

/// Complete deterministic body of the TypeScript `list_subagent_models` executor.
pub async fn list_subagent_models(
    input: ModelDiscoveryInput<'_>,
    request: &ListSubagentModelsRequest,
) -> ToolSubagentResult<String> {
    if !input.has_calling_agent {
        return Err(SubagentToolError::ContextUnavailable(
            "list_subagent_models requires a calling agent".into(),
        ));
    }
    let mut policy = match input.selection_routes {
        Some(Ok(routes)) => Some(ModelSelectionPolicy { routes }),
        Some(Err(error)) => return Err(error),
        None => None,
    };
    let selection_enabled = policy.is_some();
    if policy.is_none() {
        let (Some(provider), Some(model)) = (
            input.parent_options.provider.clone(),
            input.parent_options.model.clone(),
        ) else {
            return Err(SubagentToolError::ContextUnavailable(
                "cannot discover child LLM routes without a parent provider and model".into(),
            ));
        };
        policy = Some(ModelSelectionPolicy {
            routes: vec![AllowedModelRoute { provider, model }],
        });
    }
    let policy = policy.expect("fallback policy is installed above");
    let Some(llm) = input.llm else {
        return Err(SubagentToolError::ContextUnavailable(
            "cannot discover child LLM routes because the `llm` service is unavailable".into(),
        ));
    };
    if request.model.is_some() && request.provider.is_none() {
        return Err(SubagentToolError::args(&[
            "`model` requires `provider`".into()
        ]));
    }
    let providers = llm.list_providers();
    let Some(requested_provider) = request.provider.clone() else {
        let authorized = providers
            .iter()
            .filter(|provider| {
                policy
                    .routes
                    .iter()
                    .any(|route| route.provider == provider.id)
            })
            .collect::<Vec<_>>();
        return Ok(if authorized.is_empty() {
            "(no LLM providers)".into()
        } else {
            authorized
                .iter()
                .map(|p| format!("{} — {}", p.id, p.name))
                .collect::<Vec<_>>()
                .join("\n")
        });
    };
    let allowed_routes = policy
        .routes
        .iter()
        .filter(|route| route.provider == requested_provider)
        .cloned()
        .collect::<Vec<_>>();
    let Some(first_route) = allowed_routes.first() else {
        return Err(SubagentToolError::ModelRouteNotAllowed(format!(
            "LLM provider \"{requested_provider}\" is not allowed by the current subagent model selection setting"
        )));
    };
    let provider = registered_provider(&providers, &policy, &requested_provider)?;
    if request.model.is_none() {
        let models = if selection_enabled {
            llm.list_models(&provider.id)
                .await
                .map_err(SubagentToolError::Runtime)?
                .into_iter()
                .filter(|model| allowed_routes.iter().any(|route| route.model == model.id))
                .collect()
        } else {
            vec![
                llm.resolve_model_info(&provider.id, &first_route.model, input.signal)
                    .await
                    .map_err(SubagentToolError::Runtime)?,
            ]
        };
        throw_if_aborted(input.signal)?;
        return Ok(if models.is_empty() {
            format!("(no advertised models for {})", provider.id)
        } else {
            models
                .iter()
                .map(|m| model_line(&provider.id, m))
                .collect::<Vec<_>>()
                .join("\n")
        });
    }
    let requested_model = request.model.clone().expect("checked above");
    if !allowed_routes
        .iter()
        .any(|route| route.model == requested_model)
    {
        return Err(SubagentToolError::ModelRouteNotAllowed(format!(
            "child LLM route \"{}/{requested_model}\" is not allowed by the current subagent model selection setting",
            provider.id
        )));
    }
    let model = llm
        .resolve_model_info(&provider.id, &requested_model, input.signal)
        .await
        .map_err(SubagentToolError::Runtime)?;
    let efforts = model
        .reasoning
        .as_ref()
        .map(|reasoning| {
            reasoning
                .efforts
                .iter()
                .map(|effort| {
                    format!(
                        "{}{} — {}{}",
                        effort.id,
                        if reasoning.default_effort.as_deref() == Some(effort.id.as_str()) {
                            " (default)"
                        } else {
                            ""
                        },
                        effort.name,
                        effort
                            .description
                            .as_deref()
                            .map(|d| format!(": {d}"))
                            .unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|lines| !lines.is_empty())
        .unwrap_or_else(|| "(no advertised reasoning efforts)".into());
    Ok(format!(
        "{}\nReasoning efforts:\n{efforts}",
        model_line(&provider.id, &model)
    ))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSelectionConfig {
    #[serde(
        default,
        rename = "agentPreset",
        skip_serializing_if = "Option::is_none"
    )]
    pub agent_preset: Option<String>,
    #[serde(
        default,
        rename = "allowedAgentPresets",
        skip_serializing_if = "Option::is_none"
    )]
    pub allowed_agent_presets: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentPresetSelection {
    config: PresetSelectionConfig,
}
impl SubagentPresetSelection {
    pub fn new(config: PresetSelectionConfig) -> Result<Self, String> {
        if let Some(allowed) = &config.allowed_agent_presets {
            if allowed.iter().collect::<BTreeSet<_>>().len() != allowed.len() {
                return Err(
                    "tool-subagent: allowedAgentPresets contains duplicate preset ids".into(),
                );
            }
            if config
                .agent_preset
                .as_ref()
                .is_some_and(|default| !allowed.contains(default))
            {
                return Err(
                    "tool-subagent: agentPreset must be included in allowedAgentPresets".into(),
                );
            }
        }
        Ok(Self { config })
    }
    pub fn validate_schema(&self) -> Result<(), String> {
        if self.config.agent_preset.as_deref() == Some("") {
            return Err("agentPreset must be non-empty".into());
        }
        if self
            .config
            .allowed_agent_presets
            .as_ref()
            .is_some_and(|a| a.is_empty() || a.iter().any(String::is_empty))
        {
            return Err("allowedAgentPresets must contain non-empty preset ids".into());
        }
        Ok(())
    }
    pub fn configured(&self) -> bool {
        self.config.agent_preset.is_some() || self.config.allowed_agent_presets.is_some()
    }
    pub fn choices(&self) -> Option<&[String]> {
        self.config.allowed_agent_presets.as_deref()
    }
    pub fn description(&self) -> String {
        let fallback = match &self.config.agent_preset {
            None => "Omit to inherit the parent agent's current preset.".into(),
            Some(default) => format!("Omit to use {default}."),
        };
        format!("Agent preset for this child. {fallback}")
    }
    pub fn assert_provider(&self, provider: &SubagentProviderFacade) -> Result<(), String> {
        if self.configured()
            && (!provider.capabilities.agent_preset || provider.inherits_parent_context)
        {
            return Err(format!(
                "tool-subagent: provider \"{}\" does not support independent agent preset selection",
                provider.name
            ));
        }
        Ok(())
    }
    pub fn resolve(&self, agent_preset: Option<&str>) -> ToolSubagentResult<Option<String>> {
        self.resolve_value(agent_preset.map(Value::from))
    }
    /// Resolve untrusted tool JSON. Presence of `agent_preset`, even null, is
    /// a selection attempt; only property absence applies the configured default.
    pub fn resolve_json(&self, args: &Value) -> ToolSubagentResult<Option<String>> {
        self.resolve_value(args.get("agent_preset").cloned())
    }
    fn resolve_value(&self, id: Option<Value>) -> ToolSubagentResult<Option<String>> {
        let Some(id) = id else {
            return Ok(self.config.agent_preset.clone());
        };
        let Some(choices) = self.choices() else {
            return Err(SubagentToolError::PresetSelectionDisabled(
                "agent_preset selection is disabled for this tool instance".into(),
            ));
        };
        let allowed = id
            .as_str()
            .is_some_and(|id| choices.iter().any(|choice| choice == id));
        if !allowed {
            return Err(SubagentToolError::PresetNotAllowed(format!(
                "agent_preset must be one of: {}",
                choices.join(", ")
            )));
        }
        Ok(id.as_str().map(str::to_owned))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubagentProviderCapabilities {
    pub depth_limit: bool,
    pub agent_options: bool,
    pub agent_preset: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentProviderFacade {
    pub name: String,
    pub inherits_parent_context: bool,
    pub capabilities: SubagentProviderCapabilities,
    pub prepare_continuable: bool,
    pub agent_route_defaults: Option<AgentOptions>,
}

/// Parsed model arguments for the delegation tool after schema validation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationToolArgs {
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

impl DelegationToolArgs {
    pub fn model_request(&self) -> DelegationModelRequest {
        delegation_model_request(&DelegationModelRequest {
            provider: self.provider.clone(),
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
}

/// Provider-independent start payload. The runtime adapter adds cancellation
/// and supplies its concrete parent-agent representation for `P`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationStartRequest<P> {
    pub provider: String,
    pub label: String,
    pub name: Option<String>,
    pub prompt: Vec<TextContentBlock>,
    pub parent: P,
    pub agent_preset: Option<String>,
    pub agent_options: Option<AgentOptions>,
    pub max_depth: Option<u64>,
    pub delivery: &'static str,
}

/// Construct the exact conditional fields of the oracle's startActivation request.
pub fn build_delegation_start_request<P>(
    provider: &str,
    args: &DelegationToolArgs,
    parent: P,
    agent_preset: Option<String>,
    agent_options: Option<AgentOptions>,
    max_depth: Option<u64>,
) -> DelegationStartRequest<P> {
    DelegationStartRequest {
        provider: provider.into(),
        label: args.description.clone(),
        name: args.name.clone(),
        prompt: vec![TextContentBlock {
            kind: "text".into(),
            text: args.prompt.clone(),
        }],
        parent,
        agent_preset,
        agent_options,
        max_depth,
        delivery: "parent",
    }
}

pub fn activation_output(name: &str) -> Value {
    json!({"kind":"activation","name":name})
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSubagentConfig {
    pub provider: String,
    #[serde(default, rename = "toolName")]
    pub tool_name: Option<String>,
    #[serde(default, rename = "modelSelection")]
    pub model_selection: Option<bool>,
    #[serde(default, rename = "modelDiscovery")]
    pub model_discovery: Option<bool>,
    #[serde(default, rename = "agentOptions")]
    pub agent_options: Option<AgentOptions>,
    #[serde(default, rename = "agentPreset")]
    pub agent_preset: Option<String>,
    #[serde(default, rename = "allowedAgentPresets")]
    pub allowed_agent_presets: Option<Vec<String>>,
    #[serde(default, rename = "maxDepth")]
    pub max_depth: Option<Value>,
}
impl ToolSubagentConfig {
    pub fn tool_name(&self) -> &str {
        self.tool_name.as_deref().unwrap_or(DEFAULT_TOOL_NAME)
    }
    pub fn model_selection_enabled(&self) -> bool {
        self.model_selection == Some(true)
    }
    pub fn preset_config(&self) -> PresetSelectionConfig {
        PresetSelectionConfig {
            agent_preset: self.agent_preset.clone(),
            allowed_agent_presets: self.allowed_agent_presets.clone(),
        }
    }
}

pub const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Local depth-validation facade mirroring `assertSubagentMaxDepth` for the
/// tool's untagged numeric/`provider-managed` config union. The subagent
/// runtime remains the owner of runtime depth accounting.
pub fn assert_tool_subagent_max_depth(max_depth: Option<&Value>) -> Result<(), String> {
    let Some(value) = max_depth else {
        return Ok(());
    };
    if value.as_str() == Some("provider-managed") {
        return Ok(());
    }
    let valid = match value {
        Value::Number(number) => number.as_f64().is_some_and(|depth| {
            depth.is_finite()
                && depth.fract() == 0.0
                && depth >= 0.0
                && !depth.is_sign_negative()
                && depth <= JS_MAX_SAFE_INTEGER as f64
        }),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("subagent maxDepth must be a non-negative safe integer".into())
    }
}

pub fn reject_removed_config_fields(keys: &[&str]) -> Result<(), String> {
    for field in ["persona", "toolFilter"] {
        if keys.contains(&field) {
            return Err(format!(
                "tool-subagent: {field} is no longer supported; configure persona and tool plugins in an Agent Preset and select it with agentPreset (spawn only)"
            ));
        }
    }
    Ok(())
}

pub fn assert_subagent_provider_configuration(
    config: &ToolSubagentConfig,
    provider: &SubagentProviderFacade,
    resolved_max_depth: Option<u64>,
) -> Result<(), String> {
    SubagentPresetSelection::new(config.preset_config())?.assert_provider(provider)?;
    if resolved_max_depth.is_some() && !provider.capabilities.depth_limit {
        return Err(format!(
            "tool-subagent: provider \"{}\" cannot enforce maxDepth (no depthLimit capability) — set maxDepth: 'provider-managed' to leave the recursion budget to the provider",
            provider.name
        ));
    }
    if config.agent_options.is_some() && !provider.capabilities.agent_options {
        return Err(format!(
            "tool-subagent: provider \"{}\" does not support child agentOptions",
            provider.name
        ));
    }
    if config.model_selection_enabled() && !provider.capabilities.agent_options {
        return Err(format!(
            "tool-subagent: provider \"{}\" does not support child model selection",
            provider.name
        ));
    }
    Ok(())
}

pub struct ProviderWording {
    pub description: &'static str,
    pub prompt_description: &'static str,
}
pub fn provider_wording(inherits_conversation: bool) -> ProviderWording {
    if inherits_conversation {
        ProviderWording {
            description: "Delegate a task to a subagent that inherits this conversation: a child agent seeded with all completed turns so far (it does not see the current in-flight turn). Use this when the subtask builds on this conversation's context — a follow-up analysis, a review, a continuation — without consuming this conversation's context for the work itself. You receive its result, not its intermediate steps.",
            prompt_description: "The task for the subagent. It already sees this conversation's completed turns, so build on them freely and state only what is new.",
        }
    } else {
        ProviderWording {
            description: "Delegate a self-contained task to a subagent (a separate agent that works in its own context) to offload focused, independent work — research, a scoped implementation, an analysis — so it does not consume this conversation's context. The subagent returns its result, not its intermediate steps.",
            prompt_description: "The complete, self-contained task for the subagent. It does not share this conversation's context, so include everything it needs.",
        }
    }
}

pub fn delegation_tool_description(
    config: &ToolSubagentConfig,
    provider: &SubagentProviderFacade,
) -> String {
    let mut description = provider_wording(provider.inherits_parent_context)
        .description
        .to_owned();
    description.push_str(" This tool starts an independently managed subagent and immediately returns its name. If you are still online when it finishes, the runtime automatically delivers its completion notice. The notice includes the final answer unless the child sent you a message just before finishing.");
    description.push_str(if provider.prepare_continuable {
        " Use `send_message` to steer it while running or continue its conversation after it finishes."
    } else { " This backend does not accept follow-up messages." });
    if config.model_selection_enabled() && provider.inherits_parent_context {
        description.push_str(" Changing the route can prevent provider-side reuse of the inherited conversation prefix.");
    }
    description
}

pub fn model_parameter_descriptions(
    config: &ToolSubagentConfig,
    provider: &SubagentProviderFacade,
) -> (String, String, String) {
    let default_route = if provider.agent_route_defaults.is_some()
        || has_configured_llm_selection(config.agent_options.as_ref())
    {
        "the default model configured for this tool"
    } else {
        "your current model and reasoning effort"
    };
    let provider_source = if config.model_discovery == Some(true) {
        " Use a provider id listed by `list_subagent_models`."
    } else {
        ""
    };
    (
        format!("LLM provider id for the subagent; requires `model`. Set only when the task needs a different model; omit `provider`, `model`, and `reasoning_effort` to run the subagent on {default_route}.{provider_source}"),
        "Model id within that provider; requires `provider`.".into(),
        "Reasoning effort id; requires `provider` and `model`. Omit to use that model's default effort.".into(),
    )
}

fn string_parameter(description: String, required: bool) -> Value {
    let mut parameter = Map::new();
    parameter.insert("type".into(), Value::from("string"));
    if required {
        parameter.insert("required".into(), Value::from(true));
    }
    parameter.insert("description".into(), Value::from(description));
    Value::Object(parameter)
}
pub fn delegation_tool_parameters(
    config: &ToolSubagentConfig,
    provider: &SubagentProviderFacade,
    preset_choices: Option<&[String]>,
    preset_description: Option<&str>,
) -> Map<String, Value> {
    let wording = provider_wording(provider.inherits_parent_context);
    let mut p = Map::new();
    p.insert("description".into(), string_parameter("A short (3-5 word) description of the delegated task, for display. Use the language of the user's current request.".into(), true));
    p.insert("name".into(), string_parameter("Optional short name for the subagent, unique among the subagents you create: lower-case letters, digits, and hyphens, starting with a letter, at most 32 characters; lead is reserved for the root agent. Omitted names default to agent-1, agent-2, and so on.".into(), false));
    p.insert(
        "prompt".into(),
        string_parameter(wording.prompt_description.into(), true),
    );
    if let (Some(choices), Some(description)) = (preset_choices, preset_description) {
        p.insert(
            "agent_preset".into(),
            json!({"type":"string","enum":choices,"description":description}),
        );
    }
    if config.model_selection_enabled() {
        let (provider, model, effort) = model_parameter_descriptions(config, provider);
        p.insert("provider".into(), string_parameter(provider, false));
        p.insert("model".into(), string_parameter(model, false));
        p.insert("reasoning_effort".into(), string_parameter(effort, false));
    }
    p
}

pub fn delegation_output_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"properties":{
        "kind":{"type":"string","required":true,"const":"activation"},
        "name":{"type":"string","required":true}}})
}

/// Fixed discovery parameter property specification consumed by the tool adapter.
pub fn list_models_parameters() -> Map<String, Value> {
    let mut parameters = Map::new();
    parameters.insert(
        "provider".into(),
        string_parameter("Provider id from the no-argument listing.".into(), false),
    );
    parameters.insert(
        "model".into(),
        string_parameter("Exact model id; requires provider.".into(), false),
    );
    parameters
}

pub fn render_started_subagent(name: &str) -> String {
    format!("started subagent {name}")
}
pub fn delegation_system_prompt(
    visible_tool_names: &[String],
    max_active_subagents: usize,
) -> String {
    let names = visible_tool_names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(" or ");
    format!(
        "Start independent delegations with {names} together in one assistant message and continue useful work while they run. The concurrency limit of all the subagents is {max_active_subagents}. When only waiting for their results remains, end your turn instead of sleeping or polling; the next result starts a new turn. Collect the subagent results required to complete the task before giving the user a final answer.\n\nBash, formatters, code generators, and scripts can overwrite concurrent edits without conflict detection; coordinate their changes explicitly. The agent integrating the work must review the final diff and run relevant tests."
    )
}
/// Apply the oracle's visibility gate: shared guidance is emitted only when
/// this instance's tool is the first sorted visible delegation tool. `visible`
/// must already contain only visible delegation-tool names in sorted order.
pub fn delegation_system_prompt_if_primary(
    tool_name: &str,
    visible: &[String],
    max_active_subagents: usize,
) -> String {
    if visible.first().map(String::as_str) != Some(tool_name) {
        return String::new();
    }
    delegation_system_prompt(visible, max_active_subagents)
}

pub fn delegation_depth_context(tool_name: &str, current: usize, maximum: usize) -> String {
    format!(
        "Delegation depth for `{tool_name}`: current {current}, maximum {maximum}, remaining levels 0. Do not call `{tool_name}` at this depth; carry out the work directly."
    )
}
pub fn missing_provider_log(provider: &str, tool_name: &str) -> String {
    format!(
        "subagent provider \"{provider}\" not registered yet; the \"{tool_name}\" tool will register when it appears"
    )
}
pub fn missing_calling_agent_error() -> SubagentToolError {
    SubagentToolError::ContextUnavailable(
        "subagent tool requires a calling agent (exec.agent was undefined)".into(),
    )
}
pub fn missing_llm_for_delegation_error() -> SubagentToolError {
    SubagentToolError::ContextUnavailable(
        "cannot resolve the selected child LLM route because the `llm` service is unavailable"
            .into(),
    )
}
pub fn provider_changed_error(provider: &str) -> SubagentToolError {
    SubagentToolError::ProviderChanged(format!(
        "subagent provider \"{provider}\" changed while resolving the child LLM route; retry the delegation"
    ))
}

/// Legacy compatibility row retained from the first shallow Rust port. New
/// integrations should use [`LlmModelInfo`] and [`model_line`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub provider: String,
    pub model: String,
    pub display_name: Option<String>,
    pub selected: bool,
    pub reasoning_efforts: Vec<String>,
}
pub fn render_model_catalog(entries: &[ModelCatalogEntry]) -> String {
    if entries.is_empty() {
        return "No selectable child models are configured.".into();
    }
    entries
        .iter()
        .map(|entry| {
            format!(
                "{}/{}{}{}",
                entry.provider,
                entry.model,
                if entry.selected { " (selected)" } else { "" },
                entry
                    .display_name
                    .as_deref()
                    .map(|n| format!(" — {n}"))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn route(p: &str, m: &str) -> AllowedModelRoute {
        AllowedModelRoute {
            provider: p.into(),
            model: m.into(),
        }
    }
    fn parent() -> AgentOptions {
        AgentOptions {
            provider: Some("alpha".into()),
            model: Some("parent-model".into()),
            reasoning_effort: Some("high".into()),
            max_tokens: None,
        }
    }
    struct Llm {
        providers: Vec<LlmProviderInfo>,
        models: Vec<LlmModelInfo>,
    }
    #[async_trait]
    impl LlmRuntimeFacade for Llm {
        fn list_providers(&self) -> Vec<LlmProviderInfo> {
            self.providers.clone()
        }
        async fn list_models(&self, _: &str) -> Result<Vec<LlmModelInfo>, String> {
            Ok(self.models.clone())
        }
        async fn resolve_model_info(
            &self,
            _: &str,
            model: &str,
            _: &dyn CancellationSignal,
        ) -> Result<LlmModelInfo, String> {
            self.models
                .iter()
                .find(|m| m.id == model)
                .cloned()
                .ok_or_else(|| "missing model".into())
        }
        async fn resolve_call_config(
            &self,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: &dyn CancellationSignal,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    struct RecordingLlm {
        calls: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
    }
    #[async_trait]
    impl LlmRuntimeFacade for RecordingLlm {
        fn list_providers(&self) -> Vec<LlmProviderInfo> {
            vec![]
        }
        async fn list_models(&self, _: &str) -> Result<Vec<LlmModelInfo>, String> {
            Ok(vec![])
        }
        async fn resolve_model_info(
            &self,
            _: &str,
            _: &str,
            _: &dyn CancellationSignal,
        ) -> Result<LlmModelInfo, String> {
            Err("unused".into())
        }
        async fn resolve_call_config(
            &self,
            provider: &str,
            model: &str,
            effort: Option<&str>,
            _: &dyn CancellationSignal,
        ) -> Result<(), String> {
            self.calls.lock().unwrap().push((
                provider.into(),
                model.into(),
                effort.map(str::to_owned),
            ));
            Ok(())
        }
    }

    #[test]
    fn preflight_inherits_parent_effort_only_for_an_unchanged_inherited_route() {
        let llm = RecordingLlm {
            calls: std::sync::Mutex::new(vec![]),
        };
        let parent = parent();
        let explicit_same = AgentOptions {
            provider: Some("alpha".into()),
            model: Some("parent-model".into()),
            reasoning_effort: None,
            max_tokens: None,
        };
        dsh_prelude::futures::executor::block_on(preflight_child_llm_route(
            &llm,
            &parent,
            Some(&explicit_same),
            &NoCancellation,
            false,
        ))
        .unwrap();
        dsh_prelude::futures::executor::block_on(preflight_child_llm_route(
            &llm,
            &parent,
            None,
            &NoCancellation,
            true,
        ))
        .unwrap();
        let changed = AgentOptions {
            provider: Some("alpha".into()),
            model: Some("other".into()),
            reasoning_effort: None,
            max_tokens: None,
        };
        dsh_prelude::futures::executor::block_on(preflight_child_llm_route(
            &llm,
            &parent,
            Some(&changed),
            &NoCancellation,
            true,
        ))
        .unwrap();
        assert_eq!(
            llm.calls.lock().unwrap().as_slice(),
            &[
                ("alpha".into(), "parent-model".into(), None),
                ("alpha".into(), "parent-model".into(), Some("high".into())),
                ("alpha".into(), "other".into(), None),
            ]
        );
    }

    #[test]
    fn malformed_and_duplicate_routes_have_exact_diagnostics() {
        let e =
            assert_allowed_model_routes_value(&json!({"provider":"p","model":"m"})).unwrap_err();
        assert_eq!(e.code(), "INVALID_MODEL_SELECTION_SETTINGS");
        assert_eq!(
            e.message(),
            "subagent model selection requires an array of routes"
        );
        let e = assert_allowed_model_routes(&[route("p", "m"), route("p", "m")]).unwrap_err();
        assert_eq!(
            e.message(),
            "subagent model selection repeats route \"p/m\""
        );
    }

    #[test]
    fn explicit_selection_merges_and_clears_effort() {
        let configured = AgentOptions {
            provider: Some("alpha".into()),
            model: Some("configured".into()),
            reasoning_effort: Some("high".into()),
            max_tokens: Some(321),
        };
        let request = DelegationModelRequest {
            provider: Some("alpha".into()),
            model: Some("selected".into()),
            reasoning_effort: None,
        };
        let policy = ModelSelectionPolicy {
            routes: vec![route("alpha", "selected")],
        };
        let merged = requested_agent_options(
            Some(&configured),
            &request,
            true,
            Some(&policy),
            &parent(),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(merged.model.as_deref(), Some("selected"));
        assert_eq!(merged.reasoning_effort, None);
        assert_eq!(merged.max_tokens, Some(321));
    }

    #[test]
    fn rejection_text_matches_policy_state_and_hint() {
        let e = assert_allowed_model_selection(None, &parent(), &route("openai", "other"), true)
            .unwrap_err();
        assert_eq!(
            e.message(),
            "child LLM route \"openai/other\" is not allowed by the current subagent model selection setting; while subagent model selection is disabled, explicit selection is limited to the parent route. Call `list_subagent_models` to see the routes you may select."
        );
        let e = requested_agent_options(
            None,
            &DelegationModelRequest {
                reasoning_effort: Some("low".into()),
                ..Default::default()
            },
            true,
            None,
            &parent(),
            true,
        )
        .unwrap_err();
        assert_eq!(e.name(), "ToolArgsError");
        assert_eq!(
            e.message(),
            "invalid arguments: child LLM `reasoning_effort` requires both `provider` and `model`; supply both or omit all three fields. Call `list_subagent_models` to see the routes you may select."
        );
    }

    #[test]
    fn settings_validate_only_when_enabled() {
        let duplicate = route("p", "m");
        assert_eq!(
            SubagentModelSelectionConfig {
                enabled: false,
                allowed_models: vec![duplicate.clone(), duplicate]
            }
            .allowed_routes()
            .unwrap(),
            None
        );
        let e = SubagentModelSelectionConfig {
            enabled: true,
            allowed_models: vec![],
        }
        .allowed_routes()
        .unwrap_err();
        assert_eq!(
            e.message(),
            "enabled subagent model selection requires at least one allowed model"
        );
    }

    struct InvalidHost;
    impl HostModelSelectionFacade for InvalidHost {
        fn allowed_routes(&self) -> ToolSubagentResult<Option<Vec<AllowedModelRoute>>> {
            Err(SubagentToolError::InvalidModelSelectionSettings(
                "invalid host".into(),
            ))
        }
    }

    #[test]
    fn delegation_resolution_samples_host_policy_lazily_and_merges_provider_defaults() {
        let parent = parent();
        let invalid = InvalidHost;
        let input = ChildAgentOptionsResolutionInput {
            configured_agent_options: None,
            provider_route_defaults: None,
            model_selection_enabled: true,
            host_model_selection: Some(&invalid),
            parent_options: &parent,
            route_discovery_visible: false,
        };
        assert!(
            resolve_child_agent_options_for_delegation(input, &DelegationModelRequest::default())
                .is_ok()
        );

        let input = ChildAgentOptionsResolutionInput {
            configured_agent_options: None,
            provider_route_defaults: None,
            model_selection_enabled: true,
            host_model_selection: Some(&invalid),
            parent_options: &parent,
            route_discovery_visible: false,
        };
        let explicit = DelegationModelRequest {
            provider: Some("alpha".into()),
            model: Some("parent-model".into()),
            reasoning_effort: None,
        };
        let error = resolve_child_agent_options_for_delegation(input, &explicit).unwrap_err();
        assert_eq!(error.message(), "invalid host");

        let defaults = AgentOptions {
            provider: Some("alpha".into()),
            model: Some("default-model".into()),
            reasoning_effort: Some("low".into()),
            max_tokens: Some(100),
        };
        let configured = AgentOptions {
            provider: None,
            model: Some("configured-model".into()),
            reasoning_effort: None,
            max_tokens: Some(321),
        };
        let input = ChildAgentOptionsResolutionInput {
            configured_agent_options: Some(&configured),
            provider_route_defaults: Some(&defaults),
            model_selection_enabled: true,
            host_model_selection: None,
            parent_options: &parent,
            route_discovery_visible: false,
        };
        let resolved =
            resolve_child_agent_options_for_delegation(input, &DelegationModelRequest::default())
                .unwrap();
        let merged = resolved.configured_child_agent_options.unwrap();
        assert_eq!(merged.provider.as_deref(), Some("alpha"));
        assert_eq!(merged.model.as_deref(), Some("configured-model"));
        assert_eq!(merged.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(merged.max_tokens, Some(321));
        assert!(resolved.requires_route_preflight);
        assert!(!resolved.inherit_parent_reasoning_effort);
    }

    async fn discovery_projects_exact_providers_models_and_efforts_inner() {
        let llm = Llm {
            providers: vec![LlmProviderInfo {
                id: "alpha".into(),
                name: "ALPHA API".into(),
            }],
            models: vec![
                LlmModelInfo {
                    id: "fast".into(),
                    name: "Fast".into(),
                    description: Some("Focused work.".into()),
                    reasoning: Some(ModelReasoningInfo {
                        efforts: vec![
                            ReasoningEffortInfo {
                                id: "low".into(),
                                name: "Low".into(),
                                description: None,
                            },
                            ReasoningEffortInfo {
                                id: "high".into(),
                                name: "High".into(),
                                description: Some("Quality first.".into()),
                            },
                        ],
                        default_effort: Some("high".into()),
                    }),
                },
                LlmModelInfo {
                    id: "plain".into(),
                    name: "Plain".into(),
                    description: None,
                    reasoning: None,
                },
            ],
        };
        static NO_CANCELLATION: NoCancellation = NoCancellation;
        fn make(llm: &Llm) -> ModelDiscoveryInput<'_> {
            ModelDiscoveryInput {
                has_calling_agent: true,
                selection_routes: Some(Ok(vec![route("alpha", "fast"), route("alpha", "plain")])),
                parent_options: AgentOptions::default(),
                llm: Some(llm),
                signal: &NO_CANCELLATION,
            }
        }
        assert_eq!(
            list_subagent_models(make(&llm), &ListSubagentModelsRequest::default())
                .await
                .unwrap(),
            "alpha — ALPHA API"
        );
        assert_eq!(
            list_subagent_models(
                make(&llm),
                &ListSubagentModelsRequest {
                    provider: Some("alpha".into()),
                    model: None
                }
            )
            .await
            .unwrap(),
            "alpha/fast — Fast: Focused work.\nalpha/plain — Plain"
        );
        assert_eq!(
            list_subagent_models(
                make(&llm),
                &ListSubagentModelsRequest {
                    provider: Some("alpha".into()),
                    model: Some("fast".into())
                }
            )
            .await
            .unwrap(),
            "alpha/fast — Fast: Focused work.\nReasoning efforts:\nlow — Low\nhigh (default) — High: Quality first."
        );
    }

    #[test]
    fn discovery_projects_exact_providers_models_and_efforts() {
        dsh_prelude::futures::executor::block_on(
            discovery_projects_exact_providers_models_and_efforts_inner(),
        );
    }

    #[test]
    fn preset_selection_matches_model_json_rules() {
        let selection = SubagentPresetSelection::new(PresetSelectionConfig {
            agent_preset: Some("writer".into()),
            allowed_agent_presets: Some(vec!["writer".into(), "reviewer".into()]),
        })
        .unwrap();
        assert_eq!(selection.resolve(None).unwrap().as_deref(), Some("writer"));
        assert_eq!(
            selection.resolve(Some("reviewer")).unwrap().as_deref(),
            Some("reviewer")
        );
        let e = selection
            .resolve_json(&json!({"agent_preset":1}))
            .unwrap_err();
        assert_eq!(e.code(), "PRESET_NOT_ALLOWED");
        assert_eq!(e.message(), "agent_preset must be one of: writer, reviewer");
    }

    #[test]
    fn provider_text_is_exact() {
        let config = ToolSubagentConfig {
            provider: "mock".into(),
            tool_name: None,
            model_selection: Some(true),
            model_discovery: Some(true),
            agent_options: None,
            agent_preset: None,
            allowed_agent_presets: None,
            max_depth: None,
        };
        let provider = SubagentProviderFacade {
            name: "mock".into(),
            inherits_parent_context: false,
            capabilities: SubagentProviderCapabilities {
                depth_limit: true,
                agent_options: true,
                agent_preset: false,
            },
            prepare_continuable: true,
            agent_route_defaults: None,
        };
        let (description, _, _) = model_parameter_descriptions(&config, &provider);
        assert_eq!(
            description,
            "LLM provider id for the subagent; requires `model`. Set only when the task needs a different model; omit `provider`, `model`, and `reasoning_effort` to run the subagent on your current model and reasoning effort. Use a provider id listed by `list_subagent_models`."
        );
        assert!(delegation_tool_description(&config, &provider).contains("Use `send_message` to steer it while running or continue its conversation after it finishes."));
    }
}
