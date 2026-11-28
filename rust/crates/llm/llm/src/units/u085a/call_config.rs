//! Conversation call configuration values and equality.

use super::types::{LlmResolvedModelInfo, ReasoningEffortId};

/// Concrete generation controls; omitted controls use route defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LlmCallControls {
    pub reasoning_effort: Option<ReasoningEffortId>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub stop: Option<Vec<String>>,
}

/// Provider, model, reasoning effort, and sampling scalars of one conversation request.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmCallConfig {
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<ReasoningEffortId>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub stop: Option<Vec<String>>,
}

/// Effective config fields supplied by exact-model adapter resolution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LlmCallConfigAdapterDefaults {
    pub reasoning_effort: bool,
    pub max_tokens: bool,
}

/// Pure synchronous control selection before defaults and validation.
pub type ConfigureCall = dyn Fn(&LlmCallControls, &LlmResolvedModelInfo) -> LlmCallControls + Send + Sync;

/// Field-wise equality, including element-wise stop-list equality.
pub fn call_config_equals_config(left: &LlmCallConfig, right: &LlmCallConfig) -> bool {
    left.provider == right.provider
        && left.model == right.model
        && left.reasoning_effort == right.reasoning_effort
        && left.temperature == right.temperature
        && left.max_tokens == right.max_tokens
        && left.stop == right.stop
}

/// Compare a wire request's embedded call fields with a configuration.
pub fn call_config_equals_options(options: &super::types::GenerateOptions, config: &LlmCallConfig) -> bool {
    options.provider == config.provider
        && options.model == config.model
        && options.reasoning_effort == config.reasoning_effort
        && options.temperature == config.temperature
        && options.max_tokens == config.max_tokens
        && options.stop == config.stop
}

pub fn config_from_options(options: &super::types::GenerateOptions) -> LlmCallConfig {
    LlmCallConfig {
        provider: options.provider.clone(),
        model: options.model.clone(),
        reasoning_effort: options.reasoning_effort.clone(),
        temperature: options.temperature,
        max_tokens: options.max_tokens,
        stop: options.stop.clone(),
    }
}

/// Process-local loop-request identity in JavaScript relies on object identity.
/// Rust uses an explicit marker bit because values cross owners by move rather
/// than by shared object references; session-loop integration sets it when it
/// assembles a logged request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AgentLoopRequestMarker(pub bool);

pub fn mark_agent_loop_request() -> AgentLoopRequestMarker { AgentLoopRequestMarker(true) }

pub fn is_agent_loop_request(marker: AgentLoopRequestMarker) -> bool { marker.0 }
