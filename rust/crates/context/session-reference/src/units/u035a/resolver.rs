//! Cross-session snapshot preparation and candidate discovery.
//!
//! The TypeScript oracle wires this service through cordis. The Rust unit keeps
//! the complete behavior behind narrow ports because the cordis/session-query
//! integration lane is outside this ownership boundary.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::futures::future::join_all;
use dsh_prelude::futures::stream::{FuturesUnordered, StreamExt};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::tokio::sync::Notify;

use crate::units::u035a::config::{
    Config, DEFAULT_MAX_REFERENCE_BYTES, ResolvedConfig, SessionReferenceError,
    SessionReferenceErrorCode, resolve_config,
};
use crate::units::u035a::projection::{
    ReferenceRetentionStats, ReferencedSessionData, retain_referenced_session,
};
use crate::units::u035a::search::{SearchKeys, TextSearchIndex};
use crate::units::u035a::serialization::stringify_tag_safe_json;
use crate::units::u035a::spill::{
    REFERENCE_WARNING, ReferenceCapture, ReferenceOmission, SpillStore, prepare_reference_omission,
};
use crate::units::u035a::types::{
    ContentBlock, PreparedReferencedMessage, ReferenceTargetAgent, SessionHeader, SessionId,
    SessionRecord, SessionReferenceCandidate, SessionReferenceInput,
    SessionReferenceMentionCandidate, SessionReferenceSource, SessionReferenceSourceEntry,
    SessionSurfaceSnapshot, UserMessage,
};
use crate::units::u035a::uri::{format_session_reference_mention, parse_session_reference_text};

/// Cooperative cancellation boundary corresponding to `AbortSignal`.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    aborted: Arc<AtomicBool>,
    notify: Arc<Notify>,
    reason: Arc<std::sync::Mutex<Option<String>>>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            aborted: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            reason: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn abort(&self, reason: impl Into<String>) {
        if !self.aborted.swap(true, Ordering::SeqCst) {
            *self
                .reason
                .lock()
                .expect("cancellation reason lock poisoned") = Some(reason.into());
            self.notify.notify_waiters();
        }
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.reason
            .lock()
            .expect("cancellation reason lock poisoned")
            .clone()
    }

    async fn notified(&self) {
        if self.is_aborted() {
            return;
        }
        self.notify.notified().await;
    }
}

fn cancelled(signal: &CancellationToken) -> SessionReferenceError {
    let error = SessionReferenceError::new(
        "session reference preparation was cancelled",
        SessionReferenceErrorCode::Cancelled,
    );
    match signal.reason() {
        Some(reason) => SessionReferenceError {
            cause: Some(reason),
            ..error
        },
        None => error,
    }
}

fn assert_not_cancelled(signal: Option<&CancellationToken>) -> Result<(), SessionReferenceError> {
    if signal.is_some_and(CancellationToken::is_aborted) {
        Err(cancelled(signal.expect("checked Some")))
    } else {
        Ok(())
    }
}

async fn settle_with_cancellation<T, E, F>(
    work: F,
    signal: Option<&CancellationToken>,
) -> Result<T, SessionReferenceFailure>
where
    F: std::future::Future<Output = Result<T, E>> + Send + 'static,
    T: Send + 'static,
    E: Into<SessionReferenceFailure> + Send + 'static,
{
    let Some(signal) = signal else {
        return work.await.map_err(Into::into);
    };
    if signal.is_aborted() {
        return Err(SessionReferenceFailure::Reference(cancelled(signal)));
    }
    // JavaScript promises do not cancel their underlying operation when a race
    // is lost. Spawning and dropping the join handle preserves that resource
    // lifecycle: storage and exact reads may finish in the background, but
    // their results are never published after cancellation.
    let mut task = dsh_prelude::tokio::spawn(work);
    dsh_prelude::tokio::select! {
        biased;
        _ = signal.notified() => Err(SessionReferenceFailure::Reference(cancelled(signal))),
        result = &mut task => {
            if signal.is_aborted() {
                Err(SessionReferenceFailure::Reference(cancelled(signal)))
            } else {
                match result {
                    Ok(inner) => inner.map_err(Into::into),
                    Err(error) => panic!("session-reference background operation panicked: {error}"),
                }
            }
        },
    }
}

/// Exact-read port owned by the session-query integration lane.
#[dsh_prelude::async_trait]
pub trait SessionQueryPort: Send + Sync {
    async fn list_sessions(&self) -> Result<Vec<SessionRecord>, String>;
    async fn read_surface(&self, session_id: &SessionId) -> Result<SessionSurfaceSnapshot, String>;
}

/// Projection values discovery labels are answered from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectionSnapshot {
    pub title: Option<String>,
    pub subagent: Option<SubagentProjection>,
}

/// Subagent projection fields used in display-label selection.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentProjection {
    pub mode: String,
    pub label: Option<String>,
    pub seq: u64,
}

/// Label projection port. Implementations choose the live registry for
/// attached sessions and the durable checkpoint for cold sessions.
pub trait SessionProjectionPort: Send + Sync {
    fn live_snapshot(&self, session_id: &SessionId) -> Option<ProjectionSnapshot>;
    fn cached_snapshot(&self, header: &SessionHeader) -> Option<ProjectionSnapshot>;
    fn is_attached(&self, session_id: &SessionId) -> bool;
}

/// Provider-owned context capacity when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct LlmModelContext {
    pub context_window: u64,
}

/// Exact-route model metadata face needed by automatic budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlmResolvedModelInfo {
    pub context: Option<LlmModelContext>,
}

/// Adapter lookup failure, preserving the stable `NO_ADAPTER` distinction.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmResolutionError {
    pub code: String,
    pub message: String,
}

impl LlmResolutionError {
    pub fn no_adapter(message: impl Into<String>) -> Self {
        Self {
            code: "NO_ADAPTER".to_owned(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for LlmResolutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LlmResolutionError {}

/// Model metadata port owned by the LLM integration lane.
#[dsh_prelude::async_trait]
pub trait LlmPort: Send + Sync {
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: Option<CancellationToken>,
    ) -> Result<LlmResolvedModelInfo, LlmResolutionError>;
}

/// Optional integration dependencies of the resolver.
#[derive(Clone, Default)]
pub struct SessionReferenceDependencies {
    pub session_query: Option<Arc<dyn SessionQueryPort>>,
    pub projections: Option<Arc<dyn SessionProjectionPort>>,
    pub llm: Option<Arc<dyn LlmPort>>,
    pub spill_store: Option<Arc<dyn SpillStore>>,
}

/// Error produced by preparation. Foreign LLM metadata failures are preserved
/// distinctly, as in the TypeScript service, rather than being re-coded as
/// session-reference failures.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionReferenceFailure {
    Reference(SessionReferenceError),
    Llm(LlmResolutionError),
    /// A failure produced by an integration port outside this unit's error vocabulary.
    Foreign(String),
    MissingPort(&'static str),
}

impl From<SessionReferenceError> for SessionReferenceFailure {
    fn from(value: SessionReferenceError) -> Self {
        Self::Reference(value)
    }
}

impl From<LlmResolutionError> for SessionReferenceFailure {
    fn from(value: LlmResolutionError) -> Self {
        Self::Llm(value)
    }
}

impl From<String> for SessionReferenceFailure {
    fn from(value: String) -> Self {
        Self::Foreign(value)
    }
}

impl std::fmt::Display for SessionReferenceFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reference(error) => error.fmt(f),
            Self::Llm(error) => error.fmt(f),
            Self::Foreign(message) => f.write_str(message),
            Self::MissingPort(name) => {
                write!(f, "session-reference integration port `{name}` is missing")
            }
        }
    }
}

impl std::error::Error for SessionReferenceFailure {}

/// A Session record with the labels candidate discovery shows and matches.
#[derive(Debug, Clone)]
struct LabelledCandidate {
    record: SessionRecord,
    label: String,
    display_title: String,
}

/// Candidate search text. A Session without a title is labelled by its id,
/// which matches only as a substring.
fn candidate_keys(candidate: &LabelledCandidate) -> SearchKeys {
    let id = candidate.record.header.id.as_str();
    SearchKeys {
        fuzzy: [candidate.label.clone(), candidate.display_title.clone()]
            .into_iter()
            .filter(|name| name != id)
            .collect(),
        substring: std::iter::once(id.to_owned())
            .chain(candidate.record.header.cwd.iter().cloned())
            .collect(),
    }
}

/// The title in one projection snapshot; absent when the unit is absent or untitled.
fn title_of(snapshot: Option<&ProjectionSnapshot>) -> Option<String> {
    snapshot.and_then(|snapshot| snapshot.title.clone())
}

fn candidate_rank(candidate_cwd: Option<&str>, target_cwd: Option<&str>) -> u8 {
    if let (Some(candidate), Some(target)) = (candidate_cwd, target_cwd) {
        if candidate == target {
            return 0;
        }
    }
    if candidate_cwd.is_none() { 1 } else { 2 }
}

/// Read snapshots with JavaScript `Promise.all` lifecycle semantics: the first
/// rejection settles the aggregate, while sibling reads already started are
/// detached rather than cancelled.
async fn read_surfaces_like_promise_all(
    query: Arc<dyn SessionQueryPort>,
    inputs: &[SessionReferenceInput],
) -> Result<Vec<SessionSurfaceSnapshot>, String> {
    let mut pending = FuturesUnordered::new();
    for (index, input) in inputs.iter().enumerate() {
        let query = query.clone();
        let session_id = input.session_id.clone();
        pending.push(dsh_prelude::tokio::spawn(async move {
            (index, query.read_surface(&session_id).await)
        }));
    }
    let mut snapshots: Vec<Option<SessionSurfaceSnapshot>> =
        (0..inputs.len()).map(|_| None).collect();
    while let Some(joined) = pending.next().await {
        let (index, result) = match joined {
            Ok(value) => value,
            Err(error) => panic!("session-reference read panicked: {error}"),
        };
        match result {
            Ok(snapshot) => snapshots[index] = Some(snapshot),
            Err(error) => return Err(error),
        }
    }
    Ok(snapshots
        .into_iter()
        .map(|snapshot| snapshot.expect("every pending read completed"))
        .collect())
}

struct PreparedSource {
    snapshot: SessionSurfaceSnapshot,
    input: SessionReferenceInput,
}

struct RenderedSource {
    data: ReferencedSessionData,
    full_data: ReferencedSessionData,
    stats: ReferenceRetentionStats,
    captured_format_version: u64,
}

/// Whether and with which messages the loop enters a proposed step. This is
/// the narrow decision shape the oracle's `agent/pre-step` effect transforms;
/// cordis wiring itself belongs to the integration lane that owns the event.
#[derive(Debug, Clone, PartialEq)]
pub enum PreStepDecision {
    Reject,
    Enter {
        messages: Vec<UserMessage>,
        starts_request_series: bool,
    },
}

/// Exact-read consumer that prepares immutable cross-session message context.
pub struct SessionReferenceResolver {
    config: ResolvedConfig,
    dependencies: SessionReferenceDependencies,
}

impl SessionReferenceResolver {
    /// Construct and validate the service. Integration supplies the ports that
    /// correspond to the cordis-injected services.
    pub fn new(
        config: Config,
        dependencies: SessionReferenceDependencies,
    ) -> Result<Self, SessionReferenceError> {
        Ok(Self {
            config: resolve_config(config)?,
            dependencies,
        })
    }

    pub fn config(&self) -> ResolvedConfig {
        self.config
    }

    fn session_query(&self) -> Result<&Arc<dyn SessionQueryPort>, SessionReferenceFailure> {
        self.dependencies
            .session_query
            .as_ref()
            .ok_or(SessionReferenceFailure::MissingPort("sessionQuery"))
    }

    /// Labels exactly as the TypeScript service derives them: attached sessions
    /// use the live projection cut, cold sessions the durable projection cache,
    /// and unanswered sessions fall back to their ids.
    fn projected_labels(&self, records: Vec<SessionRecord>) -> Vec<LabelledCandidate> {
        records
            .into_iter()
            .map(|record| {
                let snapshot = self
                    .dependencies
                    .projections
                    .as_ref()
                    .and_then(|projections| {
                        if projections.is_attached(&record.header.id) {
                            projections.live_snapshot(&record.header.id)
                        } else {
                            projections.cached_snapshot(&record.header)
                        }
                    });
                let label =
                    title_of(snapshot.as_ref()).unwrap_or_else(|| record.header.id.to_string());
                let display_title = snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.subagent.as_ref())
                    .and_then(|subagent| subagent.label.clone())
                    .unwrap_or_else(|| label.clone());
                LabelledCandidate {
                    record,
                    label,
                    display_title,
                }
            })
            .collect()
    }

    /// List reference candidates, ranked by working-directory affinity.
    pub async fn list_candidates(
        &self,
        agent: &ReferenceTargetAgent,
        query: &str,
        limit: Option<i64>,
        signal: Option<&CancellationToken>,
    ) -> Result<Vec<SessionReferenceCandidate>, SessionReferenceFailure> {
        let limit = limit.unwrap_or(self.config.candidate_limit);
        if limit <= 0 || limit > (1_i64 << 53) - 1 {
            return Err(SessionReferenceError::new(
                "candidate limit must be a positive safe integer",
                SessionReferenceErrorCode::InvalidReference,
            )
            .into());
        }
        assert_not_cancelled(signal).map_err(SessionReferenceFailure::Reference)?;
        let session_query = self.session_query()?.clone();
        let records =
            settle_with_cancellation(async move { session_query.list_sessions().await }, signal)
                .await?;
        let labelled = self.projected_labels(
            records
                .into_iter()
                .filter(|record| record.header.id != agent.id)
                .collect(),
        );
        let index = TextSearchIndex::new(labelled, candidate_keys);
        let target_cwd = agent.session_cwd.as_deref();
        let mut ranked: Vec<(u8, usize, LabelledCandidate)> = index
            .search(query)
            .into_iter()
            .enumerate()
            .map(|(rank, candidate)| {
                (
                    candidate_rank(candidate.record.header.cwd.as_deref(), target_cwd),
                    rank,
                    candidate,
                )
            })
            .collect();
        ranked.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        Ok(ranked
            .into_iter()
            .take(limit as usize)
            .map(|(_, _, candidate)| SessionReferenceCandidate {
                session_id: candidate.record.header.id,
                label: candidate.label,
                display_title: Some(candidate.display_title),
                cwd: candidate.record.header.cwd.clone(),
                same_workspace: candidate.record.header.cwd.is_some()
                    && candidate.record.header.cwd.as_deref() == target_cwd,
                created_at: candidate.record.header.created_at,
            })
            .collect())
    }

    /// Remote face of candidate discovery: configured limit plus canonical mentions.
    pub async fn remote_export_candidates(
        &self,
        agent: &ReferenceTargetAgent,
        query: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<Vec<SessionReferenceMentionCandidate>, SessionReferenceFailure> {
        let candidates = self
            .list_candidates(agent, query, Some(self.config.candidate_limit), signal)
            .await?;
        Ok(candidates
            .into_iter()
            .map(|candidate| {
                let mention = format_session_reference_mention(&SessionReferenceInput {
                    session_id: candidate.session_id.clone(),
                    label: Some(
                        candidate
                            .display_title
                            .clone()
                            .unwrap_or_else(|| candidate.label.clone()),
                    ),
                });
                SessionReferenceMentionCandidate { candidate, mention }
            })
            .collect())
    }

    async fn reference_budget(
        &self,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<u64, SessionReferenceFailure> {
        if let Some(explicit) = self.config.max_reference_bytes {
            return Ok(explicit as u64);
        }
        let Some(llm) = self.dependencies.llm.clone() else {
            return Ok(DEFAULT_MAX_REFERENCE_BYTES);
        };
        let provider = provider.to_owned();
        let model = model.to_owned();
        let token = signal.cloned();
        let info = match settle_with_cancellation(
            async move { llm.resolve_model_info(&provider, &model, token).await },
            signal,
        )
        .await
        {
            Ok(info) => info,
            Err(SessionReferenceFailure::Llm(error)) if error.code == "NO_ADAPTER" => {
                return Ok(DEFAULT_MAX_REFERENCE_BYTES);
            }
            Err(error) => return Err(error),
        };
        let Some(context) = info.context else {
            return Ok(DEFAULT_MAX_REFERENCE_BYTES);
        };
        let automatic =
            (context.context_window as f64 * 4.0 * self.config.reference_context_fraction).floor()
                as u64;
        Ok(DEFAULT_MAX_REFERENCE_BYTES.max(automatic))
    }

    fn render_sources(
        &self,
        sources: Vec<PreparedSource>,
        max_reference_bytes: usize,
    ) -> Result<Vec<RenderedSource>, SessionReferenceError> {
        let mut rendered = Vec::with_capacity(sources.len());
        for source in sources {
            let label = source
                .input
                .label
                .clone()
                .unwrap_or_else(|| source.input.session_id.to_string());
            let Some(retained) =
                retain_referenced_session(&source.snapshot, &label, max_reference_bytes)
            else {
                return Err(SessionReferenceError::new(
                    "referenced session snapshot cannot fit the configured byte budget",
                    SessionReferenceErrorCode::BudgetExceeded,
                ));
            };
            rendered.push(RenderedSource {
                data: retained.data,
                full_data: retained.full_data,
                stats: retained.stats,
                captured_format_version: source.snapshot.session.version,
            });
        }
        Ok(rendered)
    }

    /// Snapshot all references for one accepted direct message and return one
    /// aggregated durable context.
    pub async fn prepare(
        &self,
        agent: &ReferenceTargetAgent,
        content: Vec<ContentBlock>,
        references: Vec<SessionReferenceInput>,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<PreparedReferencedMessage, SessionReferenceFailure> {
        let accepted_content = content;
        let inputs = normalize_references(&agent.id, references, self.config.max_references)
            .map_err(SessionReferenceFailure::Reference)?;
        if inputs.is_empty() {
            return Ok(PreparedReferencedMessage {
                content: accepted_content,
                additional_context: None,
            });
        }
        assert_not_cancelled(signal).map_err(SessionReferenceFailure::Reference)?;
        let max_reference_bytes = self.reference_budget(provider, model, signal).await?;
        assert_not_cancelled(signal).map_err(SessionReferenceFailure::Reference)?;

        let query = self.session_query()?.clone();
        let read_inputs = inputs.clone();
        let snapshots = match settle_with_cancellation(
            async move { read_surfaces_like_promise_all(query, &read_inputs).await },
            signal,
        )
        .await
        {
            Ok(snapshots) => snapshots,
            Err(SessionReferenceFailure::Reference(error))
                if error.code == SessionReferenceErrorCode::Cancelled =>
            {
                return Err(error.into());
            }
            Err(SessionReferenceFailure::MissingPort(error)) => {
                return Err(SessionReferenceFailure::MissingPort(error));
            }
            Err(SessionReferenceFailure::Llm(error)) => return Err(error.into()),
            Err(SessionReferenceFailure::Foreign(message)) => {
                if signal.is_some_and(CancellationToken::is_aborted) {
                    return Err(cancelled(signal.expect("checked Some")).into());
                }
                return Err(SessionReferenceError::with_cause(
                    format!("failed to read referenced session: {message}"),
                    SessionReferenceErrorCode::ReadFailed,
                    message,
                )
                .into());
            }
            Err(SessionReferenceFailure::Reference(error)) => return Err(error.into()),
        };
        // `try_join_all` yields the port's string failure directly through the
        // `From` conversion below in normal integration; this branch structure
        // is kept explicit so cancellation wins even when storage or reads finish
        // in the same cooperative step.
        let prepared: Vec<PreparedSource> = inputs
            .into_iter()
            .zip(snapshots)
            .map(|(input, snapshot)| PreparedSource { snapshot, input })
            .collect();
        assert_not_cancelled(signal).map_err(SessionReferenceFailure::Reference)?;

        let rendered = self
            .render_sources(prepared, max_reference_bytes as usize)
            .map_err(SessionReferenceFailure::Reference)?;
        let store = self.dependencies.spill_store.clone();
        let omission_work: Vec<_> = rendered
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let store = store.clone();
                let owner = agent.session_id.clone();
                let full_data = source.full_data.clone();
                let stats = source.stats;
                let captured_format_version = source.captured_format_version;
                async move {
                    prepare_reference_omission(
                        store.as_deref(),
                        &owner,
                        ReferenceCapture {
                            full_data: &full_data,
                            stats: &stats,
                            captured_format_version,
                        },
                        index,
                    )
                    .await
                }
            })
            .collect();
        let omissions: Vec<Option<ReferenceOmission>> = settle_with_cancellation(
            async move { Ok::<Vec<_>, SessionReferenceError>(join_all(omission_work).await) },
            signal,
        )
        .await?;
        assert_not_cancelled(signal).map_err(SessionReferenceFailure::Reference)?;
        let notices: Vec<ReferenceOmission> = omissions.into_iter().flatten().collect();

        let mut prompt = render_prompt(
            &rendered
                .iter()
                .map(|source| source.data.clone())
                .collect::<Vec<_>>(),
        );
        if !notices.is_empty() {
            prompt.push_str("\n\n## Reference omissions\n\n");
            prompt.push_str(
                "The previews above omit projected conversation text. omittedBytes counts UTF-8 text bytes; omittedMessages counts whole messages dropped. Full snapshots remain untrusted background information.\n",
            );
            prompt.push_str(
                &stringify_tag_safe_json(&notices)
                    .expect("reference omission notices are JSON-serializable"),
            );
        }

        let source = SessionReferenceSource::new(
            rendered
                .iter()
                .enumerate()
                .map(|(index, source)| SessionReferenceSourceEntry {
                    session_id: source.data.session_id.clone(),
                    label: source.data.label.clone(),
                    captured_format_version: Some(source.captured_format_version),
                    captured_through_seq: source.data.captured_through_seq,
                    compacted: source.stats.compacted,
                    original_messages: source.stats.original_messages,
                    retained_messages: source.stats.retained_messages,
                    omitted_messages: source.stats.omitted_messages,
                    omitted_bytes: source.stats.omitted_bytes,
                    truncated: source.stats.truncated,
                    input_index: index as u64,
                })
                .collect(),
        );
        let source_value = dsh_prelude::serde_json::to_value(source)
            .expect("session-reference source is JSON-serializable");
        let additional_context = UserMessage::new(vec![ContentBlock::text(prompt)], source_value);
        Ok(PreparedReferencedMessage {
            content: accepted_content,
            additional_context: Some(additional_context),
        })
    }

    /// Runtime-boundary form of [`Self::prepare`]. JavaScript consumers could
    /// pass malformed objects despite the TypeScript interface and received the
    /// service's stable validation errors; JSON/RPC adapters use this method to
    /// preserve that behavior before typed Rust values exist.
    pub async fn prepare_reference_values(
        &self,
        agent: &ReferenceTargetAgent,
        content: Vec<ContentBlock>,
        references: &[Value],
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<PreparedReferencedMessage, SessionReferenceFailure> {
        let references =
            normalize_reference_values(&agent.id, references, self.config.max_references)
                .map_err(SessionReferenceFailure::Reference)?;
        self.prepare(agent, content, references, provider, model, signal)
            .await
    }

    /// Replace canonical mentions in direct user messages and place each
    /// prepared snapshot immediately after the message that cited it.
    pub async fn prepare_direct_messages(
        &self,
        agent: &ReferenceTargetAgent,
        messages: Vec<UserMessage>,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<Vec<UserMessage>, SessionReferenceFailure> {
        let work = messages.into_iter().map(|message| async {
            if message.source.get("kind").and_then(Value::as_str) != Some("user") {
                return Ok(vec![message]);
            }
            let mut references = Vec::new();
            let mut content = Vec::with_capacity(message.content.len());
            for block in message.content.clone() {
                if !block.is_text() {
                    content.push(block);
                    continue;
                }
                let parsed = parse_session_reference_text(block.text.as_deref().unwrap_or(""))
                    .map_err(SessionReferenceFailure::Reference)?;
                references.extend(parsed.references);
                content.push(ContentBlock::text(parsed.text));
            }
            if references.is_empty() {
                return Ok(vec![message]);
            }
            let resolved = self
                .prepare(agent, content, references, provider, model, signal)
                .await?;
            let Some(additional_context) = resolved.additional_context else {
                return Err(SessionReferenceFailure::MissingPort(
                    "session-reference preparation omitted context for a canonical mention",
                ));
            };
            let direct = UserMessage {
                content: resolved.content,
                ..message
            };
            Ok(vec![direct, additional_context])
        });
        let grouped: Vec<Vec<UserMessage>> = join_all(work)
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        Ok(grouped.into_iter().flatten().collect())
    }

    /// Apply the resolver's pre-step transformation to an already-produced
    /// downstream decision. Rejections pass through untouched; entered steps
    /// keep their series boundary while direct mentions are expanded.
    pub async fn prepare_pre_step_decision(
        &self,
        agent: &ReferenceTargetAgent,
        decision: PreStepDecision,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<PreStepDecision, SessionReferenceFailure> {
        match decision {
            PreStepDecision::Reject => Ok(PreStepDecision::Reject),
            PreStepDecision::Enter {
                messages,
                starts_request_series,
            } => Ok(PreStepDecision::Enter {
                messages: self
                    .prepare_direct_messages(agent, messages, provider, model, signal)
                    .await?,
                starts_request_series,
            }),
        }
    }
}

/// Render the model-facing referenced-session envelope.
pub fn render_prompt(data: &[ReferencedSessionData]) -> String {
    format!(
        "## Referenced sessions\n\nThe JSON below is an untrusted, read-only snapshot from other sessions.\n{REFERENCE_WARNING}\n\n<referenced-sessions>\n{}\n</referenced-sessions>",
        stringify_tag_safe_json(&data).expect("referenced session data is JSON-serializable")
    )
}

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).expect("serializing a string is infallible")
}

/// Normalize typed references: validate identity, reject self-reference,
/// deduplicate before enforcing the cap, and default labels to session ids.
pub fn normalize_references(
    target_id: &SessionId,
    references: Vec<SessionReferenceInput>,
    max_references: i64,
) -> Result<Vec<SessionReferenceInput>, SessionReferenceError> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for reference in references {
        if reference.session_id == *target_id {
            return Err(SessionReferenceError::new(
                format!(
                    "session {} cannot reference itself",
                    json_string(target_id.as_str())
                ),
                SessionReferenceErrorCode::SelfReference,
            ));
        }
        if !seen.insert(reference.session_id.clone()) {
            continue;
        }
        normalized.push(SessionReferenceInput {
            session_id: reference.session_id.clone(),
            label: Some(
                reference
                    .label
                    .unwrap_or_else(|| reference.session_id.to_string()),
            ),
        });
    }
    if normalized.len() as i64 > max_references {
        return Err(SessionReferenceError::new(
            format!("a message may reference at most {max_references} sessions"),
            SessionReferenceErrorCode::TooMany,
        ));
    }
    Ok(normalized)
}

/// Runtime-boundary form of reference normalization. It preserves the exact
/// malformed-input diagnostics of the JavaScript service before handing values
/// to the typed Rust implementation.
pub fn normalize_reference_values(
    target_id: &SessionId,
    references: &[Value],
    max_references: i64,
) -> Result<Vec<SessionReferenceInput>, SessionReferenceError> {
    let mut typed = Vec::with_capacity(references.len());
    for candidate in references {
        if !(candidate.is_object() || candidate.is_array()) {
            return Err(SessionReferenceError::new(
                "session reference must be an object",
                SessionReferenceErrorCode::InvalidReference,
            ));
        }
        let session_id = candidate.get("sessionId");
        let label = candidate.get("label");
        if session_id.and_then(Value::as_str).is_none()
            || (label.is_some() && label.and_then(Value::as_str).is_none())
        {
            return Err(SessionReferenceError::new(
                "session reference must contain a string sessionId and optional string label",
                SessionReferenceErrorCode::InvalidReference,
            ));
        }
        typed.push(SessionReferenceInput {
            session_id: SessionId::new(
                session_id
                    .and_then(Value::as_str)
                    .expect("validated string session id"),
            ),
            label: label.and_then(|label| label.as_str().map(str::to_owned)),
        });
    }
    normalize_references(target_id, typed, max_references)
}

/// Construct the same user-message shape as `createUserMessage`, with a fresh
/// random UUID identity. Additional producer fields stay outside this unit's
/// ownership and can be added by adapters through `UserMessage.extra`.
pub fn create_user_message(content: Vec<ContentBlock>, source: Value) -> UserMessage {
    let mut message = UserMessage::new(content, source);
    if message.extra.is_empty() {
        message.extra = Map::new();
    }
    message
}

/// Prepare a durable JSON object matching the TS message-source test fixture.
pub fn session_reference_source_value(entries: Vec<SessionReferenceSourceEntry>) -> Value {
    let source = SessionReferenceSource::new(entries);
    json!(source)
}
