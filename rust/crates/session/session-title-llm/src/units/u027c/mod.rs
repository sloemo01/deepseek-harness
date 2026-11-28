//! Shared execution policy for model-backed session-title providers: route
//! preparation, input/token/time bounds, cancellation, exact auxiliary request
//! logging, and stream assembly. Title wording, length targets, reasoning
//! selection, and output interpretation belong to each provider.
//!
//! Rust port of `packages/session/session-title-llm/src/index.ts`.
//!
//! Cross-lane facades (documented, narrow):
//! - [`TitleLlm`]: the `ctx.llm` `prepareCall`/stream surface, reduced to the
//!   exact operations this module composes.
//! - [`TitleLlmSession`]: the session surface (id plus event append).

use dsh_prelude::async_trait;
use std::sync::Arc;

/// Largest `setTimeout`-representable millisecond delay, mirroring
/// `MAX_TIMER_DELAY_MS` from `dsh-timeout`.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// Capability-owned timeout reason code for auxiliary title requests.
pub const SESSION_TITLE_TIMEOUT_CODE: &str = "SESSION_TITLE_TIMEOUT";

/// Required execution controls for one model-backed title request.
#[derive(Debug, Clone)]
pub struct SessionTitleLlmConfig {
    /// Maximum UTF-8 bytes in the provider-prepared user input.
    pub max_input_bytes: usize,
    /// Output-token cap for the title request, independent of conversation
    /// requests.
    pub max_output_tokens: u32,
    /// End-to-end auxiliary request deadline in milliseconds.
    pub timeout_ms: u64,
    /// Optional explicit provider route; must be paired with `model`.
    pub provider: Option<String>,
    /// Optional explicit model id; must be paired with `provider`.
    pub model: Option<String>,
}

/// Validated immutable execution controls.
pub type ResolvedSessionTitleLlmConfig = SessionTitleLlmConfig;

/// Execution failure.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct SessionTitleLlmError {
    pub message: String,
    /// Provider or capability failure code when one exists.
    pub code: Option<String>,
}

impl SessionTitleLlmError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }

    pub fn coded(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
        }
    }
}

fn assert_positive_integer(name: &str, value: u64) -> Result<(), SessionTitleLlmError> {
    if value == 0 {
        return Err(SessionTitleLlmError::new(format!(
            "session-title-llm: {name} must be a positive integer"
        )));
    }
    Ok(())
}

/// Validate and detach required execution controls.
pub fn resolve_session_title_llm_config(
    config: &SessionTitleLlmConfig,
) -> Result<ResolvedSessionTitleLlmConfig, SessionTitleLlmError> {
    assert_positive_integer("maxInputBytes", config.max_input_bytes as u64)?;
    assert_positive_integer("maxOutputTokens", u64::from(config.max_output_tokens))?;
    assert_positive_integer("timeoutMs", config.timeout_ms)?;
    if config.timeout_ms > MAX_TIMER_DELAY_MS {
        return Err(SessionTitleLlmError::new(format!(
            "session-title-llm: timeoutMs must not exceed {MAX_TIMER_DELAY_MS}"
        )));
    }
    match (&config.provider, &config.model) {
        (Some(_), None) | (None, Some(_)) => {
            return Err(SessionTitleLlmError::new(
                "session-title-llm: provider and model must be supplied together",
            ));
        }
        (Some(provider), Some(model)) => {
            if provider.is_empty() || model.is_empty() {
                return Err(SessionTitleLlmError::new(
                    "session-title-llm: provider and model overrides must be non-empty strings",
                ));
            }
        }
        (None, None) => {}
    }
    Ok(config.clone())
}

/// Exact auxiliary model route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleLlmRoute {
    pub provider: String,
    pub model: String,
}

/// Provider-prepared model input, source-message attribution, and the
/// provider-owned reasoning selector forwarded to the LLM `prepareCall`.
pub struct SessionTitleLlmPreparedRequest {
    /// Exact system prompt supplied by the provider.
    pub system: String,
    /// Exact user message text supplied by the provider, including any framing.
    pub input: String,
    /// Exact human `user/message` seqs represented by `input`, in log order.
    pub message_seqs: Vec<u64>,
    /// Provider-owned reasoning selection for the captured route.
    pub select_reasoning_effort: Arc<dyn Fn(&TitleLlmModelInfo) -> Option<String> + Send + Sync>,
}

/// Detached model metadata the reasoning selector reads.
#[derive(Debug, Clone, Default)]
pub struct TitleLlmModelInfo {
    /// Supported reasoning effort ids in route preference order.
    pub reasoning_efforts: Vec<String>,
}

/// Terminal finish kinds forwarded to a provider for its own interpretation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTitleLlmFinish {
    Stop,
    ToolCalls,
    MaxTokens,
}

/// One assembled content block in stream order.
#[derive(Debug, Clone, PartialEq)]
pub enum TitleLlmBlock {
    Text {
        text: String,
    },
    ToolCall {
        name: String,
    },
    /// Every other block kind the provider does not inspect.
    Other,
}

/// Assembled auxiliary model response for one provider to interpret.
pub struct SessionTitleLlmResponse {
    /// Assembled content blocks in stream order; the provider rejects
    /// unwanted block types.
    pub blocks: Vec<TitleLlmBlock>,
    /// Terminal finish reason forwarded without title-output interpretation.
    pub finish: SessionTitleLlmFinish,
    /// Exact auxiliary model route that produced the response.
    pub model: TitleLlmRoute,
}

/// Narrow cross-lane facade for the auxiliary LLM call surface.
#[async_trait]
pub trait TitleLlm: Send + Sync {
    /// Prepare and execute one auxiliary call. The implementation owns
    /// `prepareCall` controls composition, streaming, and the finish reason;
    /// this module owns bounds, logging, and cancellation.
    async fn execute(
        &self,
        route: &TitleLlmRoute,
        max_tokens: u32,
        system: &str,
        input: &str,
        reasoning_effort: Option<String>,
        timeout_ms: u64,
    ) -> Result<(Vec<TitleLlmBlock>, SessionTitleLlmFinish), SessionTitleLlmError>;
}

/// Narrow cross-lane facade for the session surface.
pub trait TitleLlmSession: Send + Sync {
    fn id(&self) -> String;
    /// Append the exact `session/title-llm-request` pre-dispatch record.
    fn append_title_llm_request(&self, record: TitleLlmRequestRecord);
}

/// Exact model-visible request recorded before one auxiliary title dispatch.
#[derive(Debug, Clone)]
pub struct TitleLlmRequestRecord {
    /// Registered title-provider identity responsible for the request.
    pub title_provider: String,
    /// Exact human `user/message` seqs represented in `messages`.
    pub message_seqs: Vec<u64>,
    /// Exact auxiliary LLM route.
    pub route: TitleLlmRoute,
    /// Exact auxiliary system prompt.
    pub system: String,
    /// Exact auxiliary user input text.
    pub input: String,
    /// Exact auxiliary output-token cap.
    pub max_tokens: u32,
    /// Resolved reasoning effort when recorded.
    pub reasoning_effort: Option<String>,
}

/// Inputs the title service hands to execution: its session, logged route,
/// and cancellation state.
pub struct TitleLlmExecutionContext {
    pub session: Arc<dyn TitleLlmSession>,
    /// Exact current logged main-request route, when one has been recorded.
    pub route: Option<TitleLlmRoute>,
    pub aborted: bool,
}

/// Resolve the explicit pair or the exact route captured from `request/header`.
fn resolve_route(
    config: &ResolvedSessionTitleLlmConfig,
    request_route: Option<&TitleLlmRoute>,
) -> Result<TitleLlmRoute, SessionTitleLlmError> {
    if let (Some(provider), Some(model)) = (&config.provider, &config.model) {
        return Ok(TitleLlmRoute {
            provider: provider.clone(),
            model: model.clone(),
        });
    }
    request_route.cloned().ok_or_else(|| {
        SessionTitleLlmError::new(
            "session-title-llm: no logged request route is available; configure provider and model together",
        )
    })
}

/// Execute one prepared auxiliary title request.
///
/// The provider owns the system prompt, user input, reasoning selection, and
/// output interpretation. This function owns route preparation, the final
/// input byte limit, the output-token cap, the end-to-end deadline,
/// cancellation, the exact `session/title-llm-request` record, and stream
/// assembly.
pub async fn execute_session_title_llm(
    llm: &Arc<dyn TitleLlm>,
    config: &ResolvedSessionTitleLlmConfig,
    context: &TitleLlmExecutionContext,
    title_provider: &str,
    prepared: &SessionTitleLlmPreparedRequest,
    model_info: &TitleLlmModelInfo,
) -> Result<SessionTitleLlmResponse, SessionTitleLlmError> {
    if context.aborted {
        return Err(SessionTitleLlmError::new(
            "session-title-llm: request aborted",
        ));
    }
    if prepared.message_seqs.is_empty() {
        return Err(SessionTitleLlmError::new(
            "session-title-llm: at least one source message is required",
        ));
    }
    let input_bytes = prepared.input.len();
    if input_bytes > config.max_input_bytes {
        return Err(SessionTitleLlmError::new(format!(
            "session-title-llm: input is {input_bytes} bytes, exceeding maxInputBytes {}",
            config.max_input_bytes
        )));
    }
    let route = resolve_route(config, context.route.as_ref())?;
    let effort = (prepared.select_reasoning_effort)(model_info);
    context
        .session
        .append_title_llm_request(TitleLlmRequestRecord {
            title_provider: title_provider.to_string(),
            message_seqs: prepared.message_seqs.clone(),
            route: route.clone(),
            system: prepared.system.clone(),
            input: prepared.input.clone(),
            max_tokens: config.max_output_tokens,
            reasoning_effort: effort.clone(),
        });
    if context.aborted {
        return Err(SessionTitleLlmError::new(
            "session-title-llm: request aborted",
        ));
    }
    let (blocks, finish) = llm
        .execute(
            &route,
            config.max_output_tokens,
            &prepared.system,
            &prepared.input,
            effort,
            config.timeout_ms,
        )
        .await?;
    Ok(SessionTitleLlmResponse {
        blocks,
        finish,
        model: route,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SessionTitleLlmConfig {
        SessionTitleLlmConfig {
            max_input_bytes: 4096,
            max_output_tokens: 64,
            timeout_ms: 10_000,
            provider: None,
            model: None,
        }
    }

    #[test]
    fn rejects_unpaired_route_override() {
        let mut candidate = config();
        candidate.provider = Some("deepseek".to_string());
        assert!(resolve_session_title_llm_config(&candidate).is_err());
    }

    #[test]
    fn rejects_zero_and_overflowing_controls() {
        let mut candidate = config();
        candidate.timeout_ms = 0;
        assert!(resolve_session_title_llm_config(&candidate).is_err());
        let mut candidate = config();
        candidate.timeout_ms = MAX_TIMER_DELAY_MS + 1;
        assert!(resolve_session_title_llm_config(&candidate).is_err());
    }

    #[test]
    fn accepts_explicit_pair() {
        let mut candidate = config();
        candidate.provider = Some("deepseek".to_string());
        candidate.model = Some("deepseek-chat".to_string());
        assert!(resolve_session_title_llm_config(&candidate).is_ok());
    }
}
