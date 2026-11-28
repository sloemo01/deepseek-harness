//! Surface retention selection and the shared log-recorded compaction transaction.

use std::{future::Future, pin::Pin, sync::Arc};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use uuid::Uuid;

use super::session::{
    CommandId, CompactionId, EpochHeader, Session, SessionEvent, SessionSeq, SurfaceOp,
    TokenMeasurement, TokenMeter, compact_checkpoint_source, create_user_message,
    tool_pairing_balanced_after, tool_pairing_balanced_before,
};
use super::summarizer::{
    CancellationToken, ContentBlock, HarnessError, Message, SummarizationInput, SummaryResult,
};

/// Expected failure classes for an explicit idle-session compaction request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ManualCompactionErrorCode {
    Busy,
    Cancelled,
    Changed,
    Summary,
    Commit,
    Persistence,
}

/// Expected manual-compaction failure suitable for a direct human-command result.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct ManualCompactionError {
    pub code: ManualCompactionErrorCode,
    pub message: String,
}

impl ManualCompactionError {
    pub fn new(code: ManualCompactionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Compaction transaction failure.  Expected manual classes stay machine-readable;
/// unexpected invariant and summarizer failures preserve their diagnostic text.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum CompactionError {
    #[error(transparent)]
    Manual(#[from] ManualCompactionError),
    #[error(transparent)]
    Harness(#[from] HarnessError),
    #[error("{0}")]
    Invariant(String),
}

impl CompactionError {
    pub fn invariant(message: impl Into<String>) -> Self {
        Self::Invariant(message.into())
    }
}

pub type CompactionResult<T> = Result<T, CompactionError>;

/// Successful durable compaction accounting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionTransactionResult {
    pub compaction_id: CompactionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<CommandId>,
    pub start_seq: SessionSeq,
    pub summary_seq: SessionSeq,
    pub end_seq: SessionSeq,
    pub summary: Vec<ContentBlock>,
    pub shadowed_range: ShadowedRange,
    pub shadowed_seqs: Vec<SessionSeq>,
    pub shadowed_token_count: u64,
}

/// Inclusive positional seq bounds recorded in the durable summary event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowedRange {
    pub start: SessionSeq,
    pub end: SessionSeq,
}

/// Summarizer customization hook. Implementations must preserve cancellation and
/// return the exact provider/model envelope they used.
#[async_trait]
pub trait CompactionSummarizer: Send + Sync {
    async fn summarize(
        &self,
        input: SummarizationInput,
        session: Session,
        signal: Option<CancellationToken>,
    ) -> Result<SummaryResult, HarnessError>;
}

/// Recovery listener seam for `compaction/summary-error`.  Return true only after
/// synchronously recording a durable change to the selected input.
pub trait SummaryRecovery: Send + Sync {
    fn recover(
        &self,
        error: &HarnessError,
        session: &Session,
        source_event_seqs: &[SessionSeq],
        signal: Option<&CancellationToken>,
    ) -> bool;
}

struct NoRecovery;

impl SummaryRecovery for NoRecovery {
    fn recover(
        &self,
        _error: &HarnessError,
        _session: &Session,
        _source_event_seqs: &[SessionSeq],
        _signal: Option<&CancellationToken>,
    ) -> bool {
        false
    }
}

pub type FlushCallback = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<(), HarnessError>> + Send + 'static>>
        + Send
        + Sync,
>;

/// Dependencies bound once by the engine and reused by automatic/manual transactions.
pub struct RegionDependencies {
    pub meter: Arc<dyn TokenMeter>,
    pub summarizer: Arc<dyn CompactionSummarizer>,
    pub recovery: Arc<dyn SummaryRecovery>,
}

impl RegionDependencies {
    pub fn new(meter: Arc<dyn TokenMeter>, summarizer: Arc<dyn CompactionSummarizer>) -> Self {
        Self {
            meter,
            summarizer,
            recovery: Arc::new(NoRecovery),
        }
    }

    pub fn with_recovery(mut self, recovery: Arc<dyn SummaryRecovery>) -> Self {
        self.recovery = recovery;
        self
    }
}

/// One validated inclusive span of current surface positions.
#[derive(Clone, Debug)]
struct SurfaceSelection {
    start: SessionSeq,
    end: SessionSeq,
    start_idx: usize,
    end_idx: usize,
    shadowed_seqs: Vec<SessionSeq>,
}

/// A selection with its priced snapshot and the replay input built from it.
#[derive(Clone, Debug)]
struct PreparedCompaction {
    selection: SurfaceSelection,
    measurement: TokenMeasurement,
    selected_nodes: Vec<super::session::TokenNode>,
    shadowed_token_count: u64,
    shadowed_route_token_count: u64,
    input: SummarizationInput,
}

#[derive(Clone, Debug)]
struct SummarizedCompaction {
    prepared: PreparedCompaction,
    summary: SummaryResult,
    checkpoint_message: Message,
}

/// Bracket owner and stability behavior for one transaction.
pub struct CompactionTransactionOptions {
    /// `Some(true)` derives the numbered current-turn owner; `None` writes a
    /// standalone idle-session bracket.
    pub current_turn: bool,
    /// Surface relationship that must survive asynchronous summarization.
    pub stability: CompactionStability,
    /// Optional durability checkpoint after a successfully closed bracket.
    pub flush: Option<FlushCallback>,
    /// Manual command that initiated this transaction, when present.
    pub source_command_id: Option<CommandId>,
}

impl CompactionTransactionOptions {
    pub fn automatic() -> Self {
        Self {
            current_turn: true,
            stability: CompactionStability::WholeSurface,
            flush: None,
            source_command_id: None,
        }
    }

    pub fn manual(source_command_id: Option<CommandId>, flush: Option<FlushCallback>) -> Self {
        Self {
            current_turn: false,
            stability: CompactionStability::SelectedSpan,
            flush,
            source_command_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionStability {
    WholeSurface,
    SelectedSpan,
}

#[derive(Clone, Debug)]
struct CompactionEntryState {
    open_turn: Option<u64>,
    unmatched_compaction_start: Option<SessionEvent>,
    latest_end_seed_seq: Option<SessionSeq>,
}

/// Rejects a summary whose replacement boundaries are no longer the ones it was built from.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{0}")]
struct SurfaceChangedError(String);

/// The `system/message` holding surface node 0, or `None` when another
/// message-producing event starts the surface.
fn system_head(session: &Session, head_seq: SessionSeq) -> Option<SessionEvent> {
    let head = session.event_at(head_seq)?;
    (head.event_type == "system/message").then_some(head)
}

/// Resolve the next range starting at the first non-system surface node while
/// retaining a priced recent tail and never splitting an assistant tool-call/result pair.
pub fn select_compactable_range(
    session: &Session,
    measurement: &TokenMeasurement,
    retain_tokens: u64,
) -> CompactionResult<Option<ShadowedRange>> {
    let priced_nodes = &measurement.nodes;
    if priced_nodes.is_empty() {
        return Ok(None);
    }

    let surface_nodes = session.surface_nodes();
    if surface_nodes.len() != priced_nodes.len()
        || surface_nodes
            .iter()
            .zip(priced_nodes.iter())
            .any(|(surface, priced)| *surface != priced.seq)
    {
        return Err(CompactionError::invariant(
            "compaction: token-meter surface does not match the current session surface",
        ));
    }
    let first_idx = if surface_nodes
        .first()
        .and_then(|head| system_head(session, *head))
        .is_none()
    {
        0
    } else {
        1
    };

    let mut accumulated = 0_u64;
    let mut keep_from_idx = priced_nodes.len();
    for index in (0..priced_nodes.len()).rev() {
        accumulated += priced_nodes[index].tokens;
        keep_from_idx = index;
        if accumulated >= retain_tokens {
            break;
        }
    }
    if keep_from_idx <= first_idx {
        return Ok(None);
    }

    while keep_from_idx > first_idx {
        let balanced = tool_pairing_balanced_before(session, surface_nodes[keep_from_idx])
            .map_err(CompactionError::Invariant)?;
        if balanced {
            break;
        }
        keep_from_idx -= 1;
    }
    if keep_from_idx <= first_idx {
        return Ok(None);
    }

    Ok(Some(ShadowedRange {
        start: surface_nodes[first_idx],
        end: surface_nodes[keep_from_idx - 1],
    }))
}

/// Run the single compaction transaction over one selected positional span.
pub async fn compact_surface_region(
    dependencies: &RegionDependencies,
    session: &Session,
    start: SessionSeq,
    end: SessionSeq,
    options: CompactionTransactionOptions,
    signal: Option<CancellationToken>,
) -> CompactionResult<CompactionTransactionResult> {
    if !options.current_turn {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
    }
    let selection = validate_surface_region(session, start, end)?;
    let entry_state = inspect_compaction_entry_state(session);
    assert_compaction_inactive(
        entry_state.unmatched_compaction_start.as_ref(),
        entry_state.latest_end_seed_seq,
        "compaction",
    )?;

    let owner = if options.current_turn {
        Some(entry_state.open_turn.ok_or_else(|| {
            CompactionError::invariant(
                "compactRegion: no open turn — automatic compaction events must be enclosed in a turn",
            )
        })?)
    } else {
        if entry_state.open_turn.is_some() {
            return Err(ManualCompactionError::new(
                ManualCompactionErrorCode::Busy,
                "manual compaction: the session already has an open turn",
            )
            .into());
        }
        None
    };

    let compaction_id = Uuid::new_v4().to_string();
    let mut lifecycle = json!({
        "compactionId": compaction_id,
        "turn": owner,
    });
    if let Some(command) = &options.source_command_id {
        lifecycle["sourceCommandId"] = json!(command);
    }
    let start_event = session.append("compaction/start", lifecycle.clone(), None, Vec::new());
    let mut failure: Option<(CompactionError, &'static str)> = None;
    let mut flush_failure: Option<HarnessError> = None;
    let mut result: Option<CompactionTransactionResult> = None;
    let mut closed = false;
    let mut closing = false;
    let mut stage = "summary";

    let transaction = async {
        let mut prepared = prepare_compaction(dependencies, session, selection)?;
        let summarized = summarize_compaction(
            dependencies,
            &mut prepared,
            session,
            &compaction_id,
            options.source_command_id.as_deref(),
            options.stability,
            signal.clone(),
        )
        .await?;
        if !options.current_turn {
            if let Some(signal) = &signal {
                signal.throw_if_cancelled()?;
            }
        }
        assert_stable(
            dependencies,
            session,
            &summarized.prepared,
            options.stability,
        )?;
        stage = "commit";
        let pending = commit_compaction_body(session, &start_event, &summarized)?;
        closing = true;
        let end_event = session.append("compaction/end", lifecycle.clone(), None, Vec::new());
        closed = true;
        result = Some(complete_compaction(pending, &end_event));
        Ok::<(), CompactionError>(())
    }
    .await;

    if let Err(error) = transaction {
        failure = Some((error, if closing { "commit" } else { stage }));
        if !closing {
            let mut close_payload = lifecycle.clone();
            close_payload["error"] = json!(
                failure
                    .as_ref()
                    .map(|(error, _)| error.to_string())
                    .unwrap_or_else(|| "unknown compaction failure".into())
            );
            session.append("compaction/end", close_payload, None, Vec::new());
            closed = true;
        }
    }

    if closed {
        if let Some(flush) = &options.flush {
            if let Err(error) = flush().await {
                flush_failure = Some(error);
            }
        }
    }

    if !options.current_turn {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
    }
    if let Some((error, failure_stage)) = failure {
        if !options.current_turn {
            return throw_manual_failure(error, failure_stage);
        }
        return Err(error);
    }
    if let Some(error) = flush_failure {
        return Err(ManualCompactionError::new(
            ManualCompactionErrorCode::Persistence,
            format!("manual compaction durability checkpoint failed: {error}"),
        )
        .into());
    }
    result.ok_or_else(|| CompactionError::invariant("compaction committed without a result"))
}

/// Classify one closed manual attempt without weakening cancellation precedence.
fn throw_manual_failure<T>(error: CompactionError, stage: &str) -> CompactionResult<T> {
    if stage == "commit" {
        return Err(ManualCompactionError::new(
            ManualCompactionErrorCode::Commit,
            format!("manual compaction did not commit cleanly: {error}"),
        )
        .into());
    }
    if let CompactionError::Invariant(message) = &error {
        if message.contains("surface changed") || message.contains("selected span") {
            return Err(ManualCompactionError::new(
                ManualCompactionErrorCode::Changed,
                format!("the compacted history changed during manual compaction: {message}"),
            )
            .into());
        }
    }
    Err(ManualCompactionError::new(
        ManualCompactionErrorCode::Summary,
        format!("manual compaction could not produce a smaller summary: {error}"),
    )
    .into())
}

/// Reject a durable unmatched compaction marker unless a later constructor-seed
/// boundary proves that its owner belongs to an earlier session lifecycle.
fn assert_compaction_inactive(
    unmatched_compaction_start: Option<&SessionEvent>,
    latest_end_seed_seq: Option<SessionSeq>,
    stage: &str,
) -> CompactionResult<()> {
    if unmatched_compaction_start.is_none()
        || latest_end_seed_seq.is_some_and(|seed| {
            seed > unmatched_compaction_start
                .map(|event| event.seq)
                .unwrap_or(SessionSeq::MAX)
        })
    {
        return Ok(());
    }
    Err(ManualCompactionError::new(
        ManualCompactionErrorCode::Busy,
        format!(
            "{stage}: compaction already in progress; the session compaction lock is already active"
        ),
    )
    .into())
}

/// Recheck the durable compaction lock after an asynchronous policy decision.
pub fn assert_no_active_compaction(session: &Session, stage: &str) -> CompactionResult<()> {
    let entry_state = inspect_compaction_entry_state(session);
    assert_compaction_inactive(
        entry_state.unmatched_compaction_start.as_ref(),
        entry_state.latest_end_seed_seq,
        stage,
    )
}

/// Validate one requested surface-position span before asynchronous work begins.
fn validate_surface_region(
    session: &Session,
    start: SessionSeq,
    end: SessionSeq,
) -> CompactionResult<SurfaceSelection> {
    let nodes = session.surface_nodes();
    let start_idx = nodes
        .iter()
        .position(|node| *node == start)
        .ok_or_else(|| {
            CompactionError::invariant(format!(
                "compactRegion: start seq {start} not found in surface"
            ))
        })?;
    let end_idx = nodes.iter().position(|node| *node == end).ok_or_else(|| {
        CompactionError::invariant(format!("compactRegion: end seq {end} not found in surface"))
    })?;
    if start_idx > end_idx {
        return Err(CompactionError::invariant(format!(
            "compactRegion: start seq {start} (position {start_idx}) is after end seq {end} (position {end_idx}) on the surface"
        )));
    }
    if start_idx == 0
        && nodes
            .first()
            .and_then(|head| system_head(session, *head))
            .is_some()
    {
        return Err(CompactionError::invariant(
            "compactRegion: the selected range includes the protected initial system message",
        ));
    }
    if !tool_pairing_balanced_before(session, nodes[start_idx])
        .map_err(CompactionError::Invariant)?
    {
        return Err(CompactionError::invariant(format!(
            "compactRegion: start seq {start} is not a balanced boundary (would split a step's tool-call/result pair)"
        )));
    }
    if !tool_pairing_balanced_after(session, nodes[end_idx]).map_err(CompactionError::Invariant)? {
        return Err(CompactionError::invariant(format!(
            "compactRegion: end seq {end} is not a balanced boundary (would split a step, or the step is still open)"
        )));
    }

    Ok(SurfaceSelection {
        start,
        end,
        start_idx,
        end_idx,
        shadowed_seqs: nodes[start_idx..=end_idx].to_vec(),
    })
}

/// Snapshot pricing and replay input for a validated surface range.
fn prepare_compaction(
    dependencies: &RegionDependencies,
    session: &Session,
    selection: SurfaceSelection,
) -> CompactionResult<PreparedCompaction> {
    let measurement = dependencies
        .meter
        .measure(session, session.request_header().as_ref());
    let selected_nodes = measurement.nodes[selection.start_idx..=selection.end_idx].to_vec();
    if selected_nodes.len() != selection.shadowed_seqs.len()
        || selected_nodes
            .iter()
            .zip(selection.shadowed_seqs.iter())
            .any(|(node, seq)| node.seq != *seq)
    {
        return Err(surface_changed(
            "compaction: selected surface changed before summarization began",
        ));
    }
    let shadowed_token_count = selected_nodes
        .iter()
        .map(|node| node.heuristic_tokens)
        .sum();
    let shadowed_route_token_count = selected_nodes.iter().map(|node| node.tokens).sum();
    let input = build_summarization_input(session, &selection.shadowed_seqs);
    Ok(PreparedCompaction {
        selection,
        measurement,
        selected_nodes,
        shadowed_token_count,
        shadowed_route_token_count,
        input,
    })
}

fn surface_changed(message: impl Into<String>) -> CompactionError {
    CompactionError::Invariant(SurfaceChangedError(message.into()).to_string())
}

/// Run the summarizer and frame its replacement checkpoint.
async fn summarize_compaction(
    dependencies: &RegionDependencies,
    prepared: &mut PreparedCompaction,
    session: &Session,
    compaction_id: &str,
    source_command_id: Option<&str>,
    stability: CompactionStability,
    signal: Option<CancellationToken>,
) -> CompactionResult<SummarizedCompaction> {
    let summary_result = loop {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
        match dependencies
            .summarizer
            .summarize(prepared.input.clone(), session.clone(), signal.clone())
            .await
        {
            Ok(result) => break result,
            Err(error) => {
                if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
                    return Err(error.into());
                }
                assert_stable(dependencies, session, prepared, stability)?;
                if !dependencies.recovery.recover(
                    &error,
                    session,
                    &prepared.selection.shadowed_seqs,
                    signal.as_ref(),
                ) {
                    return Err(error.into());
                }
                let selection = validate_surface_region(
                    session,
                    prepared.selection.start,
                    prepared.selection.end,
                )?;
                *prepared = prepare_compaction(dependencies, session, selection)?;
            }
        }
    };
    let checkpoint_message = create_user_message(
        super::summarizer::frame_summary(&summary_result.summary),
        compact_checkpoint_source(compaction_id, source_command_id),
    );
    // The checkpoint is text-only, so its fixed-heuristic price IS its route price.
    let framed_summary_token_count = dependencies.meter.estimate_message(&checkpoint_message);
    if framed_summary_token_count >= prepared.shadowed_route_token_count {
        return Err(CompactionError::invariant(format!(
            "summary is not smaller than the shadowed content ({framed_summary_token_count} estimated framed tokens >= {})",
            prepared.shadowed_route_token_count
        )));
    }
    Ok(SummarizedCompaction {
        prepared: prepared.clone(),
        summary: summary_result,
        checkpoint_message,
    })
}

/// Reject a summary prepared against any earlier surface generation.
fn assert_stable(
    dependencies: &RegionDependencies,
    session: &Session,
    prepared: &PreparedCompaction,
    stability: CompactionStability,
) -> CompactionResult<()> {
    match stability {
        CompactionStability::WholeSurface => {
            let current = dependencies
                .meter
                .measure(session, session.request_header().as_ref());
            if current.nodes != prepared.measurement.nodes {
                return Err(surface_changed(
                    "compaction: session surface changed during summarization",
                ));
            }
        }
        CompactionStability::SelectedSpan => {
            let current = validate_surface_region(
                session,
                prepared.selection.start,
                prepared.selection.end,
            )
            .map_err(|error| {
                surface_changed(format!(
                    "compaction: the selected span is no longer a valid replacement target: {error}"
                ))
            })?;
            if current.shadowed_seqs != prepared.selection.shadowed_seqs {
                return Err(surface_changed(
                    "compaction: the selected span changed during summarization",
                ));
            }
            let measured = dependencies
                .meter
                .measure(session, session.request_header().as_ref())
                .nodes[current.start_idx..=current.end_idx]
                .to_vec();
            if measured != prepared.selected_nodes {
                return Err(surface_changed(
                    "compaction: the selected span was rewritten during summarization",
                ));
            }
        }
    }
    Ok(())
}

/// Append one completed summary record and replacement body without yielding.
fn commit_compaction_body(
    session: &Session,
    start_event: &SessionEvent,
    summarized: &SummarizedCompaction,
) -> CompactionResult<PendingCompactionResult> {
    let compaction_id = start_event
        .data
        .get("compactionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let source_command_id = start_event
        .data
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let summary = &summarized.summary;
    let mut summary_payload = json!({
        "compactionId": compaction_id,
        "summary": summary.summary,
        "shadowedRange": {
            "start": summarized.prepared.selection.start,
            "end": summarized.prepared.selection.end,
        },
        "shadowedSeqs": summarized.prepared.selection.shadowed_seqs,
        "shadowedTokenCount": summarized.prepared.shadowed_token_count,
        "provider": summary.provider,
        "model": summary.model,
    });
    if let Some(command) = &source_command_id {
        summary_payload["sourceCommandId"] = json!(command);
    }
    if let Some(raw) = &summary.raw_output {
        summary_payload["rawOutput"] = json!(raw);
    }
    if summary.llm_stream_call == Some(true) {
        summary_payload["llmStreamCall"] = json!(true);
    }
    if let Some(max_tokens) = summary.max_tokens {
        summary_payload["maxTokens"] = json!(max_tokens);
    }
    if let Some(usage) = summary.usage {
        summary_payload["usage"] = json!(usage);
    }
    let summary_event = session.append("compaction/summary", summary_payload, None, Vec::new());
    let mut source_event_seqs = vec![start_event.seq, summary_event.seq];
    source_event_seqs.extend(summarized.prepared.selection.shadowed_seqs.iter().copied());
    session.append(
        "user/message",
        serde_json::to_value(&summarized.checkpoint_message).map_err(|error| {
            CompactionError::invariant(format!("checkpoint message serialization failed: {error}"))
        })?,
        Some(SurfaceOp::replace(
            summarized.prepared.selection.start,
            summarized.prepared.selection.end,
        )),
        source_event_seqs,
    );
    Ok(PendingCompactionResult {
        compaction_id,
        source_command_id,
        start_seq: start_event.seq,
        summary_seq: summary_event.seq,
        summary: summary.summary.clone(),
        shadowed_range: ShadowedRange {
            start: summarized.prepared.selection.start,
            end: summarized.prepared.selection.end,
        },
        shadowed_seqs: summarized.prepared.selection.shadowed_seqs.clone(),
        shadowed_token_count: summarized.prepared.shadowed_token_count,
    })
}

struct PendingCompactionResult {
    compaction_id: CompactionId,
    source_command_id: Option<CommandId>,
    start_seq: SessionSeq,
    summary_seq: SessionSeq,
    summary: Vec<ContentBlock>,
    shadowed_range: ShadowedRange,
    shadowed_seqs: Vec<SessionSeq>,
    shadowed_token_count: u64,
}

/// Attach the successfully appended close event to a pending result.
fn complete_compaction(
    pending: PendingCompactionResult,
    end_event: &SessionEvent,
) -> CompactionTransactionResult {
    CompactionTransactionResult {
        compaction_id: pending.compaction_id,
        source_command_id: pending.source_command_id,
        start_seq: pending.start_seq,
        summary_seq: pending.summary_seq,
        end_seq: end_event.seq,
        summary: pending.summary,
        shadowed_range: pending.shadowed_range,
        shadowed_seqs: pending.shadowed_seqs,
        shadowed_token_count: pending.shadowed_token_count,
    }
}

/// Reconstruct the last routed request's cacheable prefix for the shadowed region:
/// the system prompt held by surface node 0, the header's tool schemas, then the
/// region's own derived messages in surface order.
fn build_summarization_input(
    session: &Session,
    shadowed_seqs: &[SessionSeq],
) -> SummarizationInput {
    let header: Option<EpochHeader> = session.request_header();
    let system = session
        .surface_nodes()
        .first()
        .and_then(|head| system_head(session, *head))
        .and_then(|head| session.derive_event_message(&head));
    let mut messages = Vec::new();
    if let Some(system) = system {
        messages.push(system);
    }
    for seq in shadowed_seqs {
        if let Some(event) = session.event_at(*seq) {
            if let Some(message) = session.derive_event_message(&event) {
                messages.push(message);
            }
        }
    }
    SummarizationInput {
        tools: header.and_then(|header| header.tools),
        messages,
    }
}

/// Inspect open-turn, unmatched-compaction, and latest seed-boundary state independently.
fn inspect_compaction_entry_state(session: &Session) -> CompactionEntryState {
    let mut open_turn = None;
    let mut open_turn_state_known = false;
    let mut unmatched_compaction_start = None;
    let mut compaction_entry_state_known = false;
    let mut latest_end_seed_seq = None;
    for event in session.events().into_iter().rev() {
        if latest_end_seed_seq.is_none() && event.event_type == "session/end-seed" {
            latest_end_seed_seq = Some(event.seq);
        }
        if !compaction_entry_state_known {
            if event.event_type == "compaction/start" {
                unmatched_compaction_start = Some(event.clone());
                compaction_entry_state_known = true;
            } else if event.event_type == "compaction/end" {
                compaction_entry_state_known = true;
            }
        }
        if !open_turn_state_known {
            if event.event_type == "turn/start" {
                open_turn = event.data.get("turn").and_then(Value::as_u64);
                open_turn_state_known = true;
            } else if event.event_type == "turn/end" {
                open_turn_state_known = true;
            }
        }
        if open_turn_state_known && compaction_entry_state_known && latest_end_seed_seq.is_some() {
            break;
        }
    }
    CompactionEntryState {
        open_turn,
        unmatched_compaction_start,
        latest_end_seed_seq,
    }
}

/// Fold of every `assistant/message` source. A request that ends without an
/// assistant message, such as one the provider rejects, leaves the state unchanged.
pub fn answered_route_apply(
    state: Option<super::types::RouteTarget>,
    event: &SessionEvent,
) -> Option<super::types::RouteTarget> {
    if event.event_type != "assistant/message" {
        return state;
    }
    let source = event
        .data
        .get("message")
        .and_then(|message| message.get("source"))?;
    let provider = source.get("provider").and_then(Value::as_str)?.to_owned();
    let model = source.get("model").and_then(Value::as_str)?.to_owned();
    let next = super::types::RouteTarget { provider, model };
    if state.as_ref() == Some(&next) {
        state
    } else {
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u032a::session::HeuristicTokenMeter;
    use crate::units::u032a::summarizer::ContentBlock;

    #[test]
    fn range_excludes_system_head_and_retains_tail() {
        let session = Session::new("s");
        session.append_message(
            "system/message",
            &Message::system(vec![ContentBlock::text("system")]),
        );
        session.append_message(
            "user/message",
            &Message::user(vec![ContentBlock::text("a".repeat(400))]),
        );
        session.append_message(
            "assistant/message",
            &Message::assistant(vec![ContentBlock::text("b".repeat(400))]),
        );
        session.append_message(
            "user/message",
            &Message::user(vec![ContentBlock::text("c".repeat(400))]),
        );
        let meter = HeuristicTokenMeter;
        let measurement = meter.measure(&session, None);
        let range = select_compactable_range(&session, &measurement, 100)
            .unwrap()
            .unwrap();
        assert_eq!(range.start, 1);
        assert!(range.end >= 1);
    }
}
