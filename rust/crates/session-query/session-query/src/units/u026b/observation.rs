//! Shared live/prepared observations for Session page and lifecycle consumers.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use super::cold_read::{SessionColdPersistence, read_cold_session_log};
use super::config::{
    CancellationToken, SessionQueryError, SessionQueryErrorCode, SessionQueryResult, optional_throw,
};
use super::corpus::{LiveSessionStore, SessionQueryPersistence};
use super::types::{SessionEvent, SessionHeader, SessionId, SessionLogOffset, SessionSeq};

/// One exact immutable Session cut retained for the caller's read lifetime.
pub struct SessionObservation {
    pub source: &'static str,
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub persisted_event_count: Option<SessionLogOffset>,
    pub events: Vec<SessionEvent>,
    pub cursor: SessionSeq,
    pub revision: Option<String>,
    lease: Option<Arc<ObservationLease>>,
    disposed: bool,
}

struct ObservationLease {
    refs: Mutex<usize>,
}

impl Clone for SessionObservation {
    fn clone(&self) -> Self {
        self.retain()
            .expect("retain on live observation cannot fail")
    }
}

impl Drop for SessionObservation {
    fn drop(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        if let Some(lease) = &self.lease {
            let mut refs = lease.refs.lock().expect("observation lease poisoned");
            *refs = refs.saturating_sub(1);
        }
    }
}

impl SessionObservation {
    /// Retain the same immutable cut for another Host owner.
    pub fn retain(&self) -> Result<Self, String> {
        if self.disposed {
            return Err(format!(
                "session observation \"{}\" is disposed",
                self.header.id
            ));
        }
        if let Some(lease) = &self.lease {
            *lease.refs.lock().expect("observation lease poisoned") += 1;
        }
        Ok(Self {
            source: self.source,
            header: self.header.clone(),
            inherited_event_count: self.inherited_event_count,
            persisted_event_count: self.persisted_event_count,
            events: self.events.clone(),
            cursor: self.cursor,
            revision: self.revision.clone(),
            lease: self.lease.clone(),
            disposed: false,
        })
    }
}

/// Projection work and cancellation requested for one exact observation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionObservationOptions {
    pub projection_mode: Option<&'static str>,
}

#[derive(Clone)]
struct PreparedEntry {
    revision: String,
    persistence_identity: usize,
    persisted_event_count: SessionLogOffset,
    header: SessionHeader,
    inherited_event_count: SessionLogOffset,
    events: Vec<SessionEvent>,
}

/// Builds point observations without a corpus listing preflight. Cold entries
/// are keyed by persistence identity plus durable revision and evicted LRU-style
/// past capacity; retained leases keep their exact cut alive independently.
pub struct SessionObservationReader {
    live: Arc<dyn LiveSessionStore>,
    persistence: Option<Arc<dyn SessionQueryPersistence>>,
    cache_capacity: usize,
    cache: Mutex<HashMap<SessionId, PreparedEntry>>,
}

impl SessionObservationReader {
    pub fn new(
        live: Arc<dyn LiveSessionStore>,
        persistence: Option<Arc<dyn SessionQueryPersistence>>,
        cache_capacity: usize,
    ) -> Self {
        Self {
            live,
            persistence,
            cache_capacity,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn live_observation(&self, snapshot: super::corpus::LiveSessionSnapshot) -> SessionObservation {
        let cursor = snapshot.events.last().map(|event| event.seq).unwrap_or(-1);
        SessionObservation {
            source: "live",
            header: snapshot.header,
            inherited_event_count: snapshot.inherited_event_count,
            persisted_event_count: None,
            events: snapshot.events,
            cursor,
            revision: None,
            lease: None,
            disposed: false,
        }
    }

    /// Observe one live-preferred Session and retain a cold preparation until disposal.
    pub async fn read(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionObservation> {
        optional_throw(signal)?;
        if let Some(live) = self.live.get(session_id) {
            return Ok(self.live_observation(live));
        }
        let persistence = self
            .persistence
            .clone()
            .ok_or_else(|| SessionQueryError::not_found(session_id))?;
        let snapshot = persistence
            .stat(session_id, signal)
            .await
            .map_err(|error| {
                SessionQueryError::new(
                    format!("failed to observe session \"{session_id}\": {error}"),
                    SessionQueryErrorCode::PersistenceFailed,
                )
            })?
            .ok_or_else(|| SessionQueryError::not_found(session_id))?;
        if snapshot.header.id != *session_id {
            return Err(SessionQueryError::new(
                format!(
                    "session persistence returned \"{}\" for \"{session_id}\"",
                    snapshot.header.id
                ),
                SessionQueryErrorCode::SourceConflict,
            ));
        }
        if let Some(live) = self.live.get(session_id) {
            return Ok(self.live_observation(live));
        }
        let identity = persistence.identity();
        let cached = self
            .cache
            .lock()
            .expect("prepared cache poisoned")
            .get(session_id)
            .cloned()
            .filter(|entry| {
                entry.persistence_identity == identity && entry.revision == snapshot.revision
            });
        let entry = if let Some(entry) = cached {
            entry
        } else {
            let loaded = read_cold_session_log(
                persistence.as_ref() as &dyn SessionColdPersistence,
                session_id,
                signal,
            )
            .await
            .map_err(|error| {
                SessionQueryError::new(
                    format!("stored session \"{session_id}\" is corrupt: {error}"),
                    SessionQueryErrorCode::CorruptSession,
                )
            })?;
            optional_throw(signal)?;
            if let Some(live) = self.live.get(session_id) {
                return Ok(self.live_observation(live));
            }
            let entry = PreparedEntry {
                revision: snapshot.revision.clone(),
                persistence_identity: identity,
                persisted_event_count: loaded.persisted_event_count,
                header: loaded.header,
                inherited_event_count: loaded.inherited_event_count,
                events: loaded.events,
            };
            let mut cache = self.cache.lock().expect("prepared cache poisoned");
            cache.insert(session_id.clone(), entry.clone());
            while cache.len() > self.cache_capacity {
                if let Some(oldest) = cache.keys().next().cloned() {
                    if oldest == *session_id && cache.len() == 1 {
                        break;
                    }
                    cache.remove(&oldest);
                } else {
                    break;
                }
            }
            entry
        };
        let cursor = entry.events.last().map(|event| event.seq).unwrap_or(-1);
        Ok(SessionObservation {
            source: "prepared",
            header: entry.header,
            inherited_event_count: entry.inherited_event_count,
            persisted_event_count: Some(entry.persisted_event_count),
            events: entry.events,
            cursor,
            revision: Some(entry.revision),
            lease: Some(Arc::new(ObservationLease {
                refs: Mutex::new(1),
            })),
            disposed: false,
        })
    }
}
