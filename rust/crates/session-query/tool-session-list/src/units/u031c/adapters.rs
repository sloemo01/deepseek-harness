//! Concrete adapters from session-projection services to this unit's narrow
//! cold projection-cache port.

use std::collections::HashSet;
use std::sync::Arc;

use dsh_core::session_header::SessionHeader;
use dsh_prelude::serde_json::Value;
use dsh_session_session_projection::units::u038a::{ProjectionCheckpointRow, SessionProjectionRegistry};
use dsh_session_session_projection_cache::units::u031c::{
    CacheKvTable, LifecycleIdentity, SessionProjectionCache,
};

use super::facades::{CachedListSnapshot, SessionListMetadata, SessionProjectionCacheFacade};

/// Cold projection-cache facade backed by the real persisted checkpoint cache
/// and the live projection registry that owns each row's wire view. The cache
/// remains zero-I/O: this adapter never opens or replays a Session log.
pub struct RegistryProjectionCache<T: CacheKvTable> {
    cache: Arc<SessionProjectionCache<T>>,
    projections: Arc<SessionProjectionRegistry>,
}

impl<T: CacheKvTable> RegistryProjectionCache<T> {
    pub fn new(
        cache: Arc<SessionProjectionCache<T>>,
        projections: Arc<SessionProjectionRegistry>,
    ) -> Self {
        Self { cache, projections }
    }

    fn lifecycle(header: &SessionHeader) -> LifecycleIdentity {
        LifecycleIdentity {
            format_version: u64::from(header.version),
            created_at: header.created_at,
            cwd: header.cwd.clone(),
            is_seeded: header.is_seeded,
        }
    }

    fn view_of(
        projections: &SessionProjectionRegistry,
    ) -> impl Fn(&str, &dsh_session_session_projection_cache::units::u031c::CacheCheckpointRow) -> Option<Value> + '_ {
        move |key, row| {
            projections.view_checkpoint_row(
                key,
                &ProjectionCheckpointRow {
                    ver: row.ver,
                    seq: row.seq,
                    val: row.val.clone(),
                },
            )
        }
    }

    fn list_snapshot_values(values: &std::collections::HashMap<String, Value>) -> CachedListSnapshot {
        CachedListSnapshot {
            title: values
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned),
            session_list_metadata: values.get("sessionListMetadata").and_then(|metadata| {
                let object = metadata.as_object()?;
                Some(SessionListMetadata {
                    blank: object.get("blank").and_then(Value::as_bool).unwrap_or(false),
                    last_prompt_at: object.get("lastPromptAt").and_then(Value::as_f64),
                })
            }),
        }
    }
}

impl<T: CacheKvTable> SessionProjectionCacheFacade for RegistryProjectionCache<T> {
    fn cached_snapshot(
        &self,
        header: &SessionHeader,
    ) -> dsh_prelude::anyhow::Result<Option<CachedListSnapshot>> {
        let mut keys = HashSet::new();
        keys.insert("title".to_owned());
        keys.insert("sessionListMetadata".to_owned());
        let snapshot = self.cache.cached_snapshot(
            header.id.as_str(),
            &Self::lifecycle(header),
            Some(&keys),
            &Self::view_of(&self.projections),
        );
        Ok(snapshot.map(|snapshot| Self::list_snapshot_values(&snapshot.values)))
    }

    fn cached_predecessor_title(
        &self,
        header: &SessionHeader,
    ) -> dsh_prelude::anyhow::Result<Option<CachedListSnapshot>> {
        let snapshot = self.cache.cached_predecessor_title(
            header.id.as_str(),
            &Self::lifecycle(header),
            &Self::view_of(&self.projections),
        );
        Ok(snapshot.map(|snapshot| CachedListSnapshot {
            title: snapshot
                .values
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned),
            session_list_metadata: None,
        }))
    }
}

/// Live metadata facade backed by the core live-Session registry and the real
/// projection registry. Cold sessions are absent from the core store and
/// therefore return `None` without opening their durable logs.
pub struct CoreLiveSessionMetadata {
    sessions: dsh_core_session::units::u023a::SessionStore,
    projections: Arc<SessionProjectionRegistry>,
}

impl CoreLiveSessionMetadata {
    pub fn new(
        sessions: dsh_core_session::units::u023a::SessionStore,
        projections: Arc<SessionProjectionRegistry>,
    ) -> Self {
        Self {
            sessions,
            projections,
        }
    }
}

impl super::facades::LiveSessionMetadataFacade for CoreLiveSessionMetadata {
    fn live_list_metadata(
        &self,
        id: &dsh_core::ids::SessionId,
    ) -> dsh_prelude::anyhow::Result<Option<super::facades::LiveListMetadata>> {
        let Some(session) = self.sessions.get(id) else {
            return Ok(None);
        };
        let mut keys = HashSet::new();
        keys.insert("title".to_owned());
        let title = self
            .projections
            .snapshot(&session, Some(&keys))
            .values
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let events: Vec<_> = session
            .events()
            .iter()
            .map(dsh_session_query_session_query::units::u026b::query_session_event)
            .collect();
        let metadata = dsh_session_query_session_query::units::u026b::fold_session_list_metadata(
            &events,
        );
        Ok(Some(super::facades::LiveListMetadata {
            title,
            last_prompt_at: metadata.last_prompt_at.map(|time| time as f64),
        }))
    }
}
