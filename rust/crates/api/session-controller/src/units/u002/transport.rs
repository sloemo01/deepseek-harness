//! Session-specific adapters for Gateway-owned Remote stream lifecycles.
//!
//! The reconnect, generation acceptance, ordering, and gap-repair state machine
//! belongs to the API Gateway unit. This module implements the Session domain
//! half of that seam: wire-event validation, assistant-stream baseline/revision
//! enforcement, control-frame discrimination, buffered older pages, and repair
//! request shaping.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::wire::{
    SessionAddress, SessionAssistantStreamBaseline, SessionAssistantStreamFrame,
    SessionControlFrame, SessionEventEntry, SessionFollowFrame, SessionFollowRequest,
    SessionHistoryRecord, SessionPage, SessionPageRequest, SessionProjectionBaseline,
    SessionTurnWindow, SessionWireEvent,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures::stream::BoxStream;
use dsh_prelude::futures::{StreamExt, stream};
use std::sync::Arc;

/// Pagination fields bound to an already-addressed Session journal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClientSessionPageRequest {
    pub before_seq: Option<i64>,
    pub max_messages: Option<usize>,
    pub turn_window: Option<SessionTurnWindow>,
}

/// Opening metadata carried only by a follow snapshot, never by loadOlder pages.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionJournalPage {
    pub records: Vec<SessionHistoryRecord>,
    pub has_more: bool,
    pub projections: Option<SessionProjectionBaseline>,
    pub assistant_stream: Option<SessionAssistantStreamBaseline>,
}

/// One complete publication from the Session journal stream.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionJournalChange {
    Replace {
        page: SessionJournalPage,
        entries: Vec<SessionEventEntry>,
        has_more: bool,
    },
    Prepend {
        page: SessionJournalPage,
        entries: Vec<SessionEventEntry>,
        has_more: bool,
    },
    Append {
        entry: SessionEventEntry,
    },
    AssistantStream {
        frame: SessionAssistantStreamFrame,
    },
}

/// Transport-neutral frame supplied to the Gateway journal machine.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionTransportFrame {
    Opened {
        cursor: i64,
        page: SessionJournalPage,
    },
    Entry {
        entry: SessionHistoryRecord,
    },
    Notification {
        notification: SessionAssistantStreamFrame,
    },
}

/// Generated Remote seam consumed by the adapter. Gateway integration supplies
/// physical streams; this unit never implements reconnect itself.
#[async_trait]
pub trait SessionRemoteFacade: Send + Sync {
    fn follow(
        &self,
        request: SessionFollowRequest,
        cancel: CancellationToken,
    ) -> BoxStream<'static, RemoteResult<SessionFollowFrame>>;
    async fn page(
        &self,
        request: SessionPageRequest,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionPage>;
    fn control(
        &self,
        cancel: CancellationToken,
    ) -> BoxStream<'static, RemoteResult<SessionControlFrame>>;
}

/// Event-local validator owned at integration time by the Session core unit.
/// It must implement `validateSurfaceMetadata` and `validateSessionEventData`
/// exactly; the envelope validator here covers only transport fields.
pub trait SessionWireEventValidator: Send + Sync {
    fn validate_event_data(&self, event: &SessionWireEvent) -> Result<(), String>;
}

/// Validate the exact wire envelope independent of owner-defined event data.
pub fn validate_session_wire_envelope(event: &SessionWireEvent) -> Result<(), String> {
    const MAX_SAFE: i64 = 9_007_199_254_740_991;
    if event.seq < 0
        || event.seq > MAX_SAFE
        || event.time < -MAX_SAFE
        || event.time > MAX_SAFE
        || event.ignorable == Some(false)
    {
        return Err("session wire event has an invalid envelope".to_owned());
    }
    Ok(())
}

/// Assert one wire event using the supplied Session-core validator.
pub fn assert_session_wire_event(
    event: &SessionWireEvent,
    validator: &dyn SessionWireEventValidator,
) -> Result<(), RemoteError> {
    validate_session_wire_envelope(event).map_err(|message| RemoteError::internal(message))?;
    validator
        .validate_event_data(event)
        .map_err(RemoteError::internal)
}

/// Minimum messages and Turn starts one page covers, as the Host pages history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRule {
    pub min_messages: usize,
    pub min_turns: usize,
}

/// Find where the last page of `entries` starts.
pub fn tail_page_start(entries: &[SessionHistoryRecord], rule: Option<PageRule>) -> usize {
    let Some(rule) = rule else { return 0 };
    let mut messages = 0usize;
    let mut turns = 0usize;
    for index in (1..entries.len()).rev() {
        let kind = entries[index].event.event_type.as_str();
        if matches!(kind, "user/message" | "assistant/message") {
            messages += 1;
        }
        if kind != "turn/start" {
            continue;
        }
        turns += 1;
        if messages >= rule.min_messages && turns >= rule.min_turns {
            return index;
        }
    }
    0
}

impl From<SessionTurnWindow> for PageRule {
    fn from(value: SessionTurnWindow) -> Self {
        Self {
            min_messages: value.min_messages,
            min_turns: value.min_turns,
        }
    }
}

/// Older records the published window released into memory, served before the Host.
#[derive(Debug, Clone, Default)]
pub struct BufferedRecords {
    /// Contiguous records before the published window, oldest first.
    pub records: Vec<SessionHistoryRecord>,
    /// Whether the Host has history before `records`.
    pub host_has_more: bool,
}

/// Gateway-owned event journal adapter bound to one ordinary or direct-subagent address.
pub struct SessionEventStream {
    remote: Arc<dyn SessionRemoteFacade>,
    validator: Arc<dyn SessionWireEventValidator>,
    address: SessionAddress,
    buffered: std::sync::Mutex<BufferedRecords>,
}

impl SessionEventStream {
    pub fn new(
        remote: Arc<dyn SessionRemoteFacade>,
        validator: Arc<dyn SessionWireEventValidator>,
        address: SessionAddress,
    ) -> Self {
        Self {
            remote,
            validator,
            address,
            buffered: std::sync::Mutex::new(BufferedRecords::default()),
        }
    }

    /// Release the start of the published window into memory.
    pub fn buffer_older(
        &self,
        entries: Vec<SessionEventEntry>,
        first_seq: i64,
        host_has_more: bool,
    ) {
        let mut buffered = self.buffered.lock().expect("session event buffer poisoned");
        if buffered.records.is_empty() {
            buffered.host_has_more = host_has_more;
        }
        buffered.records.extend(entries);
        buffered
            .records
            .retain(|record| record.event.seq < first_seq);
    }

    /// Translate one physical follow generation. Snapshot validation and dense
    /// assistant revisions are domain protocol checks; ordering/gap recovery
    /// remains in the Gateway journal machine.
    pub fn translate_follow(
        &self,
        frames: BoxStream<'static, RemoteResult<SessionFollowFrame>>,
    ) -> BoxStream<'static, RemoteResult<SessionTransportFrame>> {
        let validator = self.validator.clone();
        Box::pin(stream::unfold(
            (frames, None, false),
            move |(mut frames, mut assistant_revision, mut opened)| {
                let validator = validator.clone();
                async move {
                    loop {
                        let frame = match frames.next().await? {
                            Ok(frame) => frame,
                            Err(error) => {
                                return Some((Err(error), (frames, assistant_revision, opened)));
                            }
                        };
                        let output = match frame {
                            SessionFollowFrame::Snapshot {
                                cursor,
                                records,
                                has_more,
                                projections,
                                assistant_stream,
                                ..
                            } => {
                                for record in &records {
                                    if let Err(error) =
                                        assert_session_wire_event(&record.event, &*validator)
                                    {
                                        return Some((
                                            Err(error),
                                            (frames, assistant_revision, opened),
                                        ));
                                    }
                                }
                                let Some(assistant_stream) = assistant_stream else {
                                    return Some((
                                        Err(RemoteError::internal(
                                            "session assistant stream omitted its opted-in opening baseline",
                                        )),
                                        (frames, assistant_revision, opened),
                                    ));
                                };
                                assistant_revision = Some(assistant_stream.revision);
                                opened = true;
                                SessionTransportFrame::Opened {
                                    cursor,
                                    page: SessionJournalPage {
                                        records,
                                        has_more,
                                        projections: Some(projections),
                                        assistant_stream: Some(assistant_stream),
                                    },
                                }
                            }
                            SessionFollowFrame::AssistantStream { frame } => {
                                let revision = match frame {
                                    SessionAssistantStreamFrame::Start { revision, .. }
                                    | SessionAssistantStreamFrame::Chunk { revision, .. }
                                    | SessionAssistantStreamFrame::End { revision, .. } => revision,
                                };
                                let expected = assistant_revision.unwrap_or(0) + 1;
                                if revision != expected {
                                    return Some((
                                        Err(RemoteError::internal(format!(
                                            "session assistant stream skipped revision {expected}"
                                        ))),
                                        (frames, assistant_revision, opened),
                                    ));
                                }
                                assistant_revision = Some(revision);
                                SessionTransportFrame::Notification {
                                    notification: frame,
                                }
                            }
                            SessionFollowFrame::Event { event } => {
                                if let Err(error) = assert_session_wire_event(&event, &*validator) {
                                    return Some((
                                        Err(error),
                                        (frames, assistant_revision, opened),
                                    ));
                                }
                                SessionTransportFrame::Entry {
                                    entry: SessionEventEntry::event(event),
                                }
                            }
                        };
                        return Some((Ok(output), (frames, assistant_revision, opened)));
                    }
                }
            },
        ))
    }

    /// Build the follow request exactly as the oracle does: activation and the
    /// process-local assistant stream are always requested for this Client journal.
    pub fn follow_request(&self, request: &ClientSessionPageRequest) -> SessionFollowRequest {
        SessionFollowRequest {
            address: self.address.clone(),
            activate: Some(true),
            assistant_stream: Some(true),
            max_messages: request.max_messages,
            turn_window: request.turn_window,
        }
    }

    /// Read one journal page, consuming buffered older records before calling the Host.
    pub async fn read_page(
        &self,
        request: ClientSessionPageRequest,
        through_seq: i64,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionJournalPage> {
        if request.before_seq.is_some() {
            let buffered_page = {
                let mut buffered = self.buffered.lock().expect("session event buffer poisoned");
                if !buffered.records.is_empty() {
                    let start =
                        tail_page_start(&buffered.records, request.turn_window.map(Into::into));
                    let records = buffered.records.split_off(start);
                    let has_more = start > 0 || buffered.host_has_more;
                    Some(SessionJournalPage {
                        records,
                        has_more,
                        projections: None,
                        assistant_stream: None,
                    })
                } else {
                    None
                }
            };
            if let Some(page) = buffered_page {
                return Ok(page);
            }
        }
        let result = self
            .remote
            .page(
                SessionPageRequest {
                    address: self.address.clone(),
                    through_seq: Some(through_seq),
                    before_seq: request.before_seq,
                    max_messages: request.max_messages,
                    turn_window: request.turn_window,
                },
                cancel,
            )
            .await?;
        for record in &result.records {
            assert_session_wire_event(&record.event, &*self.validator)?;
        }
        Ok(SessionJournalPage {
            records: result.records,
            has_more: result.has_more,
            projections: None,
            assistant_stream: None,
        })
    }

    /// Derive an unbounded-tail repair request from the initial page request.
    pub fn repair_request(&self, request: &ClientSessionPageRequest) -> ClientSessionPageRequest {
        ClientSessionPageRequest {
            before_seq: None,
            max_messages: request.max_messages,
            turn_window: request.turn_window,
        }
    }
}

/// Whether one control frame is the generation-opening baseline.
pub fn is_control_baseline(frame: &SessionControlFrame) -> bool {
    matches!(frame, SessionControlFrame::Baseline { .. })
}

/// Validate one control frame generation transition. The Gateway snapshot
/// machine owns acceptance and retry; this helper supplies the exact domain
/// discriminator diagnostics used to configure it.
pub fn validate_control_frame(
    frame: &SessionControlFrame,
    snapshot_seen: bool,
) -> RemoteResult<bool> {
    match (is_control_baseline(frame), snapshot_seen) {
        (true, true) => Err(RemoteError::internal(
            "session control stream emitted more than one opening snapshot",
        )),
        (false, false) => Err(RemoteError::internal(
            "session control stream emitted an update before its opening snapshot",
        )),
        (baseline, _) => Ok(baseline),
    }
}

/// Convert journal-machine output into the public Session journal change form.
/// Records are already aligned `SessionEventEntry` values in Rust, so this is a
/// zero-copy type-level transformation except for the enum wrap.
pub fn to_session_journal_change(
    change_type: &str,
    page: SessionJournalPage,
    entries: Vec<SessionEventEntry>,
    has_more: bool,
) -> RemoteResult<SessionJournalChange> {
    match change_type {
        "replace" => Ok(SessionJournalChange::Replace {
            page,
            entries,
            has_more,
        }),
        "prepend" => Ok(SessionJournalChange::Prepend {
            page,
            entries,
            has_more,
        }),
        other => Err(RemoteError::internal(format!(
            "unknown session journal change type {other}"
        ))),
    }
}
