//! Independent Session snapshots and passive subscription composition.
//!
//! Reads never activate a Session. Exact observations remain owned by the
//! Session-query unit behind `HistoryRuntimeFacade`; this controller owns
//! request validation, address authorization, projection/migration fallback,
//! cancellation mapping, and page conversion.

use crate::units::u002::agent::{ObserveFailure, SessionObservation};
use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::history::{
    assistant_output as bounded_assistant_output, history_page, reject_not_found, validate_address,
};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::listeners::{EventItem, ListenerBuffer, event_item};
use crate::units::u002::wire::{
    JsonMap, SessionEventFrame, SessionEventsPage, SessionFormatStatus, SessionObserveEventRequest,
    SessionPageRequest, SessionProjectionBaseline, SessionProjectionFrame,
    SessionProjectionsRequest, SessionProjectionsValue, SessionWaitOutput, SessionWireHeader,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures::stream::BoxStream;
use dsh_prelude::futures::{StreamExt, stream};
use dsh_prelude::serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;

/// Persistence stat facts needed for migration-required projection reads.
#[derive(Debug, Clone)]
pub struct HistoryPersistenceStat {
    pub format_status: SessionFormatStatus,
    pub header: SessionWireHeader,
}

/// Runtime seam for passive history reads. The Session-query, projection,
/// persistence, and projection-cache owners collaborate in one adapter so this
/// controller remains independent of their unfinished unit boundaries.
#[async_trait]
pub trait HistoryRuntimeFacade: Send + Sync {
    /// Read an immutable Session cut without activating it. `projection`
    /// selects the query's all/none projection mode.
    async fn observe_session(
        &self,
        session_id: &str,
        projection: bool,
        cancel: CancellationToken,
    ) -> Result<SessionObservation, ObserveFailure>;

    /// Exact live projection baseline when the Session is attached.
    fn live_projection_baseline(&self, session_id: &str) -> Option<SessionProjectionBaseline>;

    /// Cold persistence stat, or `None` when either persistence or the Session
    /// is absent. Implementations must preserve cancellation.
    async fn persistence_stat(
        &self,
        session_id: &str,
        cancel: CancellationToken,
    ) -> Result<Option<HistoryPersistenceStat>, String>;

    /// Cached projection values for a migration-required stored header.
    fn cached_projection_values(&self, header: &SessionWireHeader) -> JsonMap;
}

/// Validate an Address against the exact read used by this controller.
pub fn validate_observation_address(
    address: &crate::units::u002::wire::SessionAddress,
    observation: &SessionObservation,
) -> RemoteResult<()> {
    if observation.header.cwd.is_none() {
        return Err(reject_not_found(address));
    }
    validate_address(
        address,
        &observation.header,
        observation.inherited_event_count,
        observation
            .projections
            .as_ref()
            .map(|baseline| &baseline.values),
    )
}

/// Convert the projection baseline without retaining its observation.
pub fn projections(observation: &SessionObservation) -> RemoteResult<SessionProjectionBaseline> {
    observation.projections.clone().ok_or_else(|| {
        RemoteError::new(
            "session/projections-unavailable",
            "Session projections are unavailable",
            json!({}),
        )
    })
}

/// Session snapshots do not share lifetime with passive subscriptions.
pub struct HistoryController {
    runtime: Arc<dyn HistoryRuntimeFacade>,
}

impl HistoryController {
    pub fn new(runtime: Arc<dyn HistoryRuntimeFacade>) -> Self {
        Self { runtime }
    }

    /// Read a passive page of Session events at an exact cut.
    pub async fn events(
        &self,
        request: SessionPageRequest,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionEventsPage> {
        // Validation happens before any I/O, exactly as in the oracle.
        crate::units::u002::history::resolve_history_request(&request)?;
        let projection = matches!(
            request.address,
            crate::units::u002::wire::SessionAddress::Subagent { .. }
        );
        let observation = self
            .using_observation(request.address.session_id(), projection, cancel)
            .await
            .map_err(|error| {
                if error.code == "session/not-found" {
                    reject_not_found(&request.address)
                } else {
                    error
                }
            })?;
        validate_observation_address(&request.address, &observation)?;
        history_page(&observation.events, observation.cursor, &request)
    }

    /// Acquire a passive read and normalize query failures to the Remote vocabulary.
    pub async fn using_observation(
        &self,
        session_id: &str,
        projection: bool,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionObservation> {
        cancel.check()?;
        let observation = self
            .runtime
            .observe_session(session_id, projection, cancel.clone())
            .await
            .map_err(|error| match error {
                ObserveFailure::NotFound(message) => RemoteError::new(
                    "session/not-found",
                    message,
                    json!({ "sessionId": session_id }),
                ),
                ObserveFailure::Internal(message) if cancel.is_cancelled() => {
                    RemoteError::cancelled(message)
                }
                ObserveFailure::Internal(message) => RemoteError::internal(message),
            })?;
        cancel.check()?;
        Ok(observation)
    }

    /// Read exact projections or migration cache hints without activating the Session.
    pub async fn projections(
        &self,
        request: SessionProjectionsRequest,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionProjectionsValue> {
        if request.session_id.is_empty() {
            return Err(RemoteError::bad_request("sessionId must not be empty"));
        }
        cancel.check()?;
        if let Some(snapshot) = self.runtime.live_projection_baseline(&request.session_id) {
            return Ok(SessionProjectionsValue::Sequenced {
                kind: "sequenced".to_owned(),
                as_of_seq: snapshot.as_of_seq,
                values: snapshot.values,
            });
        }
        let stored = self
            .runtime
            .persistence_stat(&request.session_id, cancel.clone())
            .await
            .map_err(|message| {
                if cancel.is_cancelled() {
                    RemoteError::cancelled("Session projection read was cancelled")
                } else {
                    RemoteError::internal(format!("Session projection read failed: {message}"))
                }
            })?;
        cancel.check()?;
        if let Some(stored) = stored {
            if stored.format_status == SessionFormatStatus::MigrationRequired {
                return Ok(SessionProjectionsValue::MigrationRequired {
                    kind: "migration-required".to_owned(),
                    values: self.runtime.cached_projection_values(&stored.header),
                });
            }
        }
        match self
            .using_observation(&request.session_id, true, cancel.clone())
            .await
        {
            Ok(observation) => {
                let baseline = projections(&observation)?;
                Ok(SessionProjectionsValue::Sequenced {
                    kind: "sequenced".to_owned(),
                    as_of_seq: baseline.as_of_seq,
                    values: baseline.values,
                })
            }
            Err(error) if error.code == "session/not-found" => Ok(SessionProjectionsValue::Null),
            Err(error) if error.code == "gateway/cancelled" => Err(RemoteError::cancelled(
                "Session projection read was cancelled",
            )),
            Err(error) if error.code == "gateway/internal" => Err(error),
            Err(error) => Err(error),
        }
    }

    /// Read bounded committed assistant messages through a stopping cursor.
    pub async fn assistant_output(
        &self,
        session_id: &str,
        after_seq: i64,
        through_seq: i64,
        max_messages: usize,
        cancel: CancellationToken,
    ) -> RemoteResult<SessionWaitOutput> {
        let observation = self.using_observation(session_id, false, cancel).await?;
        if through_seq > observation.cursor {
            return Err(RemoteError::internal(
                "Session history no longer covers the wait cursor",
            ));
        }
        let (records, truncated) =
            bounded_assistant_output(&observation.events, after_seq, through_seq, max_messages);
        Ok(SessionWaitOutput { records, truncated })
    }

    /// Convert a passive event-item buffer into the oracle's readiness-first
    /// frame stream. Integration producers append `Created` and `Event` items
    /// to the buffer; this controller owns gap detection and frame shape.
    pub fn observe_event_stream(
        &self,
        _request: SessionObserveEventRequest,
        listener: ListenerBuffer<EventItem>,
    ) -> BoxStream<'static, RemoteResult<SessionEventFrame>> {
        let ready = stream::once(async { Ok(SessionEventFrame::Ready) });
        let events = stream::unfold(
            (listener, None, VecDeque::new()),
            |(listener, mut next, mut pending)| async move {
                loop {
                    if let Some(event) = pending.pop_front() {
                        return Some((
                            Ok(SessionEventFrame::Event { event }),
                            (listener, next, pending),
                        ));
                    }
                    match listener.next().await {
                        Ok(Some(item)) => match event_item(&item, next) {
                            Ok((events, advanced)) => {
                                next = advanced;
                                pending.extend(events);
                            }
                            Err(error) => return Some((Err(error), (listener, next, pending))),
                        },
                        Ok(None) => return None,
                        Err(error) => return Some((Err(error), (listener, next, pending))),
                    }
                }
            },
        );
        Box::pin(ready.chain(events))
    }

    /// Convert a projection listener buffer into readiness-first projection frames.
    pub fn observe_projection_stream(
        &self,
        _request: SessionProjectionsRequest,
        listener: ListenerBuffer<SessionProjectionFrame>,
    ) -> BoxStream<'static, RemoteResult<SessionProjectionFrame>> {
        let ready = stream::once(async { Ok(SessionProjectionFrame::Ready) });
        let frames = stream::unfold(listener, |listener| async move {
            match listener.next().await {
                Ok(Some(frame)) => Some((Ok(frame), listener)),
                Ok(None) => None,
                Err(error) => Some((Err(error), listener)),
            }
        });
        Box::pin(ready.chain(frames))
    }
}
