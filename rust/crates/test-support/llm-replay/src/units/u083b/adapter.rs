//! Native replay engine, provider adapter, installation handle, and plugin entry.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_cordis::Context;
use dsh_llm_llm::units::u085a::{
    AdapterRegistration, FinishReason, GenerateOptions, LlmAdapter, LlmAdapterRegistry,
    LlmConfigurableProvider, LlmDiscoveredModel, LlmError, LlmFailure, LlmImageRequestPrice,
    LlmModelBadge, LlmModelContext, LlmModelDiscoveryRequest, LlmModelReasoningInfo,
    LlmProviderInfo, LlmReasoningEffortInfo, LlmResolvedModelInfo, LocalizedText, ModelModality,
    RequestImageAttachment, ResolvedRetryPolicy, StreamChunk, request_image_handle_text,
    resolve_retry_policy,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use futures::stream::BoxStream;
use tokio_util::sync::CancellationToken;

use super::script::{load_session_scripts, materialize_session_tokens, resolve_scripted_entry};
use super::{
    Config, NAME, ReplayConfig, ReplayEntry, ReplayError, ReplayModelConfig, ReplayProviderConfig,
    ReplayResult, SessionScript, err,
};

const ANON: &str = "\0anon\0";

fn replay_llm_error(error: ReplayError) -> LlmError {
    LlmError::new(error.message(), "REPLAY")
}

fn failure(message: impl Into<String>, code: impl Into<String>) -> LlmFailure {
    LlmFailure::new(message, code)
}

fn error_finish(message: impl Into<String>, code: impl Into<String>) -> StreamChunk {
    StreamChunk::Finish {
        reason: FinishReason::Error {
            failure: failure(message, code),
        },
        replay_state: None,
    }
}

fn aborted_finish() -> StreamChunk {
    StreamChunk::Finish {
        reason: FinishReason::Aborted {
            failure: failure("aborted", "ABORTED"),
        },
        replay_state: None,
    }
}

/// Whether the scripted provider call reached the live adapter's post-2xx commit point.
pub fn provider_accepted(entry: &ReplayEntry) -> bool {
    match entry {
        ReplayEntry::Chunks { .. } | ReplayEntry::Hang { .. } => true,
        ReplayEntry::Throw {
            chunks, accepted, ..
        } => accepted.unwrap_or(!chunks.is_empty()),
    }
}

#[derive(Default)]
struct ReplayState {
    bound: HashMap<String, BoundScript>,
    live_session_ids: Vec<Option<String>>,
    next_script: usize,
}

struct BoundScript {
    entries: Vec<ReplayEntry>,
    cursor: usize,
}

/// Positional per-session replay binding shared by the adapter and teardown checks.
pub struct ReplayEngine {
    scripts: Vec<SessionScript>,
    pace_ms: u64,
    state: Mutex<ReplayState>,
}

impl ReplayEngine {
    pub fn new(config: &ReplayConfig) -> ReplayResult<Arc<Self>> {
        let pace_ms = config.pace_ms.unwrap_or(0.0);
        if pace_ms.fract() != 0.0 || pace_ms < 0.0 || !pace_ms.is_finite() {
            return err(format!(
                "llm-replay: paceMs must be a non-negative integer, got {}",
                config.pace_ms.unwrap_or(f64::NAN)
            ));
        }
        let scripts = load_session_scripts(config)?;
        Ok(Arc::new(Self {
            pace_ms: pace_ms as u64,
            state: Mutex::new(ReplayState {
                live_session_ids: vec![None; scripts.len()],
                ..ReplayState::default()
            }),
            scripts,
        }))
    }

    pub fn scripts(&self) -> &[SessionScript] {
        &self.scripts
    }

    fn claim(
        &self,
        options: &GenerateOptions,
    ) -> (
        Vec<ReplayEntry>,
        usize,
        usize,
        bool,
        Vec<Option<String>>,
        Option<ReplayEntry>,
    ) {
        let key = options
            .session_id
            .clone()
            .unwrap_or_else(|| ANON.to_owned());
        let mut state = self.state.lock().expect("llm replay state poisoned");
        let mut unrecorded = false;
        if !state.bound.contains_key(&key) {
            if let Some(script) = self.scripts.get(state.next_script) {
                let index = state.next_script;
                state.next_script += 1;
                state.bound.insert(
                    key.clone(),
                    BoundScript {
                        entries: script.entries.clone(),
                        cursor: 0,
                    },
                );
                if key != ANON {
                    state.live_session_ids[index] = Some(key.clone());
                }
            } else {
                unrecorded = true;
            }
        }
        let live = state.live_session_ids.clone();
        if let Some(bound) = state.bound.get_mut(&key) {
            let index = bound.cursor;
            bound.cursor += 1;
            let entry = bound.entries.get(index).cloned();
            let len = bound.entries.len();
            (Vec::new(), index, len, unrecorded, live, entry)
        } else {
            (Vec::new(), 0, 0, unrecorded, live, None)
        }
    }

    /// Invoke one scripted model call. Binding and cursor advancement are synchronous,
    /// matching the TypeScript listener invocation point.
    pub fn stream(
        &self,
        options: GenerateOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError> {
        let (_unused, index, entry_count, unrecorded, live_ids, entry) = self.claim(&options);
        if unrecorded {
            return Err(LlmError::new(
                format!(
                    "llm-replay: a model call arrived from an unrecorded session (#{}); the scenario recorded only {} session(s) — re-record it",
                    self.state
                        .lock()
                        .expect("llm replay state poisoned")
                        .next_script
                        + 1,
                    self.scripts.len()
                ),
                "REPLAY",
            ));
        }
        let Some(entry) = entry else {
            return Err(LlmError::new(
                format!(
                    "llm-replay: script exhausted — session requested model call #{} but its script has only {entry_count}; re-record the scenario",
                    index + 1
                ),
                "REPLAY",
            ));
        };
        let entry = materialize_session_tokens(&entry, &live_ids)
            .and_then(|entry| resolve_scripted_entry(&entry, &options.messages))
            .map_err(replay_llm_error)?;
        if matches!(&entry, ReplayEntry::Throw { chunks, .. } if chunks.is_empty()) {
            if let ReplayEntry::Throw { message, code, .. } = entry {
                return Err(LlmError::new(message, code));
            }
        }
        let signal = options.signal.clone();
        let pace_ms = self.pace_ms;
        Ok(Box::pin(async_stream::stream! {
            match entry {
                ReplayEntry::Chunks { chunks } => {
                    for chunk in chunks {
                        if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
                            yield aborted_finish();
                            return;
                        }
                        if pace_ms > 0 && !pace_delay(pace_ms, signal.as_ref()).await {
                            yield aborted_finish();
                            return;
                        }
                        yield chunk;
                    }
                }
                ReplayEntry::Throw { chunks, message, code, .. } => {
                    for chunk in chunks {
                        if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
                            yield aborted_finish();
                            return;
                        }
                        if pace_ms > 0 && !pace_delay(pace_ms, signal.as_ref()).await {
                            yield aborted_finish();
                            return;
                        }
                        yield chunk;
                    }
                    yield error_finish(message, code);
                }
                ReplayEntry::Hang { ready_file } => {
                    yield StreamChunk::BlockStart { index: 0, block_type: "text".into() };
                    yield StreamChunk::TextDelta { index: 0, text: "partial".into() };
                    if let Some(path) = ready_file {
                        let _ = std::fs::write(path, "");
                    }
                    match signal {
                        Some(signal) => {
                            signal.cancelled().await;
                            yield aborted_finish();
                        }
                        None => std::future::pending::<()>().await,
                    }
                }
            }
        }))
    }

    fn consumption_problems(&self) -> Vec<String> {
        let state = self.state.lock().expect("llm replay state poisoned");
        let mut problems = Vec::new();
        if state.next_script < self.scripts.len() {
            problems.push(format!(
                "{} recorded script(s) never bound to a live session",
                self.scripts.len() - state.next_script
            ));
        }
        for (key, bound) in &state.bound {
            if bound.cursor < bound.entries.len() {
                let who = if key == ANON {
                    "the anonymous session".to_owned()
                } else {
                    format!("session {key}")
                };
                problems.push(format!(
                    "{who} consumed {}/{} recorded call(s)",
                    bound.cursor,
                    bound.entries.len()
                ));
            }
        }
        problems
    }
}

async fn pace_delay(pace_ms: u64, signal: Option<&CancellationToken>) -> bool {
    let sleep = dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(pace_ms));
    if let Some(signal) = signal {
        dsh_prelude::tokio::select! {
            _ = sleep => true,
            _ = signal.cancelled() => false,
        }
    } else {
        sleep.await;
        true
    }
}

/// Replay adapter that makes a configured provider catalog discoverable without provider I/O.
pub struct ReplayAdapter {
    providers: HashMap<String, ReplayProviderConfig>,
    routes: Vec<LlmConfigurableProvider>,
    replay: Arc<ReplayEngine>,
}

impl ReplayAdapter {
    pub fn new(providers: &[ReplayProviderConfig], replay: Arc<ReplayEngine>) -> Arc<Self> {
        let routes = providers
            .iter()
            .map(|provider| LlmConfigurableProvider {
                provider: provider.id.clone(),
                display_name: provider.name.clone().unwrap_or_else(|| provider.id.clone()),
                settings_ns: "llm-replay".into(),
                settings_path: vec!["providers".into(), provider.id.clone()],
                declared: Some(true),
                default_base_url: None,
                base_url_env: None,
                native_auth: None,
                error: None,
            })
            .collect();
        Arc::new(Self {
            providers: providers
                .iter()
                .map(|provider| (provider.id.clone(), provider.clone()))
                .collect(),
            routes,
            replay,
        })
    }

    fn configured_model<'a>(
        &'a self,
        provider: &str,
        model: &str,
    ) -> Option<&'a ReplayModelConfig> {
        self.providers
            .get(provider)?
            .models
            .as_ref()?
            .iter()
            .find(|candidate| candidate.id == model)
    }

    pub fn provider_retry_policy(
        &self,
        provider: &str,
    ) -> ReplayResult<Option<ResolvedRetryPolicy>> {
        let Some(configured) = self.providers.get(provider) else {
            return Ok(None);
        };
        configured
            .retry_policy
            .as_ref()
            .map(|policy| {
                resolve_retry_policy(Some(policy)).map_err(|error| {
                    ReplayError::new(format!(
                        "llm-replay: provider \"{provider}\" retryPolicy: {error}"
                    ))
                })
            })
            .transpose()
    }
}

#[async_trait]
impl LlmAdapter for ReplayAdapter {
    fn providers(&self) -> &[LlmConfigurableProvider] {
        &self.routes
    }

    fn provider_info(&self, provider: &str) -> Option<LlmProviderInfo> {
        let configured = self.providers.get(provider)?;
        Some(LlmProviderInfo {
            id: provider.to_owned(),
            name: configured
                .name
                .clone()
                .unwrap_or_else(|| provider.to_owned()),
        })
    }

    async fn discover_models(
        &self,
        request: &LlmModelDiscoveryRequest,
    ) -> Result<Option<Vec<LlmDiscoveredModel>>, LlmError> {
        let Some(provider) = request
            .provider
            .as_deref()
            .and_then(|provider| self.providers.get(provider))
        else {
            return Ok(None);
        };
        Ok(Some(
            provider
                .models
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|model| LlmDiscoveredModel {
                    name: Some(model.name.clone().unwrap_or_else(|| model.id.clone())),
                    id: model.id,
                    context_window: None,
                    max_tokens: None,
                    input_modalities: model.input_modalities,
                })
                .collect(),
        ))
    }

    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let configured = self.providers.get(provider);
        let configured_model = configured.and_then(|_| self.configured_model(provider, model));
        Ok(LlmResolvedModelInfo {
            provider: provider.to_owned(),
            id: model.to_owned(),
            name: configured_model
                .and_then(|model| model.name.clone())
                .unwrap_or_else(|| model.to_owned()),
            description: configured_model.and_then(|model| model.description.clone()),
            input_modalities: configured_model.and_then(|model| model.input_modalities.clone()),
            badge: configured_model.and_then(|model| model.badge.clone()),
            context: configured_model
                .and_then(|model| model.context_window)
                .map(|context_window| LlmModelContext { context_window }),
            default_max_tokens: configured_model.and_then(|model| model.default_max_tokens),
            reasoning: configured_model
                .and_then(|model| model.reasoning_efforts.clone())
                .map(|efforts| LlmModelReasoningInfo {
                    efforts: efforts
                        .into_iter()
                        .map(|id| LlmReasoningEffortInfo {
                            name: id.clone(),
                            id,
                            description: None,
                        })
                        .collect(),
                    default_effort: configured_model
                        .and_then(|model| model.default_reasoning_effort.clone()),
                }),
            system_prompt_update: configured_model
                .and_then(|model| model.system_prompt_update.clone()),
            tool_update: configured_model.and_then(|model| model.tool_update),
        })
    }

    async fn price_request_images(
        &self,
        options: &GenerateOptions,
        images: &[RequestImageAttachment],
    ) -> Result<Option<Vec<LlmImageRequestPrice>>, LlmError> {
        let Some(model) = self.configured_model(&options.provider, &options.model) else {
            return Ok(None);
        };
        let Some(visual_tokens) = model.image_request_tokens else {
            return Ok(None);
        };
        Ok(Some(
            images
                .iter()
                .map(|image| LlmImageRequestPrice {
                    visual_tokens,
                    text: request_image_handle_text(
                        &dsh_llm_llm::units::u085a::ImageAttachmentRef {
                            attachment_id: image.attachment_id.clone(),
                            width: image.width,
                            height: image.height,
                            bytes: image.bytes,
                            media_type: image.media_type.clone(),
                            name: None,
                        },
                        image.width,
                        image.height,
                        None,
                    ),
                })
                .collect(),
        ))
    }

    async fn stream(
        &self,
        options: GenerateOptions,
    ) -> Result<BoxStream<'static, StreamChunk>, LlmError> {
        self.replay.stream(options)
    }
}

/// Removal plus the end-of-run consumption check.
pub struct ReplayHandle {
    registration: Option<AdapterRegistration>,
    engine: Arc<ReplayEngine>,
}

impl ReplayHandle {
    pub fn dispose(&mut self) {
        drop(self.registration.take());
    }

    pub fn assert_consumed(&self) -> ReplayResult<()> {
        let problems = self.engine.consumption_problems();
        if problems.is_empty() {
            return Ok(());
        }
        err(format!(
            "llm-replay: fixture not fully consumed — {}; the scenario drove fewer model calls than recorded",
            problems.join("; ")
        ))
    }

    pub fn engine(&self) -> Arc<ReplayEngine> {
        self.engine.clone()
    }
}

impl Drop for ReplayHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Install positional replay in the native adapter registry. When the catalog is empty,
/// the engine is still bound and returned so an integration owner can attach the missing
/// catch-all `llm/stream` waterfall seam without changing fixture semantics.
pub fn install_llm_replay(
    registry: &Arc<LlmAdapterRegistry>,
    config: ReplayConfig,
) -> ReplayResult<ReplayHandle> {
    let engine = ReplayEngine::new(&config)?;
    let providers = config.providers.clone().unwrap_or_default();
    let registration = if providers.is_empty() {
        None
    } else {
        let adapter = ReplayAdapter::new(&providers, engine.clone());
        Some(
            registry
                .register(adapter)
                .map_err(|error| ReplayError::new(error.failure.message))?,
        )
    };
    Ok(ReplayHandle {
        registration,
        engine,
    })
}

fn displayable_badge(badge: &LlmModelBadge) -> bool {
    match &badge.text {
        LocalizedText::Literal(text) => !text.trim().is_empty(),
        LocalizedText::Map(map) => {
            map.contains_key("en") && map.values().all(|text| !text.trim().is_empty())
        }
    }
}

/// Validate provider-catalog fields whose dynamic values arrive from config/YAML.
pub fn validate_configured_models(providers: Option<&[ReplayProviderConfig]>) -> ReplayResult<()> {
    for provider in providers.unwrap_or(&[]) {
        for model in provider.models.as_deref().unwrap_or(&[]) {
            if let Some(tokens) = model.image_request_tokens {
                if tokens == 0 {
                    return err(format!(
                        "llm-replay: provider \"{}\" model \"{}\" imageRequestTokens must be a positive safe integer",
                        provider.id, model.id
                    ));
                }
                if model
                    .input_modalities
                    .as_ref()
                    .is_none_or(|m| !m.contains(&ModelModality::Image))
                {
                    return err(format!(
                        "llm-replay: provider \"{}\" model \"{}\" imageRequestTokens requires inputModalities to include \"image\"",
                        provider.id, model.id
                    ));
                }
            }
            if model
                .system_prompt_update
                .as_deref()
                .is_some_and(|value| value != "in-history")
            {
                return err(format!(
                    "llm-replay: provider \"{}\" model \"{}\" systemPromptUpdate must be \"in-history\" when present",
                    provider.id, model.id
                ));
            }
            if let Some(badge) = &model.badge
                && !displayable_badge(badge)
            {
                return err(format!(
                    "llm-replay: provider \"{}\" model \"{}\" badge needs non-blank text or translations with an \"en\" entry, and a neutral, info, success, or warning tone",
                    provider.id, model.id
                ));
            }
        }
    }
    Ok(())
}

/// Plugin entry. The Rust Cordis service boundary expects the shared LLM adapter registry
/// under the `llm` service key; missing service composition is loud rather than silently skipped.
pub fn apply(ctx: &Context, config: Config) -> ReplayResult<()> {
    let file = config
        .file
        .clone()
        .or_else(|| std::env::var("DSH_SNAPSHOT_FILE").ok());
    let Some(file) = file.filter(|file| !file.is_empty()) else {
        return err("llm-replay: a fixture path is required (Config.file or $DSH_SNAPSHOT_FILE)");
    };
    validate_configured_models(config.providers.as_deref())?;
    let override_file = config
        .override_file
        .clone()
        .or_else(|| std::env::var("DSH_SNAPSHOT_OVERRIDE").ok())
        .filter(|path| !path.is_empty());
    let child_files = config.child_files.clone().unwrap_or_else(|| {
        std::env::var("DSH_SNAPSHOT_CHILD_FILES")
            .ok()
            .map_or_else(Vec::new, |value| {
                if value.is_empty() {
                    Vec::new()
                } else {
                    std::env::split_paths(&value)
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect()
                }
            })
    });
    let registry = ctx.get::<LlmAdapterRegistry>("llm").ok_or_else(|| {
        ReplayError::new("llm-replay: the llm service registry is unavailable in this Rust context")
    })?;
    let mut handle = install_llm_replay(
        &registry,
        ReplayConfig {
            file,
            override_file,
            child_files: if child_files.is_empty() {
                None
            } else {
                Some(child_files)
            },
            providers: config.providers.clone(),
            pace_ms: config.pace_ms,
        },
    )?;
    ctx.effect(move || async move {
        handle.dispose();
    })
    .map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: cannot install disposal effect: {error}"
        ))
    })?;
    let _ = Value::Null;
    let _plugin_name = NAME;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    fn options(session_id: Option<&str>) -> GenerateOptions {
        GenerateOptions {
            provider: "mock".into(),
            model: "mock".into(),
            reasoning_effort: None,
            messages: vec![],
            system: None,
            tools: None,
            tool_history: None,
            temperature: None,
            max_tokens: None,
            stop: None,
            signal: None,
            session_id: session_id.map(str::to_owned),
            purpose: None,
        }
    }

    fn override_config(body: &str) -> (std::path::PathBuf, ReplayConfig) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = format!(
            "dsh-u083b-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let override_file = dir.join("replay.override.json");
        std::fs::write(&override_file, body).unwrap();
        let config = ReplayConfig {
            file: dir.join("absent.jsonl").to_string_lossy().into_owned(),
            override_file: Some(override_file.to_string_lossy().into_owned()),
            child_files: None,
            providers: None,
            pace_ms: None,
        };
        (dir, config)
    }

    #[dsh_prelude::tokio::test]
    async fn same_session_consumes_entries_positionally() {
        let (dir, config) = override_config(
            r#"[
            {"kind":"chunks","chunks":[{"type":"text-delta","index":0,"text":"one"},{"type":"finish","reason":{"kind":"stop"}}]},
            {"kind":"chunks","chunks":[{"type":"text-delta","index":0,"text":"two"},{"type":"finish","reason":{"kind":"stop"}}]}
        ]"#,
        );
        let engine = ReplayEngine::new(&config).unwrap();
        let first: Vec<_> = engine
            .stream(options(Some("live")))
            .unwrap()
            .collect()
            .await;
        let second: Vec<_> = engine
            .stream(options(Some("live")))
            .unwrap()
            .collect()
            .await;
        assert_eq!(
            first[0],
            StreamChunk::TextDelta {
                index: 0,
                text: "one".into()
            }
        );
        assert_eq!(
            second[0],
            StreamChunk::TextDelta {
                index: 0,
                text: "two".into()
            }
        );
        assert!(engine.consumption_problems().is_empty());
        let error = match engine.stream(options(Some("live"))) {
            Err(error) => error,
            Ok(_) => panic!("exhausted call must fail"),
        };
        assert!(error.failure.message.contains("script exhausted"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[dsh_prelude::tokio::test]
    async fn new_live_session_binds_next_script_and_unrecorded_session_is_loud() {
        let (dir, config) = override_config(
            r#"[{"kind":"chunks","chunks":[{"type":"finish","reason":{"kind":"stop"}}]}]"#,
        );
        let engine = ReplayEngine::new(&config).unwrap();
        let _: Vec<_> = engine
            .stream(options(Some("recorded-position")))
            .unwrap()
            .collect()
            .await;
        let error = match engine.stream(options(Some("unrecorded"))) {
            Err(error) => error,
            Ok(_) => panic!("unrecorded session must fail"),
        };
        assert!(error.failure.message.contains("unrecorded session"));
        assert!(engine.consumption_problems().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[dsh_prelude::tokio::test]
    async fn throw_replays_prefix_then_error_finish() {
        let (dir, config) = override_config(
            r#"[{"kind":"throw","chunks":[{"type":"text-delta","index":0,"text":"partial"}],"message":"closed","code":"STREAM_CLOSED"}]"#,
        );
        let engine = ReplayEngine::new(&config).unwrap();
        let chunks: Vec<_> = engine.stream(options(None)).unwrap().collect().await;
        assert_eq!(chunks.len(), 2);
        assert!(
            matches!(chunks.last(), Some(StreamChunk::Finish { reason: FinishReason::Error { failure }, .. }) if failure.code == "STREAM_CLOSED")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
