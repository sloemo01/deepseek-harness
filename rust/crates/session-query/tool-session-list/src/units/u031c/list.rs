//! Header-only selection and cached metadata for the read-only listing tools.
//!
//! Rust migration of `packages/session-query/tool-session-list/src/list.ts`.

use dsh_core::ids::{SessionId, WorkspaceId};
use dsh_core::session_header::{SessionHeader, SessionOrigin};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json;
use tokio_util::sync::CancellationToken;

use super::error::{AbortError, SessionListError, ToolArgsError};
use super::facades::SessionListServices;
use super::pagination::{PageInput, SessionListInput, page_range, resolve_page};
use super::time::{format_iso8601_millis, format_iso8601_time_millis};

/// One `list_workspace` result row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceListItem {
    pub workspace_id: WorkspaceId,
    pub title: String,
    pub path: String,
    pub created_at: String,
    pub updated_at: String,
}

/// One `list_session` result row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionListItem {
    pub session_id: SessionId,
    pub title: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
struct SortableSessionItem {
    session_id: SessionId,
    title: Option<String>,
    created_at: String,
    updated_at_ms: f64,
}

#[derive(Debug, Clone, Default)]
struct ListMetadata {
    title: Option<String>,
    last_prompt_at: Option<f64>,
}

/// Read one page of the authoritative Workspace order, including empty
/// records.
///
/// Cancellation is checked after argument validation and before registry
/// access, matching the oracle's single explicit `throwIfAborted` point.
pub fn list_workspaces(
    services: &SessionListServices,
    input: &PageInput,
    signal: &CancellationToken,
) -> Result<Vec<WorkspaceListItem>, SessionListError> {
    let page = resolve_page(input)?;
    throw_if_aborted(signal)?;

    let workspaces = services
        .workspace_registry
        .list_workspaces()
        .map_err(SessionListError::Registry)?;
    let range = page_range(workspaces.len(), page);
    Ok(workspaces[range]
        .iter()
        .map(|workspace| WorkspaceListItem {
            workspace_id: workspace.id.clone(),
            title: workspace.title.clone(),
            path: workspace.path.clone(),
            created_at: workspace.created_at.clone(),
            updated_at: workspace.updated_at.clone(),
        })
        .collect())
}

/// List live and persisted Session metadata without opening cold logs or
/// activating Agents.
///
/// A Workspace selection reads only its members' indexed headers; an unscoped
/// call enumerates the corpus headers. Subagent Sessions are excluded. The
/// ordering contract is descending activity time, then ascending Session ID.
pub async fn list_sessions(
    services: &SessionListServices,
    input: &SessionListInput,
    signal: &CancellationToken,
) -> Result<Vec<SessionListItem>, SessionListError> {
    let page = resolve_page(&input.page)?;
    throw_if_aborted(signal)?;

    let headers = match &input.workspace_id {
        None => {
            let headers = services
                .session_query
                .list_sessions(signal.clone())
                .await
                .map_err(SessionListError::Query)?;
            // This second check is externally observable: a query adapter may
            // return after cancellation, and the oracle still raises before
            // scanning metadata.
            throw_if_aborted(signal)?;
            headers
        }
        Some(raw_workspace_id) => {
            let workspace_id = WorkspaceId::from(raw_workspace_id.as_str());
            match services
                .workspace_registry
                .workspace_session_headers(&workspace_id)
                .map_err(SessionListError::Registry)?
            {
                Some(headers) => headers,
                None => {
                    let encoded = serde_json::to_string(raw_workspace_id)
                        .expect("serializing a string as JSON is infallible");
                    return Err(ToolArgsError::new(vec![format!(
                        "workspace_id {encoded} is not registered; use list_workspace to find a workspace"
                    )])
                    .into());
                }
            }
        }
    };

    let archived = services
        .workspace_registry
        .archived_session_ids()
        .map_err(SessionListError::Registry)?;
    let requested_archived = input.archived.unwrap_or(false);
    let mut items = Vec::new();

    for header in &headers {
        if header.origin == Some(SessionOrigin::Subagent) {
            continue;
        }
        if archived.contains(&header.id) != requested_archived {
            continue;
        }
        let metadata = read_list_metadata(services, header)?;
        let created_at_ms = header.created_at;
        let created_at = format_iso8601_millis(created_at_ms)?;
        items.push(SortableSessionItem {
            session_id: header.id.clone(),
            title: metadata.title,
            created_at,
            updated_at_ms: js_math_max(
                created_at_ms as f64,
                metadata.last_prompt_at.unwrap_or(0.0),
            ),
        });
    }

    items.sort_by(|left, right| {
        compare_activity_like_oracle(left.updated_at_ms, right.updated_at_ms)
            .then_with(|| compare_js_strings(left.session_id.as_str(), right.session_id.as_str()))
    });

    let range = page_range(items.len(), page);
    let mut page_items = Vec::with_capacity(range.len());
    for item in &items[range] {
        page_items.push(SessionListItem {
            session_id: item.session_id.clone(),
            title: item.title.clone(),
            created_at: item.created_at.clone(),
            // The oracle defers this conversion until after sorting and page
            // slicing. Keeping the same order matters for an out-of-Date-range
            // cached activity value on a row outside the selected page.
            updated_at: format_iso8601_time_millis(item.updated_at_ms)?,
        });
    }
    Ok(page_items)
}

/// ECMAScript `Math.max` for the two activity inputs. NaN is propagated,
/// unlike Rust's `f64::max`; valid logs never produce it, but cached wire rows
/// remain caller-visible data rather than a trusted invariant.
fn js_math_max(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        f64::NAN
    } else if left >= right {
        left
    } else {
        right
    }
}

/// Compare activity exactly as the oracle comparator
/// `right.updatedAt - left.updatedAt` does. In particular, subtraction can
/// round two distinct large binary64 values to zero, in which case the Session
/// ID tie-breaker runs; a NaN difference is treated as equality by Array.sort.
fn compare_activity_like_oracle(left: f64, right: f64) -> std::cmp::Ordering {
    let difference = right - left;
    if difference.is_nan() || difference == 0.0 {
        std::cmp::Ordering::Equal
    } else if difference < 0.0 {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    }
}

/// Compare strings by UTF-16 code units, the ordering JavaScript's `<`
/// operator uses. Rust's native `str` ordering is by Unicode scalar value and
/// differs across the surrogate boundary for astral Session IDs.
fn compare_js_strings(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

fn read_list_metadata(
    services: &SessionListServices,
    header: &SessionHeader,
) -> Result<ListMetadata, SessionListError> {
    if let Some(live) = services
        .live_sessions
        .live_list_metadata(&header.id)
        .map_err(SessionListError::Metadata)?
    {
        return Ok(ListMetadata {
            title: live.title,
            last_prompt_at: live.last_prompt_at,
        });
    }

    let Some(cache) = &services.projection_cache else {
        return Ok(ListMetadata::default());
    };

    // JavaScript `a ?? b` evaluates the predecessor-title fallback only when
    // the current-format snapshot itself is absent. A current snapshot that
    // contains only one requested row suppresses the fallback, even when the
    // missing row is the title.
    let snapshot = match cache
        .cached_snapshot(header)
        .map_err(SessionListError::Metadata)?
    {
        Some(snapshot) => Some(snapshot),
        None => cache
            .cached_predecessor_title(header)
            .map_err(SessionListError::Metadata)?,
    };

    Ok(ListMetadata {
        title: snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.title.clone()),
        last_prompt_at: snapshot
            .and_then(|snapshot| snapshot.session_list_metadata)
            .and_then(|metadata| metadata.last_prompt_at),
    })
}

fn throw_if_aborted(signal: &CancellationToken) -> Result<(), SessionListError> {
    if signal.is_cancelled() {
        Err(AbortError.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    use dsh_core::ids::{SessionId, WorkspaceId};
    use dsh_core::session_header::SessionHeader;
    use dsh_prelude::{anyhow, async_trait};
    use tokio_util::sync::CancellationToken;

    use super::{SessionListInput, list_sessions, list_workspaces};
    use crate::units::u031c::facades::{
        CachedListSnapshot, LiveListMetadata, LiveSessionMetadataFacade, SessionListMetadata,
        SessionListServices, SessionProjectionCacheFacade, SessionQueryFacade, WorkspaceListRecord,
        WorkspaceRegistryFacade,
    };
    use crate::units::u031c::pagination::PageInput;

    #[derive(Default)]
    struct Registry {
        workspaces: Vec<WorkspaceListRecord>,
        members: Vec<(WorkspaceId, Vec<SessionHeader>)>,
        archived: HashSet<SessionId>,
    }

    impl WorkspaceRegistryFacade for Registry {
        fn list_workspaces(&self) -> anyhow::Result<Vec<WorkspaceListRecord>> {
            Ok(self.workspaces.clone())
        }

        fn workspace_session_headers(
            &self,
            id: &WorkspaceId,
        ) -> anyhow::Result<Option<Vec<SessionHeader>>> {
            Ok(self
                .members
                .iter()
                .find(|(member_id, _)| member_id == id)
                .map(|(_, headers)| headers.clone()))
        }

        fn archived_session_ids(&self) -> anyhow::Result<HashSet<SessionId>> {
            Ok(self.archived.clone())
        }
    }

    #[derive(Default)]
    struct Query {
        headers: Vec<SessionHeader>,
        calls: Arc<Mutex<Vec<CancellationToken>>>,
    }

    #[async_trait]
    impl SessionQueryFacade for Query {
        async fn list_sessions(
            &self,
            signal: CancellationToken,
        ) -> anyhow::Result<Vec<SessionHeader>> {
            self.calls.lock().unwrap().push(signal);
            Ok(self.headers.clone())
        }
    }

    struct AbortingQuery;

    #[async_trait]
    impl SessionQueryFacade for AbortingQuery {
        async fn list_sessions(
            &self,
            signal: CancellationToken,
        ) -> anyhow::Result<Vec<SessionHeader>> {
            signal.cancel();
            Ok(Vec::new())
        }
    }

    #[derive(Default)]
    struct Live {
        entries: Vec<(SessionId, LiveListMetadata)>,
    }

    impl LiveSessionMetadataFacade for Live {
        fn live_list_metadata(&self, id: &SessionId) -> anyhow::Result<Option<LiveListMetadata>> {
            Ok(self
                .entries
                .iter()
                .find(|(live_id, _)| live_id == id)
                .map(|(_, metadata)| metadata.clone()))
        }
    }

    #[derive(Default)]
    struct Cache {
        current: Option<CachedListSnapshot>,
        predecessor: Option<CachedListSnapshot>,
    }

    impl SessionProjectionCacheFacade for Cache {
        fn cached_snapshot(
            &self,
            _header: &SessionHeader,
        ) -> anyhow::Result<Option<CachedListSnapshot>> {
            Ok(self.current.clone())
        }

        fn cached_predecessor_title(
            &self,
            _header: &SessionHeader,
        ) -> anyhow::Result<Option<CachedListSnapshot>> {
            Ok(self.predecessor.clone())
        }
    }

    fn services(
        registry: Registry,
        query: Query,
        live: Live,
        cache: Option<Cache>,
    ) -> SessionListServices {
        SessionListServices {
            workspace_registry: Arc::new(registry),
            session_query: Arc::new(query),
            live_sessions: Arc::new(live),
            projection_cache: cache
                .map(|cache| Arc::new(cache) as Arc<dyn SessionProjectionCacheFacade>),
        }
    }

    fn header(id: &str, created_at: u64) -> SessionHeader {
        SessionHeader::new(SessionId::from(id), created_at)
    }

    #[tokio::test]
    async fn workspace_page_preserves_registry_order() {
        let registry = Registry {
            workspaces: vec![
                WorkspaceListRecord {
                    id: WorkspaceId::from("z"),
                    title: "First".to_owned(),
                    path: "/first".to_owned(),
                    created_at: "2026-01-01T00:00:00.000Z".to_owned(),
                    updated_at: "2026-01-02T00:00:00.000Z".to_owned(),
                },
                WorkspaceListRecord {
                    id: WorkspaceId::from("a"),
                    title: "Second".to_owned(),
                    path: "/second".to_owned(),
                    created_at: "2026-01-01T00:00:00.000Z".to_owned(),
                    updated_at: "2026-01-02T00:00:00.000Z".to_owned(),
                },
            ],
            ..Registry::default()
        };
        let mounted = services(registry, Query::default(), Live::default(), None);
        let rows =
            list_workspaces(&mounted, &PageInput::default(), &CancellationToken::new()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].workspace_id.as_str(), "z");
        let page = list_workspaces(
            &mounted,
            &PageInput {
                limit: Some(1.0),
                offset: Some(1.0),
            },
            &CancellationToken::new(),
        )
        .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].workspace_id.as_str(), "a");
    }

    #[tokio::test]
    async fn filters_subagents_sorts_activity_and_paginates() {
        let mut child = header("child", 200);
        child.origin = Some(dsh_core::session_header::SessionOrigin::Subagent);
        let query = Query {
            headers: vec![header("z", 100), header("b", 100), header("a", 100), child],
            ..Query::default()
        };
        let mounted = services(Registry::default(), query, Live::default(), None);
        let rows = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let ids: Vec<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "z"]);
        assert_eq!(rows[0].created_at, "1970-01-01T00:00:00.100Z");
    }

    #[tokio::test]
    async fn uses_live_then_cached_then_predecessor_metadata() {
        let query = Query {
            headers: vec![header("cold", 10), header("live", 20)],
            ..Query::default()
        };
        let live = Live {
            entries: vec![(
                SessionId::from("live"),
                LiveListMetadata {
                    title: Some("Live title".to_owned()),
                    last_prompt_at: Some(100.0),
                },
            )],
        };
        let cache = Cache {
            current: Some(CachedListSnapshot {
                title: Some("Cold title".to_owned()),
                session_list_metadata: Some(SessionListMetadata {
                    blank: false,
                    last_prompt_at: Some(90.0),
                }),
            }),
            predecessor: None,
        };
        let mounted = services(Registry::default(), query, live, Some(cache));
        let rows = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(rows[0].session_id.as_str(), "live");
        assert_eq!(rows[0].updated_at, "1970-01-01T00:00:00.100Z");
        assert_eq!(rows[1].title.as_deref(), Some("Cold title"));
        assert_eq!(rows[1].updated_at, "1970-01-01T00:00:00.090Z");
    }

    #[tokio::test]
    async fn workspace_selection_uses_members_and_archive_filter_without_corpus_enumeration() {
        let primary = WorkspaceId::from("primary");
        let mut child = header("child", 300);
        child.origin = Some(dsh_core::session_header::SessionOrigin::Subagent);
        let mut archived = HashSet::new();
        archived.insert(SessionId::from("parent"));
        let registry = Registry {
            members: vec![(
                primary.clone(),
                vec![header("parent", 10), header("member", 20), child],
            )],
            archived,
            ..Registry::default()
        };
        let query_calls = Arc::new(Mutex::new(Vec::new()));
        let query = Query {
            headers: vec![header("outside", 40)],
            calls: query_calls.clone(),
        };
        let mounted = services(registry, query, Live::default(), None);

        let unarchived = list_sessions(
            &mounted,
            &SessionListInput {
                workspace_id: Some("primary".to_owned()),
                ..SessionListInput::default()
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            unarchived
                .iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>(),
            ["member"]
        );
        let archived = list_sessions(
            &mounted,
            &SessionListInput {
                workspace_id: Some("primary".to_owned()),
                archived: Some(true),
                ..SessionListInput::default()
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            archived
                .iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>(),
            ["parent"]
        );
        assert!(query_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn predecessor_title_is_only_a_title_hint() {
        let query = Query {
            headers: vec![header("cold", 10)],
            ..Query::default()
        };
        let cache = Cache {
            current: None,
            predecessor: Some(CachedListSnapshot {
                title: Some("Prior title".to_owned()),
                session_list_metadata: None,
            }),
        };
        let mounted = services(Registry::default(), query, Live::default(), Some(cache));
        let rows = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("Prior title"));
        assert_eq!(rows[0].updated_at, rows[0].created_at);
    }

    #[tokio::test]
    async fn partial_current_snapshot_suppresses_predecessor_fallback() {
        let query = Query {
            headers: vec![header("cold", 10)],
            ..Query::default()
        };
        let cache = Cache {
            current: Some(CachedListSnapshot {
                title: None,
                session_list_metadata: Some(SessionListMetadata {
                    blank: false,
                    last_prompt_at: Some(50.0),
                }),
            }),
            predecessor: Some(CachedListSnapshot {
                title: Some("Prior title".to_owned()),
                session_list_metadata: None,
            }),
        };
        let mounted = services(Registry::default(), query, Live::default(), Some(cache));
        let rows = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(rows[0].title, None);
        assert_eq!(rows[0].updated_at, "1970-01-01T00:00:00.050Z");
    }

    #[tokio::test]
    async fn cancellation_after_corpus_return_is_observed_before_metadata_scan() {
        let mounted = SessionListServices {
            workspace_registry: Arc::new(Registry::default()),
            session_query: Arc::new(AbortingQuery),
            live_sessions: Arc::new(Live::default()),
            projection_cache: None,
        };
        let error = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, super::SessionListError::Aborted(_)));
        assert_eq!(error.error_name(), Some("AbortError"));
        assert_eq!(error.code(), Some("ABORTED"));
    }

    #[tokio::test]
    async fn session_id_ties_use_utf16_order() {
        let query = Query {
            headers: vec![header("\u{e000}", 100), header("\u{10000}", 100)],
            ..Query::default()
        };
        let mounted = services(Registry::default(), query, Live::default(), None);
        let rows = list_sessions(
            &mounted,
            &SessionListInput::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>(),
            ["\u{10000}", "\u{e000}"]
        );
    }

    #[tokio::test]
    async fn unknown_workspace_is_a_typed_argument_failure() {
        let mounted = services(Registry::default(), Query::default(), Live::default(), None);
        let error = list_sessions(
            &mounted,
            &SessionListInput {
                workspace_id: Some("absent".to_owned()),
                ..SessionListInput::default()
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        let super::SessionListError::InvalidArguments(error) = error else {
            panic!("expected invalid arguments");
        };
        assert_eq!(
            error.violations(),
            ["workspace_id \"absent\" is not registered; use list_workspace to find a workspace"]
        );
    }
}
