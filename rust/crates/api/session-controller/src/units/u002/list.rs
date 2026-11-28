//! Cold-safe Session list projection and authorized bounded search.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::wire::{
    SESSION_SEARCH_RESULT_LIMIT, SESSION_SEARCH_SNIPPET_MAX_CODE_POINTS, SessionFormatStatus,
    SessionId, SessionProjectionHints, SessionSearchItem, SessionSearchValue, SessionSummary,
    SessionWireHeader,
};
use dsh_prelude::async_trait;
use std::collections::HashSet;

const SEARCH_PROVIDER_CALL_LIMIT: usize = 100;
const SESSION_SEARCH_QUERY_MAX_CHARS: usize = 500;

/// Return the longest prefix containing at most `maximum` Unicode code points.
pub fn truncate_unicode_code_points(value: &str, maximum: usize) -> String {
    value.chars().take(maximum).collect()
}

/// Validate the browser-supplied literal query exactly as the Host endpoint does.
pub fn normalize_search_query(query: &str) -> RemoteResult<String> {
    let normalized = query.trim();
    if normalized.is_empty() {
        return Err(RemoteError::bad_request(
            "session search query must not be empty",
        ));
    }
    if normalized.encode_utf16().count() > SESSION_SEARCH_QUERY_MAX_CHARS {
        return Err(RemoteError::bad_request(format!(
            "session search query must contain at most {SESSION_SEARCH_QUERY_MAX_CHARS} UTF-16 code units"
        )));
    }
    if normalized.contains('\0') {
        return Err(RemoteError::bad_request(
            "session search query must not contain NUL",
        ));
    }
    Ok(normalized.to_owned())
}

/// Cold Session persistence record used for list rows.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecord {
    pub header: SessionWireHeader,
    pub format_status: Option<SessionFormatStatus>,
    pub projections: Option<SessionProjectionHints>,
    pub last_prompt_at: Option<i64>,
    pub blank: Option<bool>,
}

/// One provider search hit after its own backend match selection.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSearchHit {
    pub header: SessionWireHeader,
    pub best_match_session_id: SessionId,
    pub best_match_surface: String,
    pub best_match_type: String,
    pub best_match_snippet: String,
}

/// One provider page.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSearchPage {
    pub items: Vec<SessionSearchHit>,
    pub next_cursor: Option<String>,
}

/// Errors surfaced by the Session query provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionQueryFailure {
    pub code: String,
    pub message: String,
}

impl SessionQueryFailure {
    pub fn invalid_limit(message: impl Into<String>) -> Self {
        Self {
            code: "SESSION_QUERY_INVALID_LIMIT".to_owned(),
            message: message.into(),
        }
    }

    pub fn stale_cursor(message: impl Into<String>) -> Self {
        Self {
            code: "SESSION_QUERY_STALE_CURSOR".to_owned(),
            message: message.into(),
        }
    }

    pub fn aborted(message: impl Into<String>) -> Self {
        Self {
            code: "SESSION_QUERY_ABORTED".to_owned(),
            message: message.into(),
        }
    }
}

/// Narrow query seam consumed by list/search. The Session Query Rust unit owns
/// the production implementation; this facade fixes the exact contract needed
/// here without activating Sessions.
#[async_trait]
pub trait SessionQueryFacade: Send + Sync {
    async fn list_sessions(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<SessionRecord>, SessionQueryFailure>;
    async fn search_sessions(
        &self,
        query: &str,
        limit: usize,
        cursor: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<SessionSearchPage, SessionQueryFailure>;
}

/// Live list facts sampled atomically by the Session/query/projection owner.
/// The adapter must keep metadata and sequenced projection hints from one
/// logical cell, matching the oracle's consistency invariant.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSessionListFacts {
    pub header: SessionWireHeader,
    pub agent_available: bool,
    pub running: bool,
    pub blank: bool,
    pub last_prompt_at: Option<i64>,
    pub projections: Option<SessionProjectionHints>,
}

/// Runtime seam for list rows beyond cold enumeration.
pub trait SessionListRuntimeFacade: Send + Sync {
    /// Facts for an attached Session, or `None` when the record is cold.
    fn live_facts(&self, session_id: &str) -> Option<LiveSessionListFacts>;
    /// Cached projection hints for a cold header. Failure to load the column is
    /// contained by the adapter and represented as `None`, never as a missing row.
    fn cold_projection_hints(&self, header: &SessionWireHeader) -> Option<SessionProjectionHints>;
}

/// Registration seam for the host-wide image-intake projection. The actual
/// projection registry is owned by another unit; this controller initializes
/// exactly one constant-size projection before serving dependent operations.
#[async_trait]
pub trait ImageLimitsProjectionRegistration: Send + Sync {
    async fn register_image_limits_projection(&self) -> Result<(), String>;
}

/// Owns list projection initialization, bounded cold summaries, and authorized search.
pub struct ApiSessionList {
    work_slice_ms: u64,
}

impl ApiSessionList {
    pub fn new(work_slice_ms: u64) -> Self {
        Self {
            work_slice_ms: work_slice_ms.max(1),
        }
    }

    /// Acquire projection readers before exposing dependent operations.
    pub async fn initialize(
        &self,
        registration: &dyn ImageLimitsProjectionRegistration,
    ) -> RemoteResult<()> {
        registration
            .register_image_limits_projection()
            .await
            .map_err(RemoteError::internal)
    }

    /// Build one current attached-Session summary from atomically sampled facts.
    pub fn summary_for_live(&self, facts: &LiveSessionListFacts) -> SessionSummary {
        let header = &facts.header;
        SessionSummary {
            session_id: header.id.clone(),
            updated_at: updated_at(header.created_at, facts.last_prompt_at),
            agent_available: facts.agent_available,
            format_status: Some(SessionFormatStatus::Current),
            running: facts.running,
            blank: facts.blank,
            parent_session_id: header.parent_session.clone(),
            origin: header.origin,
            cwd: header.cwd.clone(),
            projections: facts.projections.clone(),
        }
    }

    /// Read every visible attached and persisted Session without activating an Agent.
    pub async fn list(
        &self,
        provider: &dyn SessionQueryFacade,
        runtime: &dyn SessionListRuntimeFacade,
        cancel: &CancellationToken,
    ) -> RemoteResult<Vec<SessionSummary>> {
        cancel.check()?;
        let records = provider.list_sessions(cancel).await.map_err(|error| {
            if cancel.is_cancelled() || error.code == "SESSION_QUERY_ABORTED" {
                RemoteError::cancelled("session list was aborted")
            } else {
                RemoteError::internal(format!("session list failed: {}", error.message))
            }
        })?;
        cancel.check()?;
        let mut items = Vec::new();
        let mut cold = Vec::new();
        let slice = std::time::Duration::from_millis(self.work_slice_ms);
        let mut yield_deadline = std::time::Instant::now() + slice;
        for record in records {
            cancel.check()?;
            if let Some(live) = runtime.live_facts(&record.header.id) {
                items.push(self.summary_for_live(&live));
            } else if record.header.cwd.is_some() {
                cold.push(record);
            }
            if std::time::Instant::now() >= yield_deadline {
                dsh_prelude::tokio::task::yield_now().await;
                cancel.check()?;
                yield_deadline = std::time::Instant::now() + slice;
            }
        }
        for mut record in cold {
            cancel.check()?;
            if record.projections.is_none() {
                record.projections = runtime.cold_projection_hints(&record.header);
            }
            items.push(summarize_cold(&record));
            if std::time::Instant::now() >= yield_deadline {
                dsh_prelude::tokio::task::yield_now().await;
                cancel.check()?;
                yield_deadline = std::time::Instant::now() + slice;
            }
        }
        cancel.check()?;
        sort_summaries_by_activity(&mut items);
        Ok(items)
    }
}

/// Search current visible message content without activating any matching Session.
///
/// The algorithm preserves the oracle's authorization rule: the visible-session
/// list is loaded first, provider hits are accepted only when their best match
/// is in that visible set, on the current surface, and in a user/assistant
/// message. Provider continuation loops, oversized pages, stale cursors, and
/// excessive call counts fail loudly instead of producing unbounded work.
pub async fn search_visible_sessions(
    provider: &dyn SessionQueryFacade,
    query: &str,
    cancel: &CancellationToken,
) -> RemoteResult<SessionSearchValue> {
    let normalized_query = normalize_search_query(query)?;
    cancel.check()?;
    let visible = provider
        .list_sessions(cancel)
        .await
        .map_err(|error| map_search_error(error, cancel))?;
    cancel.check()?;
    let visible_ids: HashSet<_> = visible
        .iter()
        .filter(|record| record.header.cwd.is_some())
        .map(|record| record.header.id.clone())
        .collect();
    if visible_ids.is_empty() {
        return Ok(SessionSearchValue {
            items: Vec::new(),
            has_more: false,
        });
    }
    let mut authorized = Vec::<SessionSearchItem>::new();
    let mut accepted_ids = HashSet::<SessionId>::new();
    let mut seen_cursors = HashSet::<String>::new();
    let mut cursor: Option<String> = None;
    let mut provider_calls = 0usize;
    let mut page_limit = SESSION_SEARCH_RESULT_LIMIT;
    while authorized.len() <= SESSION_SEARCH_RESULT_LIMIT {
        cancel.check()?;
        if provider_calls >= SEARCH_PROVIDER_CALL_LIMIT {
            return Err(RemoteError::internal(format!(
                "session search failed: session search provider exceeded the {SEARCH_PROVIDER_CALL_LIMIT}-call work budget"
            )));
        }
        provider_calls += 1;
        let requested_cursor = cursor.clone();
        let requested_limit = page_limit;
        let page = match provider
            .search_sessions(
                &normalized_query,
                requested_limit,
                requested_cursor.as_deref(),
                cancel,
            )
            .await
        {
            Ok(page) => page,
            Err(error) => {
                cancel.check()?;
                if requested_cursor.is_none()
                    && error.code == "SESSION_QUERY_INVALID_LIMIT"
                    && requested_limit > 1
                {
                    page_limit = (requested_limit / 2).max(1);
                    continue;
                }
                if requested_cursor.is_some() && error.code == "SESSION_QUERY_STALE_CURSOR" {
                    authorized.clear();
                    accepted_ids.clear();
                    seen_cursors.clear();
                    cursor = None;
                    continue;
                }
                return Err(map_search_error(error, cancel));
            }
        };
        if page.items.len() > requested_limit {
            return Err(RemoteError::internal(format!(
                "session search failed: session search provider returned {} items; maximum is {}",
                page.items.len(),
                requested_limit
            )));
        }
        for hit in page.items {
            if authorized.len() > SESSION_SEARCH_RESULT_LIMIT {
                continue;
            }
            if !visible_ids.contains(&hit.header.id)
                || hit.best_match_session_id != hit.header.id
                || hit.best_match_surface != "current"
                || !matches!(
                    hit.best_match_type.as_str(),
                    "user/message" | "assistant/message"
                )
                || accepted_ids.contains(&hit.header.id)
            {
                continue;
            }
            accepted_ids.insert(hit.header.id.clone());
            authorized.push(SessionSearchItem {
                session_id: hit.header.id,
                snippet: truncate_unicode_code_points(
                    &hit.best_match_snippet,
                    SESSION_SEARCH_SNIPPET_MAX_CODE_POINTS,
                ),
            });
        }
        if let Some(next) = &page.next_cursor {
            if !seen_cursors.insert(next.clone()) {
                return Err(RemoteError::internal(
                    "session search failed: session search provider repeated a continuation cursor",
                ));
            }
        }
        if authorized.len() > SESSION_SEARCH_RESULT_LIMIT || page.next_cursor.is_none() {
            break;
        }
        cursor = page.next_cursor;
    }
    Ok(SessionSearchValue {
        items: authorized
            .iter()
            .take(SESSION_SEARCH_RESULT_LIMIT)
            .cloned()
            .collect(),
        has_more: authorized.len() > SESSION_SEARCH_RESULT_LIMIT,
    })
}

fn map_search_error(error: SessionQueryFailure, cancel: &CancellationToken) -> RemoteError {
    if cancel.is_cancelled() || error.code == "SESSION_QUERY_ABORTED" {
        return RemoteError::cancelled("session search was aborted");
    }
    RemoteError::internal(format!("session search failed: {}", error.message))
}

/// Compute the list timestamp from creation and last user prompt activity.
pub fn updated_at(header_created_at: i64, last_prompt_at: Option<i64>) -> i64 {
    header_created_at.max(last_prompt_at.unwrap_or(0))
}

/// Apply the Remote list ordering invariant.
pub fn sort_summaries_by_activity(items: &mut [SessionSummary]) {
    items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
}

/// Construct one cold summary without activating an Agent. Missing projection
/// metadata leaves the row visible and non-blank as in the TypeScript oracle.
pub fn summarize_cold(record: &SessionRecord) -> SessionSummary {
    let header = &record.header;
    SessionSummary {
        session_id: header.id.clone(),
        updated_at: updated_at(header.created_at, record.last_prompt_at),
        agent_available: false,
        format_status: record.format_status,
        running: false,
        blank: record.blank.unwrap_or(false),
        parent_session_id: header.parent_session.clone(),
        origin: header.origin,
        cwd: header.cwd.clone(),
        projections: record.projections.clone(),
    }
}
