//! Resident client Session object: event window, lifecycle state, prompt echoes,
//! and observable snapshots.
//!
//! This is a behavior port of `client/sessions/session.ts`.  Rust explicitness
//! changes the shape in one way: consumers hold `Arc<Session>` because event
//! stream callbacks must weakly refer back to the owning generation without
//! creating a reference cycle.

use super::assistant_stream::{ClientAssistantStream, ClientAssistantStreamResult};
use super::events::{Listener, MutableSessionEventSource, SessionEventLikeEntry};
use super::projections::ProjectionValueStore;
use super::remote::{
    CancelToken, JournalListener, SessionEventStream, SessionPageOptions, SessionPrependOptions,
    SessionRemotes, StreamFailureListener, SubagentPromptRequest,
};
use super::wire::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

/// Minimum message count for ordinary history windows.
pub const PAGE_MESSAGES: usize = 50;
/// Minimum messages per page while a turn jump loops backwards.
pub const JUMP_PAGE_MESSAGES: usize = 200;

pub const HISTORY_PAGE_OPTIONS: SessionPageOptions = SessionPageOptions {
    max_messages: 500,
    turn_window: SessionTurnWindow {
        min_messages: PAGE_MESSAGES,
        min_turns: 2,
    },
};

pub const JUMP_PAGE_OPTIONS: SessionPageOptions = SessionPageOptions {
    max_messages: 500,
    turn_window: SessionTurnWindow {
        min_messages: JUMP_PAGE_MESSAGES,
        min_turns: 2,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenState {
    #[default]
    Cold,
    Loading,
    Open,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryLoadStatus {
    #[default]
    Idle,
    Loading,
    PendingConsumption,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingSubmissionPlacement {
    Transcript,
    Queued,
    Steering,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingSubmissionImage {
    pub preview_url: String,
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PendingSubmissionAttachment {
    Image(PendingSubmissionImage),
    File(FileAttachmentRef),
}

/// Attachment reference proved by durable admission, in prompt order.
#[derive(Clone, Debug, PartialEq)]
pub enum ObservedAttachmentRef {
    Image(ImageAttachmentRef),
    File(FileAttachmentRef),
    /// Attachments are open protocol data; preserve unrecognized-but-present
    /// references rather than dropping settlement evidence.
    Raw(Value),
}

/// One local prompt-submission echo.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingSubmission {
    pub request_id: SessionRequestId,
    pub placement: PendingSubmissionPlacement,
    pub time: i64,
    pub text: String,
    pub attachments: Vec<PendingSubmissionAttachment>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PendingSubmissionRetirement {
    Observed {
        attachments: Vec<ObservedAttachmentRef>,
    },
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PromptError {
    pub op: PromptOperation,
    pub error: RemoteFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptOperation {
    Send,
    Stop,
}

/// Immutable Session lifecycle and control snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSnapshot {
    pub session_id: SessionId,
    pub pending_submissions: Vec<PendingSubmission>,
    pub running: bool,
    pub subagent: Option<SubagentAddress>,
    pub removed: bool,
    pub open_state: OpenState,
    pub open_error: Option<RemoteFailure>,
    pub has_more: bool,
    pub history_was_partial: bool,
    pub loading_older: bool,
    pub history_load_status: HistoryLoadStatus,
    pub prompt_error: Option<PromptError>,
    pub blank: bool,
    pub last_agent_error: Option<String>,
    pub prompt_attempted: bool,
    pub awaiting_first_turn: bool,
}

pub type AcceptCallback = Arc<dyn Fn() + Send + Sync + 'static>;
pub type RetireCallback = Arc<dyn Fn(PendingSubmissionRetirement) + Send + Sync + 'static>;

#[derive(Clone)]
pub struct BeginSubmissionInput {
    pub mode: PromptMode,
    pub text: String,
    pub attachments: Vec<PendingSubmissionAttachment>,
    pub on_accept: Option<AcceptCallback>,
    pub on_retire: Option<RetireCallback>,
}

pub struct SubmissionHandle {
    pub request_id: SessionRequestId,
    abandon: Box<dyn FnOnce() + Send + 'static>,
}

impl SubmissionHandle {
    pub fn abandon(self) {
        (self.abandon)();
    }
}

struct SubmissionSettlement {
    placement: PendingSubmissionPlacement,
    receipt: Option<SubmissionReceipt>,
    admitted: Option<Vec<ObservedAttachmentRef>>,
    accepted: bool,
    on_accept: Option<AcceptCallback>,
    on_retire: Option<RetireCallback>,
    retiring: bool,
}

#[derive(Clone)]
struct SubmissionReceipt {
    target: String,
    seq: i64,
    index: Option<usize>,
    attachments: Vec<ObservedAttachmentRef>,
}

#[derive(Clone)]
struct OlderHistoryPage {
    entries: Vec<SessionEventLikeEntry>,
    has_more: bool,
}

#[derive(Clone)]
struct OlderHistoryRequest {
    generation: u64,
    before_seq: i64,
    page: Option<OlderHistoryPage>,
    invalidated: bool,
    recovering: bool,
    consuming: bool,
}

struct PendingHistory {
    before_seq: i64,
    has_more: bool,
    pages: Vec<Vec<SessionEventLikeEntry>>,
}

struct SessionState {
    base_seq: i64,
    has_more: bool,
    history_was_partial: bool,
    open_state: OpenState,
    open_error: Option<RemoteFailure>,
    open_generation: u64,
    history_load_status: HistoryLoadStatus,
    older_request: Option<OlderHistoryRequest>,
    jump_target_seq: Option<i64>,
    pending_history: Option<PendingHistory>,
    assistant_stream: ClientAssistantStream,
    running: bool,
    address: Option<SubagentAddress>,
    prompt_attempted: bool,
    first_prompt_pending_turn: bool,
    blank: bool,
    removed: bool,
    prompt_error: Option<PromptError>,
    last_agent_error: Option<String>,
    pending_submissions: Vec<PendingSubmission>,
    accepted_submissions: Vec<PendingSubmission>,
    submission_settlements: HashMap<SessionRequestId, SubmissionSettlement>,
    events: Option<Arc<dyn SessionEventStream>>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            base_seq: 0,
            has_more: false,
            history_was_partial: false,
            open_state: OpenState::Cold,
            open_error: None,
            open_generation: 0,
            history_load_status: HistoryLoadStatus::Idle,
            older_request: None,
            jump_target_seq: None,
            pending_history: None,
            assistant_stream: ClientAssistantStream::new(),
            running: false,
            address: None,
            prompt_attempted: false,
            first_prompt_pending_turn: false,
            blank: true,
            removed: false,
            prompt_error: None,
            last_agent_error: None,
            pending_submissions: Vec::new(),
            accepted_submissions: Vec::new(),
            submission_settlements: HashMap::new(),
            events: None,
        }
    }
}

pub type EngagedCallback = Arc<dyn Fn(SessionId) + Send + Sync + 'static>;

/// Manager-owned observers of a Session object's local state edges.
#[derive(Clone, Default)]
pub struct SessionOptions {
    pub address: Option<SubagentAddress>,
    pub on_engaged: Option<EngagedCallback>,
    pub projections: Option<ProjectionValueStore>,
}

/// Owns a session's event window, lifecycle state, and observable snapshot.
pub struct Session {
    pub session_id: SessionId,
    remote: SessionRemotes,
    options: SessionOptions,
    state: Arc<Mutex<SessionState>>,
    listeners: Arc<Mutex<Vec<Listener>>>,
    /// Per-session projection value store (manager-owned when constructed through SessionManager).
    pub projections: ProjectionValueStore,
    /// Contiguous history and live tail consumed by Conversation assembly.
    pub event_source: MutableSessionEventSource,
    open_lock: AsyncMutex<()>,
    older_lock: AsyncMutex<()>,
    jump_lock: AsyncMutex<()>,
    inbox_projection_unsubscribe: Mutex<Option<Box<dyn Fn() + Send + Sync + 'static>>>,
}

impl Session {
    /// Construct a resident Session.  The object is always shared because the
    /// Remote stream calls back into it while the caller retains the same generation.
    pub fn new(
        session_id: SessionId,
        remote: SessionRemotes,
        options: SessionOptions,
    ) -> Arc<Self> {
        let mut state = SessionState::default();
        state.address = options.address.clone();
        let session = Arc::new(Self {
            session_id,
            remote,
            projections: options.projections.clone().unwrap_or_default(),
            event_source: MutableSessionEventSource::new(),
            options,
            state: Arc::new(Mutex::new(state)),
            listeners: Arc::new(Mutex::new(Vec::new())),
            open_lock: AsyncMutex::new(()),
            older_lock: AsyncMutex::new(()),
            jump_lock: AsyncMutex::new(()),
            inbox_projection_unsubscribe: Mutex::new(None),
        });
        let weak = Arc::downgrade(&session);
        let unsubscribe = session.projections.subscribe_key(
            "inbox",
            Arc::new(move || {
                if let Some(session) = weak.upgrade() {
                    session.observe_submission_inbox();
                }
            }),
        );
        *session
            .inbox_projection_unsubscribe
            .lock()
            .expect("session listeners lock poisoned") = Some(unsubscribe);
        session
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.state.lock().expect("session state lock poisoned")
    }

    fn notify(&self) {
        let listeners = self
            .listeners
            .lock()
            .expect("session listeners lock poisoned")
            .clone();
        for listener in listeners {
            listener();
        }
    }

    fn mark_dirty(&self) {
        self.notify();
    }

    /// Subscribe to observable snapshot invalidation.
    pub fn subscribe(&self, listener: Listener) -> impl Fn() + Send + 'static {
        self.listeners
            .lock()
            .expect("session listeners lock poisoned")
            .push(listener.clone());
        let listeners = Arc::clone(&self.listeners);
        move || {
            listeners
                .lock()
                .expect("session listeners lock poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    /// Build the current immutable Session snapshot.
    pub fn snapshot(&self) -> SessionSnapshot {
        let state = self.lock();
        let identity = self.projections.values().get("subagent").cloned();
        let subagent = state.address.clone().map(|address| {
            if address.mode == SubagentMode::Unknown {
                if let Some(mode) = identity
                    .as_ref()
                    .and_then(|value| value.get("mode"))
                    .and_then(Value::as_str)
                    .and_then(|mode| match mode {
                        "one-shot" => Some(SubagentMode::OneShot),
                        "continuable" => Some(SubagentMode::Continuable),
                        "unknown" => Some(SubagentMode::Unknown),
                        "external" => Some(SubagentMode::External),
                        _ => None,
                    })
                {
                    SubagentAddress { mode, ..address }
                } else {
                    address
                }
            } else {
                address
            }
        });
        SessionSnapshot {
            session_id: self.session_id.clone(),
            pending_submissions: state.accepted_submissions.clone(),
            running: state.running,
            subagent,
            removed: state.removed,
            open_state: state.open_state,
            open_error: state.open_error.clone(),
            has_more: state.has_more,
            history_was_partial: state.history_was_partial,
            loading_older: state.history_load_status == HistoryLoadStatus::Loading,
            history_load_status: state.history_load_status,
            prompt_error: state.prompt_error.clone(),
            blank: state.blank,
            last_agent_error: state.last_agent_error.clone(),
            prompt_attempted: state.prompt_attempted,
            awaiting_first_turn: state.first_prompt_pending_turn && !state.blank,
        }
    }

    /// Register one local submission echo before serializing its prompt.
    pub fn begin_submission(self: &Arc<Self>, input: BeginSubmissionInput) -> SubmissionHandle {
        let request_id = SessionRequestId::new(Uuid::new_v4().to_string());
        let placement = {
            let state = self.lock();
            if state.running {
                if input.mode == PromptMode::Steer {
                    PendingSubmissionPlacement::Steering
                } else {
                    PendingSubmissionPlacement::Queued
                }
            } else {
                PendingSubmissionPlacement::Transcript
            }
        };
        let echo = PendingSubmission {
            request_id: request_id.clone(),
            placement,
            time: chrono::Utc::now().timestamp_millis(),
            text: input.text,
            attachments: input.attachments,
        };
        {
            let mut state = self.lock();
            state.pending_submissions.push(echo);
            state.submission_settlements.insert(
                request_id.clone(),
                SubmissionSettlement {
                    placement,
                    receipt: None,
                    admitted: None,
                    accepted: false,
                    on_accept: input.on_accept,
                    on_retire: input.on_retire,
                    retiring: false,
                },
            );
        }
        let session = Arc::clone(self);
        let abandon_id = request_id.clone();
        SubmissionHandle {
            request_id,
            abandon: Box::new(move || session.retire_failed_submission(&abandon_id)),
        }
    }

    /// Send a prompt into the session; failures land in `snapshot.prompt_error`.
    pub async fn prompt(
        self: &Arc<Self>,
        content: Vec<PromptContentPart>,
        mode: PromptMode,
        signal: Option<CancelToken>,
        request_id: Option<SessionRequestId>,
    ) -> RemoteResult<SessionPromptValue> {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
        let (first_prompt, address) = {
            let mut state = self.lock();
            state.prompt_error = None;
            state.last_agent_error = None;
            let first_prompt = state.blank && !state.first_prompt_pending_turn;
            if first_prompt {
                state.first_prompt_pending_turn = true;
            }
            (first_prompt, state.address.clone())
        };
        let request_id =
            request_id.unwrap_or_else(|| SessionRequestId::new(Uuid::new_v4().to_string()));
        let result = if address.is_none() {
            self.remote
                .session
                .prompt(
                    SessionPromptRequest {
                        request_id: request_id.clone(),
                        session_id: self.session_id.clone(),
                        mode,
                        content,
                        client_time_zone: Some(resolved_client_time_zone()),
                    },
                    signal,
                )
                .await
        } else if content
            .iter()
            .any(|part| matches!(part, PromptContentPart::File { .. }))
        {
            Err(RemoteFailure::new(
                "subagent/attachment-invalid",
                "subagent continuation does not accept files",
                serde_json::json!({ "reason": "SUBAGENT_FILE_UNSUPPORTED" }),
            ))
        } else {
            let address = address.expect("address checked");
            self.remote
                .subagents
                .prompt(
                    SubagentPromptRequest {
                        request_id: request_id.clone(),
                        child_session_id: address.child_session_id,
                        delivery: mode,
                        content,
                        client_time_zone: Some(resolved_client_time_zone()),
                    },
                    signal,
                )
                .await
                .map(|_| SessionPromptValue { accepted: true })
        };

        match result {
            Ok(value) => {
                self.accept_prompt(Some(&request_id));
                Ok(value)
            }
            Err(error) => {
                {
                    let mut state = self.lock();
                    if first_prompt {
                        state.first_prompt_pending_turn = false;
                    }
                    state.prompt_error = Some(PromptError {
                        op: PromptOperation::Send,
                        error: error.clone(),
                    });
                }
                self.retire_failed_submission(&request_id);
                self.mark_dirty();
                Err(error)
            }
        }
    }

    /// Apply Host acceptance of one prompt receipt or inbox row.
    fn accept_prompt(&self, request_id: Option<&SessionRequestId>) {
        let mut accept_callback = None;
        {
            let mut state = self.lock();
            if let Some(request_id) = request_id {
                if state
                    .submission_settlements
                    .get(request_id)
                    .is_some_and(|settlement| settlement.accepted)
                {
                    return;
                }
                if let Some(settlement) = state.submission_settlements.get_mut(request_id) {
                    settlement.accepted = true;
                    accept_callback = settlement.on_accept.clone();
                }
                refresh_accepted_submissions(&mut state);
            }
            state.prompt_attempted = true;
            state.blank = false;
        }
        self.mark_dirty();
        if let Some(on_engaged) = &self.options.on_engaged {
            on_engaged(self.session_id.clone());
        }
        if let Some(callback) = accept_callback {
            callback();
        }
    }

    /// Resolve one stored image into bytes using this Session's gateway permission scope.
    pub async fn read_attachment(
        &self,
        attachment: ImageAttachmentRef,
    ) -> RemoteResult<(ImageAttachmentRef, Vec<u8>)> {
        let value = self
            .remote
            .session
            .attachment(SessionAttachmentRequest {
                session_id: self.session_id.clone(),
                attachment,
            })
            .await?;
        let data = decode_base64(&value.data).map_err(|message| {
            RemoteFailure::new("gateway/internal", message, serde_json::json!({}))
        })?;
        Ok((value.attachment, data))
    }

    /// Apply one operation to a still-pending queue occurrence.
    pub async fn update_queue(
        &self,
        item_id: MessageId,
        action: QueueAction,
    ) -> RemoteResult<SessionUpdateQueueValue> {
        self.remote
            .session
            .update_queue(SessionUpdateQueueRequest {
                session_id: self.session_id.clone(),
                item_id,
                action,
            })
            .await
    }

    /// Stop the active turn while preserving pending inbox work.
    pub async fn cancel(&self) -> RemoteResult<SessionCancelValue> {
        let address = self.lock().address.clone();
        let result = if let Some(address) = address {
            self.remote
                .subagents
                .interrupt_by_user(address.child_session_id)
                .await
                .map(|_| AcceptedValue { accepted: true })
        } else {
            self.remote
                .session
                .cancel(SessionCancelRequest {
                    session_id: self.session_id.clone(),
                })
                .await
        };
        if let Err(error) = &result {
            self.lock().prompt_error = Some(PromptError {
                op: PromptOperation::Stop,
                error: error.clone(),
            });
            self.mark_dirty();
        }
        result
    }

    /// Rename and settle the title projection under higher-seq-wins.
    pub async fn rename(&self, title: impl Into<String>) -> RemoteResult<SessionRenameValue> {
        let value = self
            .remote
            .session
            .rename(SessionRenameRequest {
                session_id: self.session_id.clone(),
                title: title.into(),
            })
            .await?;
        self.projections
            .apply("title", Value::String(value.title.clone()), value.seq);
        Ok(value)
    }

    /// Execute one slash-command line against this session's agent.
    pub async fn command(&self, line: impl Into<String>) -> RemoteResult<bool> {
        self.remote
            .commands
            .execute(self.session_id.clone(), line.into(), Vec::new())
            .await
            .map(|value| value.is_some())
    }

    /// First open: pull the tail page and follow the live journal.
    pub async fn open(self: &Arc<Self>) -> RemoteResult<()> {
        if self.lock().open_state == OpenState::Open {
            return Ok(());
        }
        let _permit = self.open_lock.lock().await;
        if self.lock().open_state == OpenState::Open {
            return Ok(());
        }
        let generation = {
            let mut state = self.lock();
            state.open_state = OpenState::Loading;
            state.open_error = None;
            state.open_generation
        };
        self.mark_dirty();

        let weak_publish: Weak<Self> = Arc::downgrade(self);
        let publish: JournalListener = Arc::new(move |change| {
            if let Some(session) = weak_publish.upgrade() {
                session.accept_event_change(generation, change);
            }
        });
        let weak_failed: Weak<Self> = Arc::downgrade(self);
        let failed: StreamFailureListener = Arc::new(move |error| {
            if let Some(session) = weak_failed.upgrade() {
                session.fail_event_stream(generation, error);
            }
        });
        let stream = self
            .remote
            .event_streams
            .create(self.session_address(), publish, failed);
        self.lock().events = Some(stream.clone());
        match stream.open(HISTORY_PAGE_OPTIONS).await {
            Ok(()) => {
                let mut state = self.lock();
                if generation == state.open_generation
                    && state
                        .events
                        .as_ref()
                        .is_some_and(|candidate| Arc::ptr_eq(candidate, &stream))
                {
                    state.open_state = OpenState::Open;
                    drop(state);
                    self.mark_dirty();
                }
                Ok(())
            }
            Err(error) => {
                let mut state = self.lock();
                if generation == state.open_generation
                    && state
                        .events
                        .as_ref()
                        .is_some_and(|candidate| Arc::ptr_eq(candidate, &stream))
                {
                    state.events = None;
                    state.open_state = OpenState::Error;
                    state.open_error = Some(error.clone());
                }
                drop(state);
                self.mark_dirty();
                Err(error)
            }
        }
    }

    fn session_address(&self) -> SessionAddress {
        match &self.lock().address {
            Some(address) => address.wire_address(),
            None => SessionAddress::Session {
                session_id: self.session_id.clone(),
            },
        }
    }

    /// Extend history by the ordinary page budget.  At most one ordinary page
    /// is active; `deferConsumption` leaves a prepared page unpublished.
    pub async fn load_older(self: &Arc<Self>, defer_consumption: bool) {
        self.consume_older();
        let _permit = self.older_lock.lock().await;
        let (generation, before_seq, stream) = {
            let state = self.lock();
            if state.open_state != OpenState::Open
                || !state.has_more
                || state.history_load_status == HistoryLoadStatus::Loading
                || state.older_request.is_some()
            {
                return;
            }
            let Some(stream) = state.events.clone() else {
                return;
            };
            (state.open_generation, state.base_seq, stream)
        };
        {
            let mut state = self.lock();
            state.older_request = Some(OlderHistoryRequest {
                generation,
                before_seq,
                page: None,
                invalidated: false,
                recovering: false,
                consuming: false,
            });
            state.history_load_status = HistoryLoadStatus::Loading;
        }
        self.mark_dirty();
        let result = stream
            .prepend(SessionPrependOptions {
                before_seq,
                max_messages: HISTORY_PAGE_OPTIONS.max_messages,
                turn_window: HISTORY_PAGE_OPTIONS.turn_window.clone(),
            })
            .await;
        let mut should_consume = false;
        {
            let mut state = self.lock();
            if generation == state.open_generation {
                let page = state
                    .older_request
                    .as_ref()
                    .and_then(|request| request.page.clone());
                match (&result, page) {
                    (Ok(()), Some(page)) => {
                        let first_seq = page.entries.first().map(|entry| entry.seq() as i64);
                        let no_progress = match first_seq {
                            Some(seq) => seq >= before_seq,
                            None => page.has_more,
                        };
                        state.history_load_status = if no_progress {
                            HistoryLoadStatus::Error
                        } else {
                            HistoryLoadStatus::PendingConsumption
                        };
                        should_consume = state.history_load_status
                            == HistoryLoadStatus::PendingConsumption
                            && (!defer_consumption || page.entries.is_empty());
                    }
                    (Ok(()), None) | (Err(_), _) => {
                        state.history_load_status = HistoryLoadStatus::Error;
                        state.older_request = None;
                    }
                }
                if state
                    .older_request
                    .as_ref()
                    .is_some_and(|request| request.invalidated)
                {
                    state.older_request.as_mut().expect("checked").recovering = true;
                    state.history_load_status = HistoryLoadStatus::Loading;
                    stream.restart();
                }
            }
        }
        self.mark_dirty();
        if should_consume {
            self.consume_older();
        }
    }

    /// Publish a prepared older page synchronously when generation and cursor still match.
    pub fn consume_older(self: &Arc<Self>) -> bool {
        let page = {
            let mut state = self.lock();
            let valid = state.open_state == OpenState::Open
                && state.older_request.as_ref().is_some_and(|request| {
                    !request.consuming
                        && !request.invalidated
                        && request.generation == state.open_generation
                        && request.before_seq == state.base_seq
                        && state.history_load_status == HistoryLoadStatus::PendingConsumption
                        && request.page.is_some()
                });
            if !valid {
                let should_clear = state.older_request.is_some()
                    && state.history_load_status == HistoryLoadStatus::PendingConsumption;
                drop(state);
                if should_clear {
                    self.clear_older_history();
                }
                return false;
            }
            let request = state.older_request.as_mut().expect("validated");
            request.consuming = true;
            request.page.clone().expect("validated")
        };
        self.prepend_window(page.entries, page.has_more);
        {
            let mut state = self.lock();
            state.older_request = None;
            if state.history_load_status != HistoryLoadStatus::Error {
                state.history_load_status = HistoryLoadStatus::Idle;
            }
        }
        self.mark_dirty();
        true
    }

    fn clear_older_history(&self) {
        {
            let mut state = self.lock();
            state.older_request = None;
            state.history_load_status = if state.pending_history.is_none() {
                HistoryLoadStatus::Idle
            } else {
                HistoryLoadStatus::Loading
            };
        }
        self.mark_dirty();
    }

    /// Page history backwards until the window covers `seq` inclusive.
    pub async fn load_through(self: &Arc<Self>, seq: i64) {
        self.consume_older();
        let _permit = self.jump_lock.lock().await;
        let (generation, stream) = {
            let mut state = self.lock();
            if state.open_state != OpenState::Open
                || !state.has_more
                || state.base_seq <= seq
                || state.older_request.is_some()
            {
                return;
            }
            if let Some(target) = state.jump_target_seq {
                state.jump_target_seq = Some(target.min(seq));
                return;
            }
            let Some(stream) = state.events.clone() else {
                return;
            };
            state.pending_history = Some(PendingHistory {
                before_seq: state.base_seq,
                has_more: state.has_more,
                pages: Vec::new(),
            });
            state.jump_target_seq = Some(seq);
            state.history_load_status = HistoryLoadStatus::Loading;
            (state.open_generation, stream)
        };
        self.mark_dirty();
        loop {
            let (target, before) = {
                let state = self.lock();
                if generation != state.open_generation || state.pending_history.is_none() {
                    return;
                }
                let pending = state.pending_history.as_ref().expect("checked");
                let Some(target) = state.jump_target_seq else {
                    break;
                };
                if pending.before_seq <= target || !pending.has_more {
                    break;
                }
                (target, pending.before_seq)
            };
            let _ = target;
            let result = stream
                .prepend(SessionPrependOptions {
                    before_seq: before,
                    max_messages: JUMP_PAGE_OPTIONS.max_messages,
                    turn_window: JUMP_PAGE_OPTIONS.turn_window.clone(),
                })
                .await;
            let mut errored = result.is_err();
            {
                let mut state = self.lock();
                if generation != state.open_generation || state.pending_history.is_none() {
                    return;
                }
                let pending = state.pending_history.as_mut().expect("checked");
                if !errored && pending.before_seq >= before {
                    errored = pending.has_more;
                }
                if errored {
                    state.history_load_status = HistoryLoadStatus::Error;
                }
            }
            if errored {
                break;
            }
        }
        let publish = {
            let mut state = self.lock();
            if let Some(pending) = state.pending_history.take() {
                state.jump_target_seq = None;
                if state.history_load_status == HistoryLoadStatus::Loading {
                    state.history_load_status = HistoryLoadStatus::Idle;
                }
                let mut entries = Vec::new();
                for page in pending.pages.iter().rev() {
                    entries.extend(page.iter().cloned());
                }
                Some((entries, pending.has_more))
            } else {
                None
            }
        };
        if let Some((entries, has_more)) = publish {
            if !entries.is_empty() || !has_more {
                self.prepend_window(entries, has_more);
            }
        }
        self.mark_dirty();
    }

    /// Rebuild an opened history source after address replacement.
    pub async fn resync(self: &Arc<Self>) {
        if self.lock().open_state == OpenState::Cold {
            return;
        }
        let (generation, stream) = {
            let mut state = self.lock();
            state.open_generation += 1;
            let generation = state.open_generation;
            state.older_request = None;
            state.history_load_status = HistoryLoadStatus::Idle;
            let stream = state.events.take();
            state.open_state = OpenState::Cold;
            state.open_error = None;
            state.base_seq = 0;
            (generation, stream)
        };
        if let Some(stream) = stream {
            stream.dispose().await;
        }
        if self.lock().open_generation != generation {
            return;
        }
        self.mark_dirty();
        let _ = self.open().await;
    }

    /// Running-bit relay from the host stream.
    pub fn handle_running(&self, running: bool) {
        let changed = {
            let mut state = self.lock();
            let mut changed = false;
            if running && state.blank {
                state.blank = false;
                changed = true;
            }
            if running {
                state.first_prompt_pending_turn = false;
            }
            if state.running != running {
                state.running = running;
                changed = true;
            }
            changed
        };
        if changed {
            self.mark_dirty();
        }
    }

    /// Install or clear the catalog-discovered transport address.
    pub fn configure_subagent(self: &Arc<Self>, address: Option<SubagentAddress>) {
        let same = {
            let mut state = self.lock();
            let same = state.address == address;
            state.address = address;
            (same, state.open_state == OpenState::Cold).0
        };
        if !same && self.lock().open_state != OpenState::Cold {
            let session = Arc::clone(self);
            tokio::spawn(async move { session.resync().await });
        } else {
            self.mark_dirty();
        }
    }

    /// Apply the Manager's effective display blank, reconciled with metadata projection.
    pub fn handle_blank(&self, blank: bool) {
        let metadata_blank = self
            .projections
            .values()
            .get("sessionListMetadata")
            .and_then(|value| value.get("blank"))
            .and_then(Value::as_bool);
        let blank = blank && metadata_blank != Some(false);
        let changed = {
            let mut state = self.lock();
            if blank == state.blank || (blank && (state.prompt_attempted || state.running)) {
                false
            } else {
                state.blank = blank;
                true
            }
        };
        if changed {
            self.mark_dirty();
        }
    }

    /// `api-session/removed` relay: flag the snapshot while retaining the resident instance.
    pub fn handle_removed(&self) {
        self.lock().removed = true;
        self.mark_dirty();
    }

    /// `api-session/error` relay for live failures with no turn position.
    pub fn handle_agent_error(&self, message: impl Into<String>) {
        self.lock().last_agent_error = Some(message.into());
        self.mark_dirty();
    }

    /// Keep only the last page visible and buffer older entries in the event stream.
    pub fn buffer_older(self: &Arc<Self>) {
        self.consume_older();
        let snapshot = self.event_source.snapshot();
        let start = tail_page_start(&snapshot.entries, PAGE_MESSAGES, 2);
        if start == 0 || start >= snapshot.entries.len() {
            return;
        }
        let older = snapshot.entries[..start].to_vec();
        if older.iter().any(|entry| entry.as_event().is_none()) {
            return;
        }
        let first = snapshot.entries[start].clone();
        let Some(first_event) = first.as_event() else {
            return;
        };
        let stream = {
            let state = self.lock();
            if state.open_state != OpenState::Open
                || state.older_request.is_some()
                || state.pending_history.is_some()
            {
                return;
            }
            state.events.clone()
        };
        let Some(stream) = stream else { return };
        stream.buffer_older(older, first_event.seq, snapshot.has_more);
        {
            let mut state = self.lock();
            state.base_seq = first_event.seq;
            state.has_more = true;
            state.history_was_partial = true;
        }
        self.event_source
            .replace(snapshot.entries[start..].to_vec(), true);
        self.mark_dirty();
    }

    /// Close the event connection and drop the window while retaining pending echoes.
    pub async fn disconnect(self: &Arc<Self>) {
        let stream = {
            let mut state = self.lock();
            if state.open_state == OpenState::Cold {
                return;
            }
            state.open_generation += 1;
            state.older_request = None;
            state.history_load_status = HistoryLoadStatus::Idle;
            let stream = state.events.take();
            state.open_state = OpenState::Cold;
            state.open_error = None;
            state.base_seq = 0;
            state.has_more = false;
            stream
        };
        self.event_source.replace(Vec::new(), false);
        self.mark_dirty();
        if let Some(stream) = stream {
            stream.dispose().await;
        }
    }

    /// Stop the Session's live Remote source and retire unsettled echoes.
    pub async fn dispose(self: &Arc<Self>) {
        let settlements: Vec<SessionRequestId> =
            self.lock().submission_settlements.keys().cloned().collect();
        for request_id in settlements {
            let admitted = self
                .lock()
                .submission_settlements
                .get(&request_id)
                .and_then(|settlement| settlement.admitted.clone());
            if let Some(attachments) = admitted {
                self.schedule_observed_retirement(&request_id, attachments);
            } else {
                self.retire_failed_submission(&request_id);
            }
        }
        let stream = {
            let mut state = self.lock();
            state.open_generation += 1;
            state.older_request = None;
            state.history_load_status = HistoryLoadStatus::Idle;
            state.events.take()
        };
        if let Some(stream) = stream {
            stream.dispose().await;
        }
    }
}

impl Session {
    /// Apply one contiguous journal update already reconciled by the Remote stream.
    fn accept_event_change(
        self: &Arc<Self>,
        generation: u64,
        change: super::remote::SessionJournalChange,
    ) {
        if self.lock().open_generation != generation {
            return;
        }
        match change {
            super::remote::SessionJournalChange::Replace {
                entries,
                has_more,
                projections,
                assistant_stream,
            } => {
                self.install_window(entries, has_more, projections, assistant_stream);
            }
            super::remote::SessionJournalChange::Prepend { entries, has_more } => {
                let buffered = {
                    let mut state = self.lock();
                    if let Some(request) = state.older_request.as_mut() {
                        request.page = Some(OlderHistoryPage {
                            entries: entries.clone(),
                            has_more,
                        });
                        true
                    } else {
                        false
                    }
                };
                if !buffered {
                    self.prepend_window(entries, has_more);
                }
            }
            super::remote::SessionJournalChange::Append { entry } => {
                let result = self.lock().assistant_stream.accept_durable(entry);
                if let Some(result) = result {
                    self.publish_assistant_entry(result);
                }
            }
            super::remote::SessionJournalChange::AssistantStream { frame } => {
                let result = self.lock().assistant_stream.accept_frame(frame);
                if let Some(result) = result {
                    self.publish_assistant_entry(result);
                }
            }
        }
    }

    /// Replace the complete contiguous window and apply page-owned projection metadata.
    fn install_window(
        self: &Arc<Self>,
        entries: Vec<SessionEventLikeEntry>,
        has_more: bool,
        projections: Option<SessionProjectionBaseline>,
        assistant_stream: Option<SessionAssistantStreamBaseline>,
    ) {
        let visible = {
            let mut state = self.lock();
            let visible = state
                .assistant_stream
                .replace(&entries, assistant_stream.as_ref());
            if state.older_request.as_ref().is_some_and(|request| {
                state.history_load_status == HistoryLoadStatus::Loading && !request.recovering
            }) {
                if let Some(request) = state.older_request.as_mut() {
                    request.invalidated = true;
                    request.page = None;
                }
            } else {
                state.older_request = None;
                state.history_load_status = if state.pending_history.is_none() {
                    HistoryLoadStatus::Idle
                } else {
                    HistoryLoadStatus::Loading
                };
            }
            state.base_seq = entries.first().map(|entry| entry.seq() as i64).unwrap_or(0);
            state.has_more = has_more;
            state.history_was_partial |= has_more;
            if let Some(pending) = state.pending_history.as_mut() {
                pending.before_seq = entries.first().map(|entry| entry.seq() as i64).unwrap_or(0);
                pending.has_more = has_more;
                pending.pages.clear();
            }
            if visible
                .iter()
                .any(|entry| entry.event_type() == "turn/start")
            {
                state.first_prompt_pending_turn = false;
            }
            visible
        };
        if let Some(projections) = &projections {
            self.projections.seed(projections);
        }
        self.event_source.replace(visible.clone(), has_more);
        if let Some(projections) = &projections {
            let retire: Vec<(SessionRequestId, Vec<ObservedAttachmentRef>)> = self
                .lock()
                .submission_settlements
                .iter()
                .filter_map(|(request_id, settlement)| {
                    settlement.receipt.as_ref().and_then(|receipt| {
                        (receipt.seq <= projections.as_of_seq)
                            .then(|| (request_id.clone(), receipt.attachments.clone()))
                    })
                })
                .collect();
            for (request_id, attachments) in retire {
                self.schedule_observed_retirement(&request_id, attachments);
            }
        }
        for entry in &visible {
            if let Some(event) = entry.as_event() {
                self.observe_submission_event(event);
            }
        }
        if let Some(projections) = &projections {
            if let Some(inbox) = projections.values.get("inbox") {
                for target in ["next-turn", "next-step"] {
                    let messages = inbox
                        .get(target)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.observe_submission_insertions(target, &messages, 0, projections.as_of_seq);
                }
            }
        }
        self.mark_dirty();
    }

    fn publish_assistant_entry(self: &Arc<Self>, result: ClientAssistantStreamResult) {
        match result {
            ClientAssistantStreamResult::Rebaseline => {
                let stream = self.lock().events.clone();
                if let Some(stream) = stream {
                    stream.restart();
                }
            }
            ClientAssistantStreamResult::Settlement { attempt_id, entry } => {
                self.event_source
                    .settle_assistant(&attempt_id, Some(entry.clone()));
                self.observe_submission_event(&entry);
                self.mark_dirty();
            }
            ClientAssistantStreamResult::Abandonment { attempt_id } => {
                self.event_source.settle_assistant(&attempt_id, None);
                self.mark_dirty();
            }
            ClientAssistantStreamResult::Publish {
                entry,
                retire_attempt_id,
            } => {
                let changed = self.append_live(entry);
                let had_retirement = retire_attempt_id.is_some();
                if let Some(attempt_id) = retire_attempt_id {
                    self.event_source.settle_assistant(&attempt_id, None);
                }
                if changed || had_retirement {
                    self.mark_dirty();
                }
            }
            ClientAssistantStreamResult::Transient { entry } => {
                self.event_source.append(entry);
                self.mark_dirty();
            }
        }
    }

    /// Prepend one stream-validated history page.
    fn prepend_window(&self, entries: Vec<SessionEventLikeEntry>, has_more: bool) {
        let buffer = {
            let mut state = self.lock();
            if let Some(pending) = state.pending_history.as_mut() {
                if let Some(first) = entries.first() {
                    pending.before_seq = first.seq() as i64;
                }
                pending.has_more = has_more;
                pending.pages.push(entries.clone());
                true
            } else {
                if let Some(first) = entries.first() {
                    state.base_seq = first.seq() as i64;
                }
                state.has_more = has_more;
                state.history_was_partial |= has_more;
                false
            }
        };
        if !buffer {
            self.event_source.prepend(entries, has_more);
        }
    }

    /// Append one stream-validated live event.
    fn append_live(self: &Arc<Self>, entry: SessionWireEvent) -> bool {
        let awaiting_first_turn = self.lock().first_prompt_pending_turn;
        if entry.event_type == "turn/start" {
            self.lock().first_prompt_pending_turn = false;
        }
        self.event_source
            .append(SessionEventLikeEntry::Event(entry.clone()));
        self.observe_submission_event(&entry);
        awaiting_first_turn != self.lock().first_prompt_pending_turn
    }

    /// Observe durable acceptance and cancellation of submitted prompts.
    fn observe_submission_event(self: &Arc<Self>, event: &SessionWireEvent) {
        if self.lock().submission_settlements.is_empty() {
            return;
        }
        match event.event_type.as_str() {
            "agent/inbox/spliced" => {
                let Some(target) = event
                    .data
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    return;
                };
                let start = event.data.get("start").and_then(Value::as_u64).unwrap_or(0) as usize;
                let removed_count = event
                    .data
                    .get("removedCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let inserted = event
                    .data
                    .get("inserted")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let outcome = event.data.get("outcome").and_then(Value::as_str);
                let mut failed = Vec::new();
                {
                    let mut state = self.lock();
                    for (request_id, settlement) in state.submission_settlements.iter_mut() {
                        let Some(receipt) = settlement.receipt.clone() else {
                            continue;
                        };
                        if receipt.target != target
                            || receipt.index.is_none()
                            || receipt.seq >= event.seq
                        {
                            continue;
                        }
                        let index = receipt.index.expect("checked");
                        let removed = index >= start && index < start + removed_count;
                        if removed && outcome == Some("canceled") {
                            failed.push(request_id.clone());
                        } else {
                            settlement.receipt = Some(SubmissionReceipt {
                                target: receipt.target,
                                seq: event.seq,
                                index: if removed {
                                    None
                                } else if index < start {
                                    Some(index)
                                } else {
                                    Some(index + inserted.len().saturating_sub(removed_count))
                                },
                                attachments: receipt.attachments,
                            });
                        }
                    }
                }
                for request_id in failed {
                    self.retire_failed_submission(&request_id);
                }
                self.observe_submission_insertions(&target, &inserted, start, event.seq);
                for message in &inserted {
                    self.observe_submission_message(message, false, false);
                }
            }
            "request/context" | "turn/end" => {
                let failed: Vec<SessionRequestId> = self
                    .lock()
                    .submission_settlements
                    .iter()
                    .filter_map(|(request_id, settlement)| {
                        (settlement.admitted.is_none()
                            && settlement.receipt.as_ref().is_some_and(|receipt| {
                                receipt.index.is_none() && receipt.seq < event.seq
                            }))
                        .then(|| request_id.clone())
                    })
                    .collect();
                for request_id in failed {
                    self.retire_failed_submission(&request_id);
                }
            }
            "user/message" => self.observe_submission_message(&event.data, true, true),
            _ => {}
        }
    }

    fn observe_submission_insertions(
        self: &Arc<Self>,
        target: &str,
        messages: &[Value],
        start: usize,
        seq: i64,
    ) {
        let mut accepted = Vec::new();
        for (index, message) in messages.iter().enumerate() {
            let Some(request_id) = message_rpc_id(message) else {
                continue;
            };
            let attachments = attachment_refs_in(message.get("content").unwrap_or(&Value::Null));
            let should_accept = {
                let mut state = self.lock();
                let Some(settlement) = state.submission_settlements.get_mut(&request_id) else {
                    continue;
                };
                if settlement.retiring
                    || settlement
                        .receipt
                        .as_ref()
                        .is_some_and(|receipt| receipt.seq > seq)
                {
                    continue;
                }
                settlement.receipt = Some(SubmissionReceipt {
                    target: target.to_owned(),
                    seq,
                    index: Some(start + index),
                    attachments,
                });
                true
            };
            if should_accept {
                accepted.push(request_id);
            }
        }
        for request_id in accepted {
            self.accept_prompt(Some(&request_id));
        }
    }

    fn observe_submission_message(
        self: &Arc<Self>,
        message: &Value,
        admitted: bool,
        retire_queued: bool,
    ) {
        let Some(request_id) = message_rpc_id(message) else {
            return;
        };
        let attachments = attachment_refs_in(message.get("content").unwrap_or(&Value::Null));
        if !admitted {
            let should_retire = {
                let state = self.lock();
                state
                    .submission_settlements
                    .get(&request_id)
                    .is_some_and(|settlement| {
                        !settlement.retiring
                            && settlement.placement == PendingSubmissionPlacement::Queued
                            && retire_queued
                    })
            };
            if should_retire {
                self.schedule_observed_retirement(&request_id, attachments);
            }
            return;
        }
        {
            let mut state = self.lock();
            let Some(settlement) = state.submission_settlements.get_mut(&request_id) else {
                return;
            };
            if settlement.retiring {
                return;
            }
            settlement.admitted = Some(attachments);
        }
        self.retire_admitted_submission(&request_id);
    }

    /// Retire admitted Chat identities only after stale Inbox rows can no longer reappear.
    fn retire_admitted_submission(self: &Arc<Self>, request_id: &SessionRequestId) {
        let outcome = {
            let state = self.lock();
            let Some(settlement) = state.submission_settlements.get(request_id) else {
                return;
            };
            let Some(admitted) = settlement.admitted.clone() else {
                return;
            };
            let hold = settlement.receipt.as_ref().is_some_and(|receipt| {
                receipt.index.is_none()
                    && self.projections.seq_of("inbox").unwrap_or(-1) < receipt.seq
            });
            if hold { None } else { Some(admitted) }
        };
        if let Some(attachments) = outcome {
            self.schedule_observed_retirement(request_id, attachments);
        }
    }

    /// Inbox acceptance retires queued echoes; its watermark completes admitted Chat handoffs.
    fn observe_submission_inbox(self: &Arc<Self>) {
        if self.lock().submission_settlements.is_empty() {
            return;
        }
        let values = self.projections.values();
        let Some(inbox) = values.get("inbox") else {
            return;
        };
        let seq = self.projections.seq_of("inbox");
        for target in ["next-turn", "next-step"] {
            let messages = inbox
                .get(target)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(seq) = seq {
                self.observe_submission_insertions(target, &messages, 0, seq);
            }
            for message in &messages {
                self.observe_submission_message(message, false, true);
            }
        }
        let ids: Vec<SessionRequestId> =
            self.lock().submission_settlements.keys().cloned().collect();
        for request_id in ids {
            self.retire_admitted_submission(&request_id);
        }
    }

    /// Latch one observed settlement and remove the echo after the durable row
    /// has had one task turn to become renderable.
    fn schedule_observed_retirement(
        self: &Arc<Self>,
        request_id: &SessionRequestId,
        attachments: Vec<ObservedAttachmentRef>,
    ) {
        {
            let mut state = self.lock();
            let Some(settlement) = state.submission_settlements.get_mut(request_id) else {
                return;
            };
            if settlement.retiring {
                return;
            }
            settlement.retiring = true;
        }
        let session = Arc::clone(self);
        let request_id = request_id.clone();
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            session.finish_submission(
                &request_id,
                PendingSubmissionRetirement::Observed { attachments },
            );
        });
    }

    /// Remove one unsettled echo immediately (prompt rejection, abort, or disposal).
    fn retire_failed_submission(&self, request_id: &SessionRequestId) {
        let should_finish = {
            let mut state = self.lock();
            let Some(settlement) = state.submission_settlements.get_mut(request_id) else {
                return;
            };
            if settlement.retiring || settlement.admitted.is_some() {
                false
            } else {
                settlement.retiring = true;
                true
            }
        };
        if should_finish {
            self.finish_submission(request_id, PendingSubmissionRetirement::Failed);
        }
    }

    /// Single removal point: drop the echo, publish, then notify the owner.
    fn finish_submission(
        &self,
        request_id: &SessionRequestId,
        retirement: PendingSubmissionRetirement,
    ) {
        let callback = {
            let mut state = self.lock();
            let Some(settlement) = state.submission_settlements.remove(request_id) else {
                return;
            };
            state
                .pending_submissions
                .retain(|echo| &echo.request_id != request_id);
            if settlement.accepted {
                refresh_accepted_submissions(&mut state);
            }
            settlement.on_retire
        };
        self.mark_dirty();
        if let Some(callback) = callback {
            callback(retirement);
        }
    }

    /// Publish a terminal background failure only while this stream still owns the Session.
    fn fail_event_stream(&self, generation: u64, error: RemoteFailure) {
        let stream = {
            let mut state = self.lock();
            if generation != state.open_generation {
                return;
            }
            state.open_generation += 1;
            state.older_request = None;
            state.history_load_status = HistoryLoadStatus::Idle;
            let stream = state.events.take();
            state.open_state = OpenState::Error;
            state.open_error = Some(error);
            stream
        };
        if let Some(stream) = stream {
            tokio::spawn(async move { stream.dispose().await });
        }
        self.mark_dirty();
    }
}

fn refresh_accepted_submissions(state: &mut SessionState) {
    state.accepted_submissions = state
        .pending_submissions
        .iter()
        .filter(|echo| {
            state
                .submission_settlements
                .get(&echo.request_id)
                .is_some_and(|settlement| settlement.accepted)
        })
        .cloned()
        .collect();
}

fn message_rpc_id(message: &Value) -> Option<SessionRequestId> {
    let source = message.get("source")?;
    if source.get("kind").and_then(Value::as_str) != Some("user") {
        return None;
    }
    source
        .get("rpcId")
        .and_then(Value::as_str)
        .map(SessionRequestId::new)
}

/// Attachment references in one structurally-read content block list, in block order.
fn attachment_refs_in(content: &Value) -> Vec<ObservedAttachmentRef> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    let mut refs = Vec::new();
    for block in blocks {
        let Some(kind) = block.get("type").and_then(Value::as_str) else {
            continue;
        };
        if kind != "image" && kind != "file" {
            continue;
        }
        let Some(attachment) = block.get("attachment") else {
            continue;
        };
        if kind == "image" {
            if let Ok(image) = serde_json::from_value::<ImageAttachmentRef>(attachment.clone()) {
                refs.push(ObservedAttachmentRef::Image(image));
                continue;
            }
        } else if let Ok(file) = serde_json::from_value::<FileAttachmentRef>(attachment.clone()) {
            refs.push(ObservedAttachmentRef::File(file));
            continue;
        }
        refs.push(ObservedAttachmentRef::Raw(attachment.clone()));
    }
    refs
}

/// Find where the last page starts using the Host's message/turn minima.
fn tail_page_start(
    entries: &[SessionEventLikeEntry],
    min_messages: usize,
    min_turns: usize,
) -> usize {
    let mut messages = 0usize;
    let mut turns = 0usize;
    for index in (1..entries.len()).rev() {
        let event_type = entries[index].event_type();
        if event_type == "user/message" || event_type == "assistant/message" {
            messages += 1;
        }
        if event_type != "turn/start" {
            continue;
        }
        turns += 1;
        if messages >= min_messages && turns >= min_turns {
            return index;
        }
    }
    0
}

/// Resolve the current local IANA zone for an outbound prompt.
fn resolved_client_time_zone() -> String {
    std::env::var("TZ")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "UTC".to_owned())
}

fn decode_base64(value: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(value.as_bytes())
        .map_err(|error| format!("attachment data is not valid base64: {error}"))
}
