//! Live/persisted logical-corpus resolution for session-query.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use async_trait::async_trait;
use futures::StreamExt;

use super::cold_read::{SessionColdPersistence, read_cold_session_log};
use super::config::{
    CancellationToken, SessionQueryError, SessionQueryErrorCode, SessionQueryResult, optional_throw,
};
use super::sources::assert_session_headers_compatible;
use super::types::{SessionEvent, SessionHeader, SessionId, SessionLogOffset, SessionRecord};

/// Detached source selected for one exact read.
#[derive(Clone, Debug, PartialEq)]
pub struct LogicalSession {
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<SessionEvent>,
}

/// Live in-memory session snapshot supplied by the core session store adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveSessionSnapshot {
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<SessionEvent>,
}

/// Narrow live-store seam.
pub trait LiveSessionStore: Send + Sync {
    fn get(&self, session_id: &SessionId) -> Option<LiveSessionSnapshot>;
    fn list(&self) -> Vec<LiveSessionSnapshot>;
}

/// Persistence list/stat entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionPersistenceSnapshot {
    pub header: SessionHeader,
    pub revision: String,
    pub format_status: Option<String>,
}

/// Combined persistence seam used by corpus reads.
#[async_trait]
pub trait SessionQueryPersistence: SessionColdPersistence {
    async fn list(
        &self,
        signal: Option<&CancellationToken>,
    ) -> Result<Vec<SessionPersistenceSnapshot>, String>;
    async fn stat(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> Result<Option<SessionPersistenceSnapshot>, String>;
    fn identity(&self) -> usize;
}

/// In-memory store useful for tests and embeddings.
#[derive(Default)]
pub struct MemoryLiveSessionStore {
    sessions: std::sync::Mutex<HashMap<SessionId, LiveSessionSnapshot>>,
}

impl MemoryLiveSessionStore {
    pub fn insert(&self, session: LiveSessionSnapshot) {
        self.sessions
            .lock()
            .expect("live store poisoned")
            .insert(session.header.id.clone(), session);
    }
}

impl LiveSessionStore for MemoryLiveSessionStore {
    fn get(&self, session_id: &SessionId) -> Option<LiveSessionSnapshot> {
        self.sessions
            .lock()
            .expect("live store poisoned")
            .get(session_id)
            .cloned()
    }

    fn list(&self) -> Vec<LiveSessionSnapshot> {
        self.sessions
            .lock()
            .expect("live store poisoned")
            .values()
            .cloned()
            .collect()
    }
}

fn persistence_error(prefix: &str, error: String) -> SessionQueryError {
    SessionQueryError::new(
        format!("{prefix}: {error}"),
        SessionQueryErrorCode::PersistenceFailed,
    )
}

fn compare_sessions(a: &SessionRecord, b: &SessionRecord) -> std::cmp::Ordering {
    b.header
        .created_at
        .cmp(&a.header.created_at)
        .then_with(|| a.header.id.cmp(&b.header.id))
}

/// Resolves a live-preferred corpus against the persistence service mounted now.
pub struct SessionCorpus {
    live: Arc<dyn LiveSessionStore>,
    persistence: Option<Arc<dyn SessionQueryPersistence>>,
    persisted_read_concurrency: usize,
}

impl SessionCorpus {
    pub fn new(
        live: Arc<dyn LiveSessionStore>,
        persistence: Option<Arc<dyn SessionQueryPersistence>>,
        persisted_read_concurrency: usize,
    ) -> Self {
        Self {
            live,
            persistence,
            persisted_read_concurrency: persisted_read_concurrency.max(1),
        }
    }

    /// List the complete logical corpus with live precedence and cloned headers.
    pub async fn list_sessions(
        &self,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<Vec<SessionRecord>> {
        optional_throw(signal)?;
        let mut records = HashMap::<SessionId, SessionRecord>::new();
        if let Some(persistence) = &self.persistence {
            let persisted = persistence
                .list(signal)
                .await
                .map_err(|error| persistence_error("session persistence listing failed", error))?;
            for snapshot in persisted {
                records.insert(
                    snapshot.header.id.clone(),
                    SessionRecord {
                        header: snapshot.header,
                        live: false,
                        persisted: true,
                        format_status: snapshot.format_status,
                    },
                );
            }
        }
        optional_throw(signal)?;
        for session in self.live.list() {
            let durable = records.get(&session.header.id);
            if let Some(durable) = durable {
                assert_session_headers_compatible(&session.header, &durable.header)?;
            }
            records.insert(
                session.header.id.clone(),
                SessionRecord {
                    header: session.header,
                    live: true,
                    persisted: durable.is_some(),
                    format_status: Some("current".into()),
                },
            );
        }
        let mut out: Vec<_> = records.into_values().collect();
        out.sort_by(compare_sessions);
        Ok(out)
    }

    /// Load one logical source, preferring a detached live snapshot. A known
    /// live target never consults persistence.
    pub async fn load(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<LogicalSession> {
        optional_throw(signal)?;
        if let Some(live) = self.live.get(session_id) {
            optional_throw(signal)?;
            return Ok(LogicalSession {
                header: live.header,
                inherited_event_count: live.inherited_event_count,
                events: live.events,
            });
        }
        let persistence = self
            .persistence
            .as_ref()
            .ok_or_else(|| SessionQueryError::not_found(session_id))?;
        let listed = persistence
            .list(signal)
            .await
            .map_err(|error| persistence_error("session persistence listing failed", error))?
            .into_iter()
            .find(|snapshot| snapshot.header.id == *session_id)
            .ok_or_else(|| SessionQueryError::not_found(session_id))?;
        optional_throw(signal)?;
        let loaded = read_cold_session_log(
            persistence.as_ref() as &dyn SessionColdPersistence,
            session_id,
            signal,
        )
        .await
        .map_err(|error| {
            persistence_error(
                &format!("failed to read stored session \"{session_id}\""),
                error,
            )
        })?;
        optional_throw(signal)?;
        if let Some(live) = self.live.get(session_id) {
            return Ok(LogicalSession {
                header: live.header,
                inherited_event_count: live.inherited_event_count,
                events: live.events,
            });
        }
        assert_session_headers_compatible(&loaded.header, &listed.header)?;
        Ok(LogicalSession {
            header: loaded.header,
            inherited_event_count: loaded.inherited_event_count,
            events: loaded.events,
        })
    }

    /// Project unique logical sources in first-occurrence order, isolating
    /// per-session operational failures while cancellation rejects the batch.
    /// Persisted inspections are bounded by the configured worker count; the
    /// synchronous projector runs after its source resolves and owns every
    /// retained value.
    pub async fn project_many<Value, F>(
        &self,
        session_ids: &[SessionId],
        project: F,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<Vec<Result<(SessionId, Value), (SessionId, SessionQueryError)>>>
    where
        Value: Send,
        F: Fn(&LogicalSession) -> Result<Value, SessionQueryError> + Send + Sync,
    {
        let mut unique = Vec::new();
        let mut seen = HashSet::new();
        for id in session_ids {
            if seen.insert(id.clone()) {
                unique.push(id.clone());
            }
        }
        optional_throw(signal)?;
        let loaded: Vec<(SessionId, SessionQueryResult<LogicalSession>)> =
            futures::stream::iter(unique)
                .map(|id| async move {
                    let result = self.load(&id, signal).await;
                    (id, result)
                })
                .buffer_unordered(self.persisted_read_concurrency)
                .collect()
                .await;
        // Loading may complete out of order; index it and project in the
        // contract-visible first-occurrence request order.
        let mut by_id = HashMap::new();
        for (id, result) in loaded {
            by_id.insert(id, result);
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for id in session_ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            optional_throw(signal)?;
            match by_id.remove(id) {
                Some(Ok(source)) => match project(&source) {
                    Ok(value) => out.push(Ok((id.clone(), value))),
                    Err(error) => out.push(Err((id.clone(), error))),
                },
                Some(Err(error)) => out.push(Err((id.clone(), error))),
                None => out.push(Err((id.clone(), SessionQueryError::not_found(id)))),
            }
        }
        Ok(out)
    }
}
