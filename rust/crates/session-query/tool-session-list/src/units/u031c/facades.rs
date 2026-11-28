//! Narrow integration facades for services owned by other migration units.
//!
//! These traits deliberately expose only the reads this unit performs. The
//! integration pass binds them to the real Workspace registry, live-Session
//! registry/projections, Session query engine, and projection cache. They are
//! local facades because those crates are still migration-owned elsewhere;
//! each trait documents the exact TypeScript method it represents.

use std::collections::HashSet;
use std::sync::Arc;

use dsh_core::ids::{SessionId, WorkspaceId};
use dsh_core::session_header::SessionHeader;
use dsh_prelude::{anyhow, async_trait};
use tokio_util::sync::CancellationToken;

/// One Workspace row in the registry's authoritative order.
///
/// `created_at` and `updated_at` are already ISO 8601 strings in the durable
/// Workspace record; unlike Session timestamps they are not reformatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceListRecord {
    pub id: WorkspaceId,
    pub title: String,
    pub path: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Workspace registry seam.
///
/// INTEGRATION POINT (`dsh-workspace-workspace`): implement over the real
/// `WorkspaceRegistry` service:
///
/// - `list_workspaces` maps each value of `registry.list()` in exact registry
///   order, including empty workspaces.
/// - `workspace_session_headers` maps `registry.get(id)` and then
///   `workspace.getSessionHeaders()`; `None` must mean only that the Workspace
///   is not registered.
/// - `archived_session_ids` maps `registry.archivedSessionIds` at the instant
///   of the call.
pub trait WorkspaceRegistryFacade: Send + Sync {
    /// Read the complete authoritative Workspace order, including empty rows.
    /// Registry invariant failures propagate unchanged, as in the oracle.
    fn list_workspaces(&self) -> anyhow::Result<Vec<WorkspaceListRecord>>;

    /// Read indexed member headers for one registered Workspace, or `None`
    /// when the Workspace ID is not registered. Index/entity failures
    /// propagate unchanged rather than being mistaken for an unknown ID.
    fn workspace_session_headers(
        &self,
        id: &WorkspaceId,
    ) -> anyhow::Result<Option<Vec<SessionHeader>>>;

    /// Current archived Session identities. The oracle copies these into a
    /// `Set` before scanning headers.
    fn archived_session_ids(&self) -> anyhow::Result<HashSet<SessionId>>;
}

/// Metadata read for one live or prepared Session.
///
/// This corresponds to the two synchronous reads in the oracle:
/// `sessionProjections.snapshot(session, ['title']).values.title` and
/// `sessionQuery.getListMetadata(session).lastPromptAt`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveListMetadata {
    /// Current title projection value. JavaScript `undefined` and `null` are
    /// both represented as `None` because both become wire `null`.
    pub title: Option<String>,
    /// Latest human-authored prompt time in Unix epoch milliseconds. The
    /// projection contract is JavaScript `number`; values are integers in a
    /// well-formed log, but the cached wire schema does not narrow them
    /// further.
    pub last_prompt_at: Option<f64>,
}

/// Live Session metadata seam.
///
/// INTEGRATION POINT (`dsh-core-session`, `dsh-session-query-session-query`,
/// and `dsh-session-session-projection`): implement this as one synchronous
/// lookup-and-read adapter. First evaluate `ctx.sessions.get(header.id)`;
/// return `None` for a cold Session. For a live/prepared Session read the
/// title projection and `sessionQuery.getListMetadata(session)` for exactly
/// that object. Do not activate an Agent or open a cold event log.
pub trait LiveSessionMetadataFacade: Send + Sync {
    /// Read live metadata when the Session is currently live or prepared.
    /// Projection computation/validation failures propagate unchanged; only
    /// absence of a live object is represented as `None`.
    fn live_list_metadata(&self, id: &SessionId) -> anyhow::Result<Option<LiveListMetadata>>;
}

/// The `sessionListMetadata` projection values relevant to listing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionListMetadata {
    /// Whether the Session has no turn. The listing tools do not read this
    /// field, but it is part of the projection row and retained so integrators
    /// can pass the row through losslessly.
    pub blank: bool,
    /// Latest human-authored prompt time in Unix epoch milliseconds. The
    /// projection contract is JavaScript `number`; values are integers in a
    /// well-formed log, but the cached wire schema does not narrow them
    /// further.
    pub last_prompt_at: Option<f64>,
}

/// Projection-cache values selected by the listing reader.
///
/// A returned value means the cache produced a usable snapshot for at least
/// one requested row. Missing individual fields mean their projection rows are
/// unavailable, not that their wire value differs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CachedListSnapshot {
    /// Cached title projection value (`None` covers missing, `null`, and a
    /// title projection genuinely set to null; all render identically here).
    pub title: Option<String>,
    /// Cached session-list metadata row.
    pub session_list_metadata: Option<SessionListMetadata>,
}

/// Cold projection-cache seam.
///
/// INTEGRATION POINT (`dsh-session-session-projection-cache`): implement over
/// the optional `sessionProjectionCache` service. `cached_snapshot` must call
/// `cachedSnapshot(header, ['title', 'sessionListMetadata'])` including its
/// current-lifecycle identity checks. `cached_predecessor_title` must call
/// `cachedPredecessorTitle(header)` and expose only its title hint. Neither
/// method may open or replay the Session event log.
pub trait SessionProjectionCacheFacade: Send + Sync {
    /// Read selected current-format cached rows for one authoritative header.
    fn cached_snapshot(&self, header: &SessionHeader)
    -> anyhow::Result<Option<CachedListSnapshot>>;

    /// Read only a predecessor checkpoint's title hint for one authoritative
    /// header. Activity metadata is deliberately not exposed by this path.
    fn cached_predecessor_title(
        &self,
        header: &SessionHeader,
    ) -> anyhow::Result<Option<CachedListSnapshot>>;
}

/// Session corpus enumeration seam.
///
/// INTEGRATION POINT (`dsh-session-query-session-query`): implement over
/// `sessionQuery.listSessions(signal)` and return each record's cloned
/// `header`. The token must be the exact caller cancellation token, preserving
/// the oracle's cancellation point after enumeration as well as cancellation
/// inside persistence listing. No implementation may open session logs solely
/// to produce these headers.
#[async_trait]
pub trait SessionQueryFacade: Send + Sync {
    /// Enumerate the complete live-preferred logical Session corpus.
    async fn list_sessions(&self, signal: CancellationToken) -> anyhow::Result<Vec<SessionHeader>>;
}

/// Immutable service bundle consumed by the pure listing implementation.
#[derive(Clone)]
pub struct SessionListServices {
    /// Authoritative Workspace order, membership index, and archive set.
    pub workspace_registry: Arc<dyn WorkspaceRegistryFacade>,
    /// Corpus header enumeration for unscoped Session listings.
    pub session_query: Arc<dyn SessionQueryFacade>,
    /// Live Session projection/metadata lookup.
    pub live_sessions: Arc<dyn LiveSessionMetadataFacade>,
    /// Optional cold projection cache. In the TypeScript composition this is
    /// read through `ctx.get('sessionProjectionCache')`, so absence is a
    /// supported configuration rather than a load error.
    pub projection_cache: Option<Arc<dyn SessionProjectionCacheFacade>>,
}
