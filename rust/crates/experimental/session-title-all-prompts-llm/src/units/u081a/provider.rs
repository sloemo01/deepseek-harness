//! The all-prompts provider registration and generation flow. Exact port of
//! `apply` and the provider's `generate` from the oracle
//! `packages/experimental/session-title-all-prompts-llm/src/index.ts`.

use super::config::ResolvedConfig;
use super::output::{TitleOutputError, title_from_response};
use super::prompt::{frame_messages, system_prompt};
use super::types::{
    SessionTitleLlmPreparedRequest, SessionTitleLlmResponse, SessionTitleModelIdentity,
    SessionTitleProviderRequest, SessionTitleSource,
};

/// The oracle's exported plugin `name` and registered provider id.
pub const PROVIDER_NAME: &str = "session-title-all-prompts-llm";

/// The oracle's `automatic` registration mode.
pub const AUTOMATIC_MODE: &str = "all-prompts";

/// Provider output before service-owned normalization and log acceptance.
/// Mirrors `SessionTitleProviderResult` in the session-title oracle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTitleProviderResult {
    /// Proposed title text.
    pub title: String,
    /// Exact seqs from `request.messages` used by this result.
    pub message_seqs: Vec<u64>,
    /// Auxiliary LLM route, when generation used a model.
    pub model: SessionTitleModelIdentity,
}

/// Cross-lane executor seam: the oracle's `executeSessionTitleLlm` from
/// `packages/session/session-title-llm/src/index.ts`, owned by migration unit
/// `u027c` of crate `dsh-session-session-title-llm` (a placeholder at the time
/// of writing). The implementor owns route preparation, the input byte limit,
/// the output-token cap, the end-to-end deadline, cancellation, the exact
/// `session/title-llm-request` session record, and stream assembly — including
/// this provider's reasoning selection rule, `selectReasoningEffort`, which
/// picks the route's least supported effort (`model.reasoning?.efforts[0]?.id`).
/// The integrator should wire this trait to the real `u027c` execution module.
pub trait SessionTitleLlmExecutor {
    /// Execute one prepared auxiliary title request. Implementations must
    /// reproduce the oracle's failure behavior: empty `message_seqs`,
    /// `maxInputBytes` overflow, missing route, deadline, cancellation, and
    /// operational finish failures all error before or during dispatch.
    fn execute_session_title_llm(
        &self,
        config: &ResolvedConfig,
        request: &SessionTitleProviderRequest,
        prepared: SessionTitleLlmPreparedRequest,
    ) -> impl Future<Output = Result<SessionTitleLlmResponse, TitleOutputError>> + Send;
}

/// The all-prompts model provider: the oracle's `generate` implementation.
///
/// Anchors on the current title only when its source kind is `provider`,
/// builds the language-aware system prompt and JSON-framed input, executes
/// through the injected executor, and interprets the response.
pub struct AllPromptsLlmTitleProvider<E> {
    /// Validated immutable provider policy.
    pub config: ResolvedConfig,
    /// Injected execution seam for the shared session-title LLM machinery.
    pub executor: E,
}

impl<E: SessionTitleLlmExecutor> AllPromptsLlmTitleProvider<E> {
    /// Exact port of the oracle provider's `generate(request)`.
    pub async fn generate(
        &self,
        request: &SessionTitleProviderRequest,
    ) -> Result<SessionTitleProviderResult, TitleOutputError> {
        let message_seqs: Vec<u64> = request.messages.iter().map(|message| message.seq).collect();
        // The oracle anchors only on `source.kind === 'provider'` titles.
        let anchor: Option<&str> = match &request.current_title {
            Some(current) if matches!(current.source, SessionTitleSource::Provider { .. }) => {
                Some(current.title.as_str())
            }
            _ => None,
        };
        let prepared = SessionTitleLlmPreparedRequest {
            system: system_prompt(&self.config, anchor.is_some()),
            input: frame_messages(&request.messages, anchor),
            message_seqs: message_seqs.clone(),
        };
        let response = self
            .executor
            .execute_session_title_llm(&self.config, request, prepared)
            .await?;
        Ok(SessionTitleProviderResult {
            title: title_from_response(&response)?,
            message_seqs,
            model: response.model,
        })
    }
}

/// Registration shape mirroring what the oracle passes to
/// `ctx.sessionTitle.register`: the branded provider id, the `all-prompts`
/// automatic cadence, and the provider itself. The concrete service
/// registration is owned by the session-title lane (`u037c`); this facade
/// documents exactly what this plugin contributes.
pub struct ProviderRegistration<E> {
    /// Registered provider identity: `"session-title-all-prompts-llm"`.
    pub id: String,
    /// Automatic generation cadence: `"all-prompts"`.
    pub automatic: String,
    /// The provider implementation.
    pub provider: AllPromptsLlmTitleProvider<E>,
}

/// Build the registration exactly as the oracle's `apply` does.
pub fn register<E: SessionTitleLlmExecutor>(
    config: ResolvedConfig,
    executor: E,
) -> ProviderRegistration<E> {
    ProviderRegistration {
        id: PROVIDER_NAME.to_string(),
        automatic: AUTOMATIC_MODE.to_string(),
        provider: AllPromptsLlmTitleProvider { config, executor },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u081a::types::{
        ContentBlock, SessionTitleLlmFinish, SessionTitleSnapshot, SessionTitleUserMessage,
    };
    use std::sync::Mutex;

    struct RecordingExecutor {
        prepared: Mutex<Vec<SessionTitleLlmPreparedRequest>>,
        response: SessionTitleLlmResponse,
    }

    impl SessionTitleLlmExecutor for RecordingExecutor {
        async fn execute_session_title_llm(
            &self,
            _config: &ResolvedConfig,
            _request: &SessionTitleProviderRequest,
            prepared: SessionTitleLlmPreparedRequest,
        ) -> Result<SessionTitleLlmResponse, TitleOutputError> {
            self.prepared.lock().unwrap().push(prepared);
            Ok(SessionTitleLlmResponse {
                blocks: self.response.blocks.clone(),
                finish: self.response.finish,
                model: self.response.model.clone(),
            })
        }
    }

    fn config() -> ResolvedConfig {
        ResolvedConfig {
            max_input_bytes: 8192,
            max_output_tokens: 64,
            timeout_ms: 15000,
            provider: None,
            model: None,
            target_words: 6,
            target_cjk_characters: 14,
        }
    }

    fn model() -> SessionTitleModelIdentity {
        SessionTitleModelIdentity {
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
        }
    }

    fn executor(text: &str) -> RecordingExecutor {
        RecordingExecutor {
            prepared: Mutex::new(Vec::new()),
            response: SessionTitleLlmResponse {
                blocks: vec![ContentBlock::Text {
                    text: text.to_string(),
                }],
                finish: SessionTitleLlmFinish::Stop,
                model: model(),
            },
        }
    }

    fn request(current_title: Option<SessionTitleSnapshot>) -> SessionTitleProviderRequest {
        SessionTitleProviderRequest {
            session_id: "session-1".to_string(),
            messages: vec![
                SessionTitleUserMessage {
                    seq: 3,
                    text: "first prompt".to_string(),
                },
                SessionTitleUserMessage {
                    seq: 9,
                    text: "follow up".to_string(),
                },
            ],
            route: Some(model()),
            current_title,
        }
    }

    fn run<F: Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn generate_without_anchor_uses_array_framing_and_short_prompt() {
        let provider = register(config(), executor("Fresh Title"));
        let result = run(provider.provider.generate(&request(None))).unwrap();
        assert_eq!(result.title, "Fresh Title");
        assert_eq!(result.message_seqs, vec![3, 9]);
        assert_eq!(result.model, model());
        let prepared = provider.provider.executor.prepared.lock().unwrap();
        assert_eq!(prepared.len(), 1);
        assert!(
            prepared[0].input.starts_with(
                "Generate the session title from this JSON array of human messages:\n"
            )
        );
        assert!(!prepared[0].system.contains("currentTitle"));
        assert_eq!(prepared[0].message_seqs, vec![3, 9]);
    }

    #[test]
    fn provider_sourced_title_anchors_update_framing() {
        let anchor = SessionTitleSnapshot {
            title: "Existing".to_string(),
            message_seqs: vec![3],
            source: SessionTitleSource::Provider {
                provider: PROVIDER_NAME.to_string(),
                model: Some(model()),
            },
            event_seq: 5,
            updated_at: 1000,
        };
        let provider = register(config(), executor("Existing"));
        run(provider.provider.generate(&request(Some(anchor)))).unwrap();
        let prepared = provider.provider.executor.prepared.lock().unwrap();
        assert!(prepared[0].input.starts_with(
            "Update the session title from this JSON object:\n{\"currentTitle\":\"Existing\""
        ));
        assert!(prepared[0].system.contains("return it exactly unchanged."));
    }

    #[test]
    fn fallback_or_user_titles_do_not_anchor() {
        for source in [SessionTitleSource::Fallback, SessionTitleSource::User] {
            let snapshot = SessionTitleSnapshot {
                title: "Pinned".to_string(),
                message_seqs: vec![],
                source,
                event_seq: 5,
                updated_at: 1000,
            };
            let provider = register(config(), executor("Fresh"));
            run(provider.provider.generate(&request(Some(snapshot)))).unwrap();
            let prepared = provider.provider.executor.prepared.lock().unwrap();
            assert!(
                prepared[0]
                    .input
                    .starts_with("Generate the session title from this JSON array")
            );
        }
    }
}
