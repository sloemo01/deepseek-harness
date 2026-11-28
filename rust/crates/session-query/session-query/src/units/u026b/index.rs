//! Unified live-preferred session query service.

use std::sync::Arc;

use serde_json::Value;

use super::config::{
    CancellationToken, Config, SessionQueryError, SessionQueryErrorCode, SessionQueryResult,
    validate_config,
};
use super::corpus::{LiveSessionStore, SessionCorpus, SessionQueryPersistence};
use super::cursor::SessionSearchCursor;
use super::documents::{build_session_event_records, build_session_event_search_documents};
use super::filters::{
    compile_session_text_filter, filter_session_event_documents, filter_session_results,
    materialize_session_event_result_filters, materialize_session_result_filters,
    text_filter_matches,
};
use super::observation::{SessionObservation, SessionObservationReader};
use super::tracing as trace;
use super::types::*;

/// Advance blankness and human-prompt recency without retaining history.
pub fn apply_session_list_metadata(
    state: SessionListMetadata,
    event: &SessionEvent,
) -> SessionListMetadata {
    let blank = state.blank && event.event_type != "turn/start";
    let last_prompt_at = if event.event_type == "user/message"
        && event
            .data
            .get("source")
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str)
            == Some("user")
    {
        Some(event.time)
    } else {
        state.last_prompt_at
    };
    SessionListMetadata {
        blank,
        last_prompt_at,
    }
}

/// Fold blankness and latest human-authored prompt time over one exact log
/// snapshot. The empty log starts blank and without prompt activity.
pub fn fold_session_list_metadata(events: &[SessionEvent]) -> SessionListMetadata {
    let mut state = SessionListMetadata {
        blank: true,
        last_prompt_at: None,
    };
    for event in events {
        state = apply_session_list_metadata(state, event);
    }
    state
}

/// Fold the latest log-backed title, last-wins.
pub fn fold_session_title(events: &[SessionEvent]) -> Option<SessionTitleSnapshot> {
    events
        .iter()
        .filter(|event| event.event_type == "session/title")
        .last()
        .and_then(|event| {
            Some(SessionTitleSnapshot {
                title: event.data.get("title").and_then(Value::as_str)?.to_owned(),
                message_seqs: event
                    .data
                    .get("messageSeqs")
                    .and_then(Value::as_array)
                    .map(|seqs| seqs.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default(),
                source: serde_json::from_value(event.data.get("source")?.clone()).ok()?,
                event_seq: event.seq,
                updated_at: event.time,
            })
        })
}

fn invalid_query(message: impl Into<String>, code: SessionQueryErrorCode) -> SessionQueryError {
    SessionQueryError::new(message, code)
}

fn validate_query(query: &str) -> SessionQueryResult<String> {
    let needle = compile_session_text_filter(query).map_err(|_| {
        invalid_query(
            "session search query must contain non-whitespace text",
            SessionQueryErrorCode::InvalidQuery,
        )
    })?;
    Ok(needle)
}

fn validate_limit(limit: Option<u64>) -> usize {
    limit.unwrap_or(50).min(500) as usize
}

fn cursor_offset(cursor: Option<&SessionSearchCursor>) -> SessionQueryResult<usize> {
    match cursor {
        None => Ok(0),
        Some(cursor) => cursor.as_str().parse::<usize>().map_err(|_| {
            invalid_query(
                "session search cursor is invalid",
                SessionQueryErrorCode::InvalidCursor,
            )
        }),
    }
}

fn snippet(text: &str, needle: &str) -> String {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let hay = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some(pos) = normalized.find(needle) else {
        return hay.chars().take(240).collect();
    };
    let start = pos.saturating_sub(80);
    let end = (pos + needle.len() + 160).min(hay.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(&hay[start..end]);
    if end < hay.len() {
        out.push('…');
    }
    out.chars().take(240).collect()
}

fn page_hits(
    documents: Vec<SessionEventSearchDocument>,
    needle: &str,
    limit: usize,
    offset: usize,
) -> (Vec<SessionEventSearchHit>, Option<SessionSearchCursor>) {
    let mut hits = Vec::new();
    for document in documents.into_iter().skip(offset) {
        if hits.len() >= limit {
            break;
        }
        if text_filter_matches(needle, &document.text) {
            hits.push(SessionEventSearchHit {
                snippet: snippet(&document.text, needle),
                record: document.record,
            });
        }
    }
    let next = if hits.len() == limit {
        Some(SessionSearchCursor::new((offset + hits.len()).to_string()))
    } else {
        None
    };
    (hits, next)
}

/// Unified backend-independent exact-read service plus a deterministic scan
/// implementation of the search contract.  SQLite/full-text backends can reuse
/// every validation and projection rule while replacing only ranking/index I/O.
pub struct SessionQueryEngine {
    corpus: SessionCorpus,
    observations: SessionObservationReader,
    read_window_max: u64,
}

impl SessionQueryEngine {
    pub fn new(
        live: Arc<dyn LiveSessionStore>,
        persistence: Option<Arc<dyn SessionQueryPersistence>>,
        config: Config,
    ) -> SessionQueryResult<Self> {
        let (read_window_max, concurrency, cache) = validate_config(config)?;
        Ok(Self {
            corpus: SessionCorpus::new(live.clone(), persistence.clone(), concurrency),
            observations: SessionObservationReader::new(live, persistence, cache),
            read_window_max,
        })
    }

    pub async fn observe_session(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionObservation> {
        self.observations.read(session_id, signal).await
    }

    pub async fn list_sessions(
        &self,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<Vec<SessionRecord>> {
        self.corpus.list_sessions(signal).await
    }

    pub async fn read_session(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionLogSnapshot> {
        let loaded = self.corpus.load(session_id, signal).await?;
        Ok(SessionLogSnapshot {
            session: loaded.header,
            inherited_event_count: loaded.inherited_event_count,
            events: loaded.events,
        })
    }

    pub async fn filter_sessions(
        &self,
        filters: &[SessionResultFilter],
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<Vec<SessionRecord>> {
        let filters = materialize_session_result_filters(filters)?;
        filter_session_results(&self.corpus.list_sessions(signal).await?, &filters)
    }

    pub async fn read_title_snapshot(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionTitleObservation> {
        let loaded = self.corpus.load(session_id, signal).await?;
        Ok(SessionTitleObservation {
            session: loaded.header,
            title: fold_session_title(&loaded.events),
        })
    }

    pub async fn list_events(
        &self,
        session_id: &SessionId,
    ) -> SessionQueryResult<Vec<SessionEventRecord>> {
        let loaded = self.corpus.load(session_id, None).await?;
        build_session_event_records(session_id, &loaded.events)
    }

    pub async fn filter_events(
        &self,
        session_id: &SessionId,
        filters: &[SessionEventResultFilter],
    ) -> SessionQueryResult<Vec<SessionEventSearchDocument>> {
        let filters = materialize_session_event_result_filters(filters)?;
        let loaded = self.corpus.load(session_id, None).await?;
        let documents = build_session_event_search_documents(session_id, &loaded.events)?;
        filter_session_event_documents(&documents, &filters)
    }

    pub async fn read_surface(
        &self,
        session_id: &SessionId,
    ) -> SessionQueryResult<SessionSurfaceSnapshot> {
        let loaded = self.corpus.load(session_id, None).await?;
        Ok(SessionSurfaceSnapshot {
            captured_through_seq: loaded.events.last().map(|event| event.seq),
            session: loaded.header,
            inherited_event_count: loaded.inherited_event_count,
            events: trace::current_surface_events(session_id, &loaded.events)?,
        })
    }

    pub async fn trace_session(
        &self,
        session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionLineageTrace> {
        let records = self.corpus.list_sessions(signal).await?;
        trace::trace_session(&records, session_id)
    }

    pub async fn trace_event(
        &self,
        request: &SessionEventTraceRequest,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionEventTraceObservation> {
        let loaded = self.corpus.load(&request.session_id, signal).await?;
        Ok(SessionEventTraceObservation {
            session: loaded.header,
            trace: trace::trace_event(&request.session_id, &loaded.events, request.seq)?,
        })
    }

    fn read_window(&self, name: &str, value: Option<u64>) -> SessionQueryResult<u64> {
        let value = value.unwrap_or(0);
        if value > self.read_window_max {
            return Err(SessionQueryError::new(
                format!(
                    "{name} must be an integer between 0 and {}",
                    self.read_window_max
                ),
                SessionQueryErrorCode::InvalidWindow,
            ));
        }
        Ok(value)
    }

    pub async fn read_event(
        &self,
        request: &SessionEventReadRequest,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionEventWindow> {
        let before = self.read_window("before", request.before)?;
        let after = self.read_window("after", request.after)?;
        let loaded = self.corpus.load(&request.session_id, signal).await?;
        let target = loaded
            .events
            .get(request.seq as usize)
            .filter(|event| event.seq == request.seq)
            .cloned()
            .ok_or_else(|| {
                SessionQueryError::new(
                    format!(
                        "session \"{}\" has no event at seq {}",
                        request.session_id, request.seq
                    ),
                    SessionQueryErrorCode::EventNotFound,
                )
            })?;
        let start = (request.seq - before as i64).max(0) as usize;
        let end =
            ((request.seq + after as i64) as usize).min(loaded.events.len().saturating_sub(1));
        Ok(SessionEventWindow {
            session: loaded.header,
            inherited_event_count: loaded.inherited_event_count,
            target,
            events: loaded.events[start..=end].to_vec(),
            start_seq: start as i64,
            end_seq: end as i64,
        })
    }

    /// Scan events within one logical session using the same literal semantics
    /// as metadata filters.  Results retain ascending seq order.
    pub async fn search_events(
        &self,
        request: &SessionEventSearchRequest,
        _signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionEventSearchPage> {
        let needle = validate_query(&request.query)?;
        let offset = cursor_offset(request.cursor.as_ref())?;
        let limit = validate_limit(request.limit);
        let loaded = self.corpus.load(&request.session_id, None).await?;
        let documents = build_session_event_search_documents(&request.session_id, &loaded.events)?;
        let filtered = filter_session_event_documents(&documents, &request.filters)?;
        let (items, next_cursor) = page_hits(filtered, &needle, limit, offset);
        Ok(SessionEventSearchPage {
            session: loaded.header,
            items,
            next_cursor,
        })
    }

    /// Search the live-preferred logical corpus and group by session.  The scan
    /// ranks sessions deterministically by their first strongest matching event;
    /// backend implementations may substitute FTS relevance without changing
    /// request validation, filtering, snippets, or pagination semantics.
    pub async fn search_sessions(
        &self,
        request: &SessionSearchRequest,
        signal: Option<&CancellationToken>,
    ) -> SessionQueryResult<SessionSearchPage<SessionSearchHit>> {
        let needle = validate_query(&request.query)?;
        let offset = cursor_offset(request.cursor.as_ref())?;
        let limit = validate_limit(request.limit);
        let sessions = filter_session_results(
            &self.corpus.list_sessions(signal).await?,
            &request.session_filters,
        )?;
        let mut hits = Vec::new();
        for record in sessions {
            let Ok(loaded) = self.corpus.load(&record.header.id, signal).await else {
                continue;
            };
            let documents =
                build_session_event_search_documents(&record.header.id, &loaded.events)?;
            let filtered = filter_session_event_documents(&documents, &request.event_filters)?;
            if let Some(best) = filtered
                .into_iter()
                .find(|document| text_filter_matches(&needle, &document.text))
            {
                hits.push(SessionSearchHit {
                    record,
                    best_match: SessionEventSearchHit {
                        snippet: snippet(&best.text, &needle),
                        record: best.record,
                    },
                });
            }
        }
        let items: Vec<_> = hits.iter().skip(offset).take(limit).cloned().collect();
        let next_cursor = (offset + items.len() < hits.len())
            .then(|| SessionSearchCursor::new((offset + items.len()).to_string()));
        Ok(SessionSearchPage { items, next_cursor })
    }
}
