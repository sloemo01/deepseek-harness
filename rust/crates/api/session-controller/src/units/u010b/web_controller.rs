//! Web opening aggregation over one observation and shared event/assistant streams.

use crate::units::u003::remote::CancelToken;
use crate::units::u003::wire::{
    RemoteFailure, SessionAddress, SessionAssistantStreamBaseline, SessionFollowFrame,
    SessionFollowRequest, SessionHistoryRecord, SessionId, SessionOrigin,
    SessionProjectionBaseline, SessionTurnWindow, SessionWireEvent, SessionWireHeader,
    SubagentMode,
};
use crate::units::u010b::assistant_streams::{
    AssistantStreamListener, SessionAssistantStreamsListener,
};
use async_trait::async_trait;
use futures::stream::BoxStream;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// Message budget applied when a history request omits `maxMessages`.
pub const DEFAULT_MAX_MESSAGES: usize = 50;

fn remote_error(
    code: &str,
    message: impl Into<String>,
    details: serde_json::Value,
) -> RemoteFailure {
    RemoteFailure::new(code, message, details)
}

fn bad_request(message: impl Into<String>) -> RemoteFailure {
    remote_error("gateway/bad-request", message, json!({}))
}

fn internal(message: impl Into<String>) -> RemoteFailure {
    remote_error("gateway/internal", message, json!({}))
}

/// Select the Session whose log an address names.
pub fn address_id(address: &SessionAddress) -> SessionId {
    match address {
        SessionAddress::Session { session_id } => session_id.clone(),
        SessionAddress::Subagent {
            child_session_id, ..
        } => child_session_id.clone(),
    }
}

/// Reject a missing Session using its address-specific error.
pub fn reject_not_found(address: &SessionAddress) -> RemoteFailure {
    match address {
        SessionAddress::Session { session_id } => remote_error(
            "session/not-found",
            format!("session \"{session_id}\" not found"),
            json!({"sessionId": session_id}),
        ),
        SessionAddress::Subagent {
            parent_session_id,
            child_session_id,
            ..
        } => remote_error(
            "subagent/not-found",
            "subagent is unavailable",
            json!({"parentSessionId": parent_session_id, "childSessionId": child_session_id}),
        ),
    }
}

/// Validated history page window with an explicit message budget.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedHistoryRequest {
    pub through_seq: Option<i64>,
    pub before_seq: Option<i64>,
    pub max_messages: usize,
    pub turn_window: Option<SessionTurnWindow>,
}

fn valid_nonnegative(value: i64) -> bool {
    (0..=9_007_199_254_740_991).contains(&value)
}

/// Validate and resolve the history page window.
pub fn resolve_history_request(
    request: &SessionFollowRequest,
) -> Result<ResolvedHistoryRequest, RemoteFailure> {
    resolve_history_window(
        request.turn_window.clone(),
        request.max_messages,
        None,
        None,
    )
}

/// Validate page-shaped window fields shared by follow and explicit page reads.
pub fn resolve_history_window(
    turn_window: Option<SessionTurnWindow>,
    max_messages: Option<usize>,
    through_seq: Option<i64>,
    before_seq: Option<i64>,
) -> Result<ResolvedHistoryRequest, RemoteFailure> {
    if through_seq.is_some_and(|value| value < -1) {
        return Err(bad_request(
            "throughSeq must be an integer greater than or equal to -1",
        ));
    }
    if before_seq.is_some_and(|value| !valid_nonnegative(value)) {
        return Err(bad_request("beforeSeq must be a non-negative safe integer"));
    }
    if max_messages.is_some_and(|value| value == 0) {
        return Err(bad_request("maxMessages must be a positive safe integer"));
    }
    let max_messages = max_messages.unwrap_or(DEFAULT_MAX_MESSAGES);
    if let Some(window) = &turn_window {
        if window.min_messages == 0 || window.min_messages > max_messages {
            return Err(bad_request(
                "turnWindow.minMessages must be a positive safe integer no greater than maxMessages",
            ));
        }
        if window.min_turns == 0 {
            return Err(bad_request(
                "turnWindow.minTurns must be a positive safe integer",
            ));
        }
    }
    Ok(ResolvedHistoryRequest {
        through_seq,
        before_seq,
        max_messages,
        turn_window,
    })
}

/// Whether an immutable cut came from an attached Session or a retained preparation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebObservationSource {
    Live,
    Prepared,
}

/// One exact immutable Session cut retained for the caller's read lifetime.
pub struct WebSessionObservation {
    pub source: WebObservationSource,
    pub header: SessionWireHeader,
    pub inherited_event_count: i64,
    pub persisted_event_count: Option<i64>,
    pub events: Vec<SessionWireEvent>,
    pub cursor: i64,
    pub projections: Option<SessionProjectionBaseline>,
    leases: Arc<AtomicUsize>,
}

impl WebSessionObservation {
    pub fn new(
        source: WebObservationSource,
        header: SessionWireHeader,
        inherited_event_count: i64,
        persisted_event_count: Option<i64>,
        events: Vec<SessionWireEvent>,
        cursor: i64,
        projections: Option<SessionProjectionBaseline>,
    ) -> Self {
        Self {
            source,
            header,
            inherited_event_count,
            persisted_event_count,
            events,
            cursor,
            projections,
            leases: Arc::new(AtomicUsize::new(1)),
        }
    }

    /// Retain the same immutable cut for another Host owner.
    pub fn retain(&self) -> Self {
        self.clone()
    }

    pub fn lease_count(&self) -> usize {
        self.leases.load(Ordering::SeqCst)
    }
}

impl Clone for WebSessionObservation {
    fn clone(&self) -> Self {
        self.leases.fetch_add(1, Ordering::SeqCst);
        Self {
            source: self.source,
            header: self.header.clone(),
            inherited_event_count: self.inherited_event_count,
            persisted_event_count: self.persisted_event_count,
            events: self.events.clone(),
            cursor: self.cursor,
            projections: self.projections.clone(),
            leases: Arc::clone(&self.leases),
        }
    }
}

impl Drop for WebSessionObservation {
    fn drop(&mut self) {
        self.leases.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Raw history notification buffered before an opening cut is known.
#[derive(Clone, Debug)]
pub enum WebEventNotification {
    Event {
        event: SessionWireEvent,
    },
    /// Existing Session-created history adaptation. `events` is the exact contiguous
    /// snapshot range the integration observed; `first_live_seq` and `end` are offsets.
    Created {
        first_live_seq: i64,
        end: i64,
        events: Vec<SessionWireEvent>,
    },
}

pub type WebEventReceiver = mpsc::UnboundedReceiver<WebEventNotification>;

/// Passive reading and listener construction seam supplied by the host integration.
#[async_trait]
pub trait WebHistoryController: Send + Sync {
    async fn using_observation(
        &self,
        session_id: &SessionId,
        projection: bool,
        signal: &CancelToken,
    ) -> Result<WebSessionObservation, RemoteFailure>;

    /// Construct the passive event listener before any observation is acquired.
    fn subscribe_events(&self, session_id: &SessionId, signal: &CancelToken) -> WebEventReceiver;

    fn streams_listener(&self) -> Arc<SessionAssistantStreamsListener>;
}

/// Whether one event is an append-origin surface event.
fn is_append_surface_event(event: &SessionWireEvent) -> bool {
    event
        .surface_op
        .as_ref()
        .and_then(serde_json::Value::as_str)
        == Some("append")
}

/// Cut one message-aligned backwards page from a contiguous event prefix.
pub fn paginate(
    events: &[SessionWireEvent],
    before_seq: Option<i64>,
    max_messages: usize,
    through_seq: i64,
    turn_window: Option<&SessionTurnWindow>,
) -> (Vec<SessionWireEvent>, bool) {
    let end = (through_seq + 1)
        .min(before_seq.unwrap_or(through_seq + 1))
        .max(0) as usize;
    let mut count = 0usize;
    let mut turns = 0usize;
    let mut cut = 0usize;
    for index in (0..end.min(events.len())).rev() {
        let event = &events[index];
        if let Some(window) = turn_window {
            if event.event_type == "turn/start" {
                turns += 1;
                if count >= window.min_messages && turns >= window.min_turns {
                    cut = index;
                    break;
                }
            }
        }
        if !matches!(
            event.event_type.as_str(),
            "user/message" | "assistant/message"
        ) || !is_append_surface_event(event)
        {
            continue;
        }
        count += 1;
        let mut group_start = event.seq;
        if let Some(sources) = event
            .source_event_seqs
            .as_ref()
            .and_then(serde_json::Value::as_array)
        {
            for source in sources.iter().filter_map(serde_json::Value::as_i64) {
                group_start = group_start.min(source);
            }
        }
        if count >= max_messages {
            cut = group_start.max(0) as usize;
            break;
        }
    }
    let end = end.min(events.len());
    let cut = cut.min(end);
    (events[cut..end].to_vec(), cut > 0)
}

/// One chronological page at a requested cut.
#[derive(Clone, Debug, PartialEq)]
pub struct WebHistoryPage {
    pub cursor: i64,
    pub records: Vec<SessionHistoryRecord>,
    pub has_more: bool,
}

/// Convert a borrowed observation to one page.
pub fn history(
    observation: &WebSessionObservation,
    request: &ResolvedHistoryRequest,
) -> Result<WebHistoryPage, RemoteFailure> {
    let cursor = request.through_seq.unwrap_or(observation.cursor);
    if cursor > observation.cursor {
        return Err(bad_request(format!(
            "session history cut {cursor} exceeds {}",
            observation.cursor
        )));
    }
    let (events, has_more) = paginate(
        &observation.events,
        request.before_seq,
        request.max_messages,
        cursor,
        request.turn_window.as_ref(),
    );
    Ok(WebHistoryPage {
        cursor,
        records: events
            .into_iter()
            .map(|event| SessionHistoryRecord { event })
            .collect(),
        has_more,
    })
}

/// Convert the projection baseline; missing projection support fails explicitly.
pub fn projections(
    observation: &WebSessionObservation,
) -> Result<SessionProjectionBaseline, RemoteFailure> {
    observation.projections.clone().ok_or_else(|| {
        remote_error(
            "session/projections-unavailable",
            "Session projections are unavailable",
            json!({}),
        )
    })
}

/// Validate an Address against the exact read used by a Controller.
pub fn validate_observation_address(
    address: &SessionAddress,
    observation: &WebSessionObservation,
) -> Result<(), RemoteFailure> {
    if observation.header.cwd.is_none() {
        return Err(reject_not_found(address));
    }
    validate_address(address, observation)
}

/// Validate one ordinary or direct-subagent address against immutable header/projection data.
pub fn validate_address(
    address: &SessionAddress,
    observation: &WebSessionObservation,
) -> Result<(), RemoteFailure> {
    match address {
        SessionAddress::Session { .. } => {
            if observation.header.origin == Some(SessionOrigin::Subagent) {
                return Err(remote_error(
                    "session/agent-busy",
                    "subagent Sessions require their durable parent address",
                    json!({"reason":"use subagent delivery for this child session"}),
                ));
            }
            Ok(())
        }
        SessionAddress::Subagent {
            parent_session_id,
            child_session_id,
            mode,
        } => {
            if observation.header.origin != Some(SessionOrigin::Subagent)
                || observation.header.parent_session.as_ref() != Some(parent_session_id)
            {
                return Err(remote_error(
                    "subagent/unauthorized",
                    "subagent does not belong to the supplied parent",
                    json!({"childSessionId": child_session_id}),
                ));
            }
            let identity = observation
                .projections
                .as_ref()
                .and_then(|baseline| baseline.values.get("subagent"));
            if identity == Some(&serde_json::Value::Null) {
                return Err(remote_error(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is corrupt",
                    json!({"parentSessionId":parent_session_id,"childSessionId":child_session_id,"reason":"corrupt"}),
                ));
            }
            let Some(identity) = identity else {
                return Err(remote_error(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is unavailable",
                    json!({"parentSessionId":parent_session_id,"childSessionId":child_session_id,"reason":"unsupported"}),
                ));
            };
            let identity_seq = identity.get("seq").and_then(serde_json::Value::as_i64);
            if identity_seq.is_none_or(|seq| seq < observation.inherited_event_count) {
                return Err(remote_error(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is unavailable",
                    json!({"parentSessionId":parent_session_id,"childSessionId":child_session_id,"reason":"unsupported"}),
                ));
            }
            let identity_mode = identity.get("mode").and_then(serde_json::Value::as_str);
            let requested_mode = match mode {
                SubagentMode::OneShot => "one-shot",
                SubagentMode::Continuable => "continuable",
                SubagentMode::Unknown => "unknown",
                SubagentMode::External => "external",
            };
            if *mode != SubagentMode::Unknown && identity_mode != Some(requested_mode) {
                return Err(remote_error(
                    "subagent/unauthorized",
                    "subagent mode does not match the supplied address",
                    json!({"childSessionId": child_session_id}),
                ));
            }
            Ok(())
        }
    }
}

/// Select uncovered events represented by one notification.
pub fn event_item(
    item: WebEventNotification,
    next: Option<i64>,
) -> Result<(Vec<SessionWireEvent>, Option<i64>), RemoteFailure> {
    match item {
        WebEventNotification::Event { event } => {
            if let Some(required) = next {
                if event.seq < required {
                    return Ok((Vec::new(), next));
                }
                if event.seq != required {
                    return Err(internal(format!(
                        "session event stream skipped seq {required}"
                    )));
                }
            }
            Ok((vec![event.clone()], Some(event.seq + 1)))
        }
        WebEventNotification::Created {
            first_live_seq,
            end,
            events,
        } => {
            let start = next.unwrap_or(first_live_seq);
            if start >= end {
                return Ok((Vec::new(), next));
            }
            let mut required = next;
            let mut selected = Vec::new();
            for event in events {
                if event.seq < start {
                    continue;
                }
                if let Some(seq) = required {
                    if event.seq != seq {
                        return Err(internal(format!("session event stream skipped seq {seq}")));
                    }
                }
                required = Some(event.seq + 1);
                selected.push(event);
            }
            Ok((selected, required))
        }
    }
}

/// Combines opening data and consumes transformed listener output from one queue.
pub struct WebController<H: WebHistoryController + ?Sized> {
    history_controller: Arc<H>,
    promote:
        Arc<dyn Fn(WebSessionObservation) -> Result<(), RemoteFailure> + Send + Sync + 'static>,
}

impl<H: WebHistoryController + ?Sized + 'static> WebController<H> {
    pub fn new(
        history_controller: Arc<H>,
        promote: Arc<
            dyn Fn(WebSessionObservation) -> Result<(), RemoteFailure> + Send + Sync + 'static,
        >,
    ) -> Self {
        Self {
            history_controller,
            promote,
        }
    }

    /// Open a history snapshot and follow uncovered history and assistant notifications.
    pub fn follow(
        self: &Arc<Self>,
        request: SessionFollowRequest,
        signal: CancelToken,
    ) -> BoxStream<'static, Result<SessionFollowFrame, RemoteFailure>> {
        enum State<H: WebHistoryController + ?Sized + 'static> {
            Start {
                controller: Arc<WebController<H>>,
                request: SessionFollowRequest,
                signal: CancelToken,
            },
            Opened {
                opening: WebOpening,
                next_required: Option<i64>,
                events_open: bool,
                assistant_open: bool,
                signal: CancelToken,
                pending: std::collections::VecDeque<Result<SessionFollowFrame, RemoteFailure>>,
            },
            Done,
        }

        let initial = State::Start {
            controller: Arc::clone(self),
            request,
            signal,
        };
        let stream = futures::stream::unfold(initial, |state| async move {
            match state {
                State::Start {
                    controller,
                    request,
                    signal,
                } => match controller.opening(&request, &signal).await {
                    Err(error) => Some((Err(error), State::Done)),
                    Ok(opening) => {
                        let snapshot = opening.snapshot.clone();
                        let next_required = Some(opening.cursor + 1);
                        let assistant_open = opening.assistant_listener.is_some();
                        Some((
                            Ok(snapshot),
                            State::Opened {
                                opening,
                                next_required,
                                events_open: true,
                                assistant_open,
                                signal,
                                pending: std::collections::VecDeque::new(),
                            },
                        ))
                    }
                },
                State::Opened {
                    mut opening,
                    mut next_required,
                    mut events_open,
                    mut assistant_open,
                    signal,
                    mut pending,
                } => loop {
                    if let Some(frame) = pending.pop_front() {
                        return Some((
                            frame,
                            State::Opened {
                                opening,
                                next_required,
                                events_open,
                                assistant_open,
                                signal,
                                pending,
                            },
                        ));
                    }
                    if signal.is_cancelled() || (!events_open && !assistant_open) {
                        return None;
                    }

                    enum Selected {
                        Event(Option<WebEventNotification>),
                        Assistant(Option<crate::units::u010b::assistant_streams::AssistantEntry>),
                        Cancelled,
                    }
                    let selected = tokio::select! {
                        _ = signal.cancelled() => Selected::Cancelled,
                        item = async {
                            if events_open {
                                opening.event_receiver.recv().await
                            } else {
                                std::future::pending().await
                            }
                        } => Selected::Event(item),
                        item = async {
                            if let Some(listener) = opening.assistant_listener.as_ref() {
                                listener.next().await
                            } else {
                                std::future::pending().await
                            }
                        } => Selected::Assistant(item),
                    };

                    match selected {
                        Selected::Cancelled => return None,
                        Selected::Event(None) => {
                            events_open = false;
                            continue;
                        }
                        Selected::Assistant(None) => {
                            assistant_open = false;
                            continue;
                        }
                        Selected::Event(Some(item)) => match event_item(item, next_required) {
                            Ok((events, next)) => {
                                next_required = next;
                                pending.extend(
                                    events
                                        .into_iter()
                                        .map(|event| Ok(SessionFollowFrame::Event { event })),
                                );
                                continue;
                            }
                            Err(error) => return Some((Err(error), State::Done)),
                        },
                        Selected::Assistant(Some(item)) => {
                            return Some((
                                Ok(SessionFollowFrame::AssistantStream { frame: item.frame }),
                                State::Opened {
                                    opening,
                                    next_required,
                                    events_open,
                                    assistant_open,
                                    signal,
                                    pending,
                                },
                            ));
                        }
                    }
                },
                State::Done => None,
            }
        });
        Box::pin(stream)
    }

    async fn opening(
        &self,
        request: &SessionFollowRequest,
        signal: &CancelToken,
    ) -> Result<WebOpening, RemoteFailure> {
        signal.throw_if_cancelled()?;
        let session_id = address_id(&request.address);
        let spec = resolve_history_request(request)?;
        let event_receiver = self
            .history_controller
            .subscribe_events(&session_id, signal);
        let assistant_listener = if request.assistant_stream == Some(true) {
            let listener = self
                .history_controller
                .streams_listener()
                .bind(session_id.clone(), signal.clone())?;
            Some(listener)
        } else {
            None
        };

        let observation = match self
            .history_controller
            .using_observation(&session_id, true, signal)
            .await
        {
            Ok(observation) => observation,
            Err(error) if error.code == "session/not-found" => {
                return Err(reject_not_found(&request.address));
            }
            Err(error) => return Err(error),
        };
        validate_observation_address(&request.address, &observation)?;
        let page = history(&observation, &spec)?;
        let projections = projections(&observation)?;
        let mut assistant_stream: Option<SessionAssistantStreamBaseline> = None;
        if let Some(listener) = &assistant_listener {
            let (baseline, ordinal) = listener.snapshot();
            assistant_stream = Some(baseline);
            listener.set_ordinal_cut(ordinal);
        }

        let cursor = page.cursor;
        let snapshot = SessionFollowFrame::Snapshot {
            header: observation.header.clone(),
            cursor: page.cursor,
            records: page.records,
            has_more: page.has_more,
            projections,
            assistant_stream,
        };

        // Activation continues on its own retained lease. Promotion starts before
        // the opening is delivered, so a consumer stopping after the snapshot still
        // receives the activation it asked for.
        if request.activate == Some(true)
            && !signal.is_cancelled()
            && observation.header.origin != Some(SessionOrigin::Subagent)
            && observation.source == WebObservationSource::Prepared
        {
            let promotion = observation.retain();
            drop(observation);
            if let Err(error) = (self.promote)(promotion) {
                return Err(error);
            }
        }

        Ok(WebOpening {
            snapshot,
            cursor,
            event_receiver,
            assistant_listener,
        })
    }
}

struct WebOpening {
    snapshot: SessionFollowFrame,
    cursor: i64,
    event_receiver: WebEventReceiver,
    assistant_listener: Option<AssistantStreamListener>,
}
