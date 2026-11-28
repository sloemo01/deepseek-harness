//! Shared in-process child composition and delegation-policy facts.

use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId};
use dsh_core::session_header::SessionOrigin;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use crate::units::u021a::depth::delegation_depth_of;
use crate::units::u021a::descriptor::ToolRestriction;
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::types::{Agent, AgentOptions};

/// Error shape for a depth-cap rejection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentDepthError {
    pub attempted_depth: u64,
    pub max_depth: u64,
    pub error: SubagentError,
}

impl SubagentDepthError {
    pub fn new(attempted_depth: u64, max_depth: u64) -> Self {
        Self {
            attempted_depth,
            max_depth,
            error: SubagentError::new(
                format!("subagent depth {attempted_depth} exceeds maxDepth {max_depth}"),
                SubagentErrorCode::DepthExceeded,
            ),
        }
    }
}

/// Resolve the child's delegation depth from its parent and enforce an optional cap.
pub fn resolve_child_depth(parent: &Agent, max_depth: Option<u64>) -> Result<u64, SubagentError> {
    let parent_depth = delegation_depth_of(parent)?;
    let child_depth = parent_depth
        .checked_add(1)
        .filter(|depth| *depth <= MAX_SAFE_INTEGER);
    let Some(child_depth) = child_depth else {
        return Err(SubagentError::new(
            "subagent child depth exceeds the safe-integer range",
            SubagentErrorCode::InvalidDepth,
        ));
    };
    if let Some(max_depth) = max_depth
        && child_depth > max_depth
    {
        return Err(SubagentDepthError::new(child_depth, max_depth).error);
    }
    Ok(child_depth)
}

/// Request-header route used when the parent has already made a model request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DelegationRequestConfig {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}

/// Resolve the parent values inherited by a child. If the parent's latest
/// request header exists it owns provider/model/reasoning effort; creation
/// options retain maxTokens and extension values.
pub fn parent_agent_options_for_delegation(
    parent: &Agent,
    request_config: Option<&DelegationRequestConfig>,
) -> AgentOptions {
    let Some(request_config) = request_config else {
        return parent.options.clone();
    };
    let mut resolved = parent.options.clone();
    resolved.provider = request_config.provider.clone();
    resolved.model = request_config.model.clone();
    resolved.reasoning_effort = request_config.reasoning_effort.clone();
    resolved
}

fn merge_options(base: &AgentOptions, requested: &AgentOptions) -> AgentOptions {
    let mut resolved = base.clone();
    if requested.provider.is_some() {
        resolved.provider = requested.provider.clone();
    }
    if requested.model.is_some() {
        resolved.model = requested.model.clone();
    }
    if requested.reasoning_effort.is_some() {
        resolved.reasoning_effort = requested.reasoning_effort.clone();
    }
    if requested.max_tokens.is_some() {
        resolved.max_tokens = requested.max_tokens;
    }
    if requested.subagent_depth.is_some() {
        resolved.subagent_depth = requested.subagent_depth;
    }
    for (key, value) in &requested.extra {
        resolved.extra.insert(key.clone(), value.clone());
    }
    resolved
}

/// Resolve the child's AgentOptions. Changing provider or model without naming
/// an effort clears the parent's route-owned effort.
pub fn resolve_child_agent_options(
    parent: &Agent,
    parent_request_config: Option<&DelegationRequestConfig>,
    requested: Option<&AgentOptions>,
    child_depth: u64,
) -> AgentOptions {
    let parent_options = parent_agent_options_for_delegation(parent, parent_request_config);
    let parent_provider = parent_options.provider.clone();
    let parent_model = parent_options.model.clone();
    let mut resolved = match requested {
        None => parent_options.clone(),
        Some(requested) => merge_options(&parent_options, requested),
    };
    resolved.subagent_depth = Some(child_depth);
    let route_changed = resolved.provider != parent_provider || resolved.model != parent_model;
    if route_changed
        && requested
            .and_then(|value| value.reasoning_effort.as_ref())
            .is_none()
    {
        resolved.reasoning_effort = None;
    }
    resolved
}

/// Durable creation metadata for the child session header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ChildSessionMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    pub parent_session: SessionId,
    pub is_seeded: bool,
    pub origin: SessionOrigin,
    pub delegation_depth: u64,
}

/// Build the child session's durable creation metadata.
pub fn child_session_meta(
    parent: &Agent,
    child_depth: u64,
    is_seeded: bool,
    selected_preset: Option<String>,
    inherited_preset: Option<String>,
) -> ChildSessionMeta {
    ChildSessionMeta {
        cwd: parent.session_header.cwd.clone(),
        agent_preset: selected_preset.or(inherited_preset),
        parent_session: parent.session_header.id.clone(),
        is_seeded,
        origin: SessionOrigin::Subagent,
        delegation_depth: child_depth,
    }
}

/// The scoped composition a child agent's creation window applies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ChildComposition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_filter: Option<ToolRestriction>,
}

/// Model-facing delegation-scope and message-authorship statement for every in-process child.
pub const SUBAGENT_DELEGATION_CONTEXT: &str = "You are a delegated subagent: your permission scope was fixed when you were started and cannot be widened from inside this session — operations that require approval are rejected automatically. When the task needs access beyond that scope, do not retry the denied operation; state the limitation in your reply so the delegating agent can handle it. Messages from other agents begin with \"Agent <name> sent a message:\". Other user messages come from the human user, who reads this conversation directly. You can still message other agents to coordinate, but answer the human user in your reply.";

/// Policy seeded onto a child session's log at the delegation boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DelegatedPolicyOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<String>,
}

/// Capture delegated permission state from explicitly supplied service facts.
/// `permission_preset` is retained only for `auto` or `danger-full-access`;
/// `approval_available` pins the child policy to `never`.
pub fn capture_delegated_policy_overrides(
    permission_preset: Option<&str>,
    sandbox_mode: Option<String>,
    approval_available: bool,
) -> DelegatedPolicyOverrides {
    DelegatedPolicyOverrides {
        permission_preset: match permission_preset {
            Some("auto") | Some("danger-full-access") => permission_preset.map(ToOwned::to_owned),
            _ => None,
        },
        sandbox_mode,
        approval_policy: approval_available.then(|| "never".to_owned()),
    }
}

/// Event payloads appended onto the child's own log as delegated policy, in the
/// exact TypeScript append order.
pub fn delegated_policy_event_data(
    overrides: &DelegatedPolicyOverrides,
) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    if let Some(mode) = &overrides.sandbox_mode {
        events.push((
            "sandbox/mode",
            json!({"mode": mode, "source": "delegation"}),
        ));
    }
    if let Some(policy) = &overrides.approval_policy {
        events.push((
            "approval/policy",
            json!({"policy": policy, "source": "delegation"}),
        ));
    }
    if let Some(preset) = &overrides.permission_preset {
        events.push(("permission/preset", json!({"preset": preset})));
    }
    events
}
