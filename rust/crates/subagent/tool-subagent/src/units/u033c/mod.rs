//! Delegation-tool model and preset selection semantics.
//!
//! This module owns validation and deterministic merging; registry integration is
//! supplied by the harness tool facade because native registration is centralized.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedModelRoute {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOptions {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationModelRequest {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentToolError {
    InvalidModelSelectionSettings(String),
    ModelSelectionDisabled(String),
    ModelRouteNotAllowed(String),
    Args(String),
}
impl std::fmt::Display for SubagentToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (c, m) = match self {
            Self::InvalidModelSelectionSettings(m) => ("INVALID_MODEL_SELECTION_SETTINGS", m),
            Self::ModelSelectionDisabled(m) => ("MODEL_SELECTION_DISABLED", m),
            Self::ModelRouteNotAllowed(m) => ("MODEL_ROUTE_NOT_ALLOWED", m),
            Self::Args(m) => ("TOOL_ARGS", m),
        };
        write!(f, "{c}: {m}")
    }
}
impl std::error::Error for SubagentToolError {}

/// Stable identity for one provider/model pair. NUL is deliberately unambiguous.
pub fn model_route_key(route: &AllowedModelRoute) -> String {
    format!("{}\0{}", route.provider, route.model)
}
fn has_text(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|s| !s.is_empty())
}

/// Read route fields treating model-generated empty strings as omitted values.
pub fn delegation_model_request(args: &DelegationModelRequest) -> DelegationModelRequest {
    DelegationModelRequest {
        provider: if has_text(&args.provider) {
            args.provider.clone()
        } else {
            None
        },
        model: if has_text(&args.model) {
            args.model.clone()
        } else {
            None
        },
        reasoning_effort: if has_text(&args.reasoning_effort) {
            args.reasoning_effort.clone()
        } else {
            None
        },
    }
}
pub fn has_delegation_model_request(request: &DelegationModelRequest) -> bool {
    request.provider.is_some() || request.model.is_some() || request.reasoning_effort.is_some()
}

/// Validate exact non-empty route entries and reject duplicates at the durable boundary.
pub fn assert_allowed_model_routes(routes: &[AllowedModelRoute]) -> Result<(), SubagentToolError> {
    let mut seen = BTreeSet::new();
    for route in routes {
        if route.provider.is_empty() || route.model.is_empty() {
            return Err(SubagentToolError::InvalidModelSelectionSettings(
                "subagent model selection requires non-empty provider and model ids".into(),
            ));
        }
        let key = model_route_key(route);
        if !seen.insert(key) {
            return Err(SubagentToolError::InvalidModelSelectionSettings(format!(
                "subagent model selection repeats route \"{}/{}\"",
                route.provider, route.model
            )));
        }
    }
    Ok(())
}

const ROUTE_DISCOVERY_HINT: &str = " Call `list_subagent_models` to see the routes you may select.";

/// Merge explicit selection over configured child defaults. Provider/model are
/// atomic; effort alone is invalid; an omitted effort clears inherited effort.
pub fn requested_agent_options(
    configured: Option<&AgentOptions>,
    request: &DelegationModelRequest,
    enabled: bool,
    policy: Option<&[AllowedModelRoute]>,
    parent: &AgentOptions,
    route_discovery_visible: bool,
) -> Result<Option<AgentOptions>, SubagentToolError> {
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
        let base = if request.reasoning_effort.is_none() {
            "child LLM `provider` and `model` must be supplied together."
        } else {
            "child LLM `reasoning_effort` requires both `provider` and `model`; supply both or omit all three fields."
        };
        return Err(SubagentToolError::Args(format!("{base}{hint}")));
    };
    let route = AllowedModelRoute {
        provider: provider.clone(),
        model: model.clone(),
    };
    if let Some(routes) = policy {
        assert_allowed_model_routes(routes)?;
        if !routes.iter().any(|candidate| candidate == &route) {
            return Err(SubagentToolError::ModelRouteNotAllowed(format!(
                "child LLM route \"{provider}/{model}\" is not allowed by user settings.{hint}"
            )));
        }
    } else if parent.provider.as_deref() != Some(provider.as_str())
        || parent.model.as_deref() != Some(model.as_str())
    {
        return Err(SubagentToolError::ModelRouteNotAllowed(format!(
            "child LLM route \"{provider}/{model}\" is not allowed because model selection settings are unavailable.{hint}"
        )));
    }
    let mut merged = configured.cloned().unwrap_or_default();
    merged.provider = Some(provider);
    merged.model = Some(model);
    merged.reasoning_effort = request.reasoning_effort.clone();
    Ok(Some(merged))
}

/// Model-facing catalog row for `list_subagent_models`.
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
    #[test]
    fn empty_strings_are_omitted() {
        let x = delegation_model_request(&DelegationModelRequest {
            provider: Some("".into()),
            model: Some("m".into()),
            reasoning_effort: None,
        });
        assert!(x.provider.is_none());
        assert!(x.model.is_some())
    }
    #[test]
    fn duplicate_routes_rejected() {
        let r = AllowedModelRoute {
            provider: "p".into(),
            model: "m".into(),
        };
        assert!(assert_allowed_model_routes(&[r.clone(), r]).is_err())
    }
}
