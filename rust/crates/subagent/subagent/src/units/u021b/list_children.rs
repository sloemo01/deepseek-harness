//! Direct-child and recursive descendant discovery from parent-owned catalogs.

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u021c::names::{is_agent_name, join_agent_path};
use crate::units::u021d::projection_types::SubagentCatalogEntry;
use crate::units::u021d::types::{
    CancellationToken, SessionId, SubagentError, SubagentErrorCode, SubagentResult,
};

/// Failure observed while reading one catalog branch.
#[derive(Clone, Debug)]
pub struct CatalogReadError {
    pub code: Option<String>,
    pub message: String,
}

impl CatalogReadError {
    pub fn corrupt(message: impl Into<String>) -> Self {
        Self {
            code: Some("SESSION_QUERY_CORRUPT_SESSION".into()),
            message: message.into(),
        }
    }
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }
}

/// Live-preferred catalog observation supplied by Session query integration.
#[async_trait]
pub trait SubagentCatalogQuery: Send + Sync {
    /// Read one parent's direct-child catalog in parent catalog event order.
    async fn list_children(
        &self,
        parent_session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> Result<Vec<SubagentCatalogEntry>, CatalogReadError>;
    /// Whether a resident Session exists for activity reporting.
    fn session_is_live(&self, session_id: &SessionId) -> bool;
}

/// One descendant row in stable pre-order. Optional union fields are omitted in JSON.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentDescendantListEntry {
    pub kind: String,
    pub id: SessionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_children: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub parent_id: SessionId,
    pub depth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl SubagentDescendantListEntry {
    fn child(
        entry: &SubagentCatalogEntry,
        parent_id: &SessionId,
        depth: usize,
        path: Option<String>,
        activity: &'static str,
        has_children: bool,
    ) -> Self {
        Self {
            kind: "child".into(),
            id: entry.id().clone(),
            mode: Some(entry.mode().into()),
            label: entry.label().map(str::to_owned),
            name: entry.name().map(str::to_owned),
            activity: Some(activity.into()),
            has_children: Some(has_children),
            reason: None,
            parent_id: parent_id.clone(),
            depth,
            path,
        }
    }

    fn diagnostic(
        entry: &SubagentCatalogEntry,
        parent_id: &SessionId,
        depth: usize,
        path: Option<String>,
        reason: &'static str,
    ) -> Self {
        Self {
            kind: "diagnostic".into(),
            id: entry.id().clone(),
            mode: None,
            label: None,
            name: None,
            activity: None,
            has_children: None,
            reason: Some(reason.into()),
            parent_id: parent_id.clone(),
            depth,
            path,
        }
    }
}

fn assert_listing_not_cancelled(signal: Option<&CancellationToken>) -> SubagentResult<()> {
    if signal.is_some_and(CancellationToken::is_cancelled) {
        Err(SubagentError::new(
            "subagent listing was cancelled",
            SubagentErrorCode::Cancelled,
        ))
    } else {
        Ok(())
    }
}

fn dependency_error(error: CatalogReadError) -> SubagentError {
    SubagentError::new(
        error.message,
        SubagentErrorCode::SubagentControlQueryUnavailable,
    )
}

async fn read_branch_children(
    query: &dyn SubagentCatalogQuery,
    id: &SessionId,
    signal: Option<&CancellationToken>,
) -> Result<Vec<SubagentCatalogEntry>, CatalogReadError> {
    assert_listing_not_cancelled(signal).map_err(|error| CatalogReadError {
        code: Some(error.code),
        message: error.message,
    })?;
    let children = query.list_children(id, signal).await?;
    assert_listing_not_cancelled(signal).map_err(|error| CatalogReadError {
        code: Some(error.code),
        message: error.message,
    })?;
    Ok(children)
}

/// Read one parent's durable catalog through live-preferred Session observation.
pub async fn list_children(
    query: &dyn SubagentCatalogQuery,
    parent_session_id: &SessionId,
    signal: Option<&CancellationToken>,
) -> SubagentResult<Vec<SubagentCatalogEntry>> {
    query
        .list_children(parent_session_id, signal)
        .await
        .map_err(dependency_error)
}

struct Position {
    entry: SubagentCatalogEntry,
    parent_id: SessionId,
    depth: usize,
    parent_path: Option<String>,
}

/// Walk reachable parent catalogs in stable pre-order without loading Agents.
pub async fn list_descendants(
    query: &dyn SubagentCatalogQuery,
    root_session_id: &SessionId,
    signal: Option<&CancellationToken>,
) -> SubagentResult<Vec<SubagentDescendantListEntry>> {
    let root_children = read_branch_children(query, root_session_id, signal)
        .await
        .map_err(|error| {
            if error.code.as_deref() == Some(SubagentErrorCode::Cancelled.as_str()) {
                SubagentError::new(error.message, SubagentErrorCode::Cancelled)
            } else {
                SubagentError::new(
                    error.message,
                    SubagentErrorCode::SubagentControlQueryUnavailable,
                )
            }
        })?;
    let mut stack = root_children
        .into_iter()
        .map(|entry| Position {
            entry,
            parent_id: root_session_id.clone(),
            depth: 1,
            parent_path: Some(String::new()),
        })
        .rev()
        .collect::<Vec<_>>();
    let mut visited = std::collections::HashSet::from([root_session_id.clone()]);
    let mut result = Vec::new();
    while let Some(position) = stack.pop() {
        let Position {
            entry,
            parent_id,
            depth,
            parent_path,
        } = position;
        if visited.contains(entry.id()) {
            continue;
        }
        visited.insert(entry.id().clone());
        let path = join_agent_path(parent_path.as_deref(), entry.name());
        let children_result = if entry.mode() == "external" {
            Ok(Vec::new())
        } else {
            read_branch_children(query, entry.id(), signal).await
        };
        let children = match children_result {
            Ok(children) => children,
            Err(error) => {
                if error.code.as_deref() == Some(SubagentErrorCode::Cancelled.as_str()) {
                    return Err(SubagentError::new(
                        error.message,
                        SubagentErrorCode::Cancelled,
                    ));
                }
                let corrupt = error.code.as_deref() == Some("SESSION_QUERY_CORRUPT_SESSION")
                    || error.code.as_deref() == Some("SESSION_QUERY_SOURCE_CONFLICT");
                result.push(SubagentDescendantListEntry::diagnostic(
                    &entry,
                    &parent_id,
                    depth,
                    path.clone(),
                    if corrupt { "corrupt" } else { "unavailable" },
                ));
                continue;
            }
        };
        if entry.mode() == "unknown" {
            result.push(SubagentDescendantListEntry::diagnostic(
                &entry,
                &parent_id,
                depth,
                path.clone(),
                "unsupported",
            ));
        } else {
            result.push(SubagentDescendantListEntry::child(
                &entry,
                &parent_id,
                depth,
                path.clone(),
                if query.session_is_live(entry.id()) {
                    "running"
                } else {
                    "inactive"
                },
                !children.is_empty(),
            ));
        }
        for child in children.into_iter().rev() {
            stack.push(Position {
                entry: child,
                parent_id: entry.id().clone(),
                depth: depth + 1,
                parent_path: path.clone(),
            });
        }
    }
    Ok(result)
}

/// Resolve a slash-separated name by reading only the catalogs along its path.
pub async fn resolve_agent_path(
    query: &dyn SubagentCatalogQuery,
    root_session_id: &SessionId,
    name: &str,
    signal: &CancellationToken,
) -> SubagentResult<Option<SessionId>> {
    let segments = name.split('/').collect::<Vec<_>>();
    if !segments.iter().all(|segment| is_agent_name(segment)) {
        return Ok(None);
    }
    let mut current = root_session_id.clone();
    for (index, segment) in segments.iter().enumerate() {
        let children = list_children(query, &current, Some(signal)).await?;
        let Some(child) = children.iter().find(|entry| entry.name() == Some(*segment)) else {
            return Ok(None);
        };
        if index + 1 < segments.len() && child.mode() != "continuable" && child.mode() != "one-shot"
        {
            return Ok(None);
        }
        current = child.id().clone();
    }
    Ok(Some(current))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    struct MemoryQuery {
        catalogs: HashMap<String, Vec<SubagentCatalogEntry>>,
        live: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SubagentCatalogQuery for MemoryQuery {
        async fn list_children(
            &self,
            parent_session_id: &SessionId,
            _signal: Option<&CancellationToken>,
        ) -> Result<Vec<SubagentCatalogEntry>, CatalogReadError> {
            Ok(self
                .catalogs
                .get(parent_session_id)
                .cloned()
                .unwrap_or_default())
        }
        fn session_is_live(&self, session_id: &SessionId) -> bool {
            self.live.lock().unwrap().contains(session_id)
        }
    }

    fn continuable(id: &str, name: Option<&str>) -> SubagentCatalogEntry {
        SubagentCatalogEntry::Continuable {
            id: id.into(),
            created_at: 1,
            label: id.into(),
            name: name.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn preorder_and_activity_match_catalog_order() {
        let query = MemoryQuery {
            catalogs: HashMap::from([
                (
                    "root".into(),
                    vec![continuable("a", Some("a")), continuable("b", Some("b"))],
                ),
                ("a".into(), vec![continuable("aa", Some("aa"))]),
            ]),
            live: Mutex::new(vec!["a".into()]),
        };
        let rows = list_descendants(&query, &"root".into(), None)
            .await
            .unwrap();
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "aa", "b"]
        );
        assert_eq!(rows[0].activity.as_deref(), Some("running"));
        assert_eq!(rows[1].path.as_deref(), Some("a/aa"));
        assert_eq!(rows[1].depth, 2);
    }

    #[tokio::test]
    async fn resolve_path_requires_valid_names_and_traversable_modes() {
        let query = MemoryQuery {
            catalogs: HashMap::from([
                ("root".into(), vec![continuable("a", Some("a"))]),
                ("a".into(), vec![continuable("aa", Some("aa"))]),
            ]),
            live: Mutex::new(vec![]),
        };
        let token = CancellationToken::new();
        assert_eq!(
            resolve_agent_path(&query, &"root".into(), "a/aa", &token)
                .await
                .unwrap(),
            Some("aa".into())
        );
        assert_eq!(
            resolve_agent_path(&query, &"root".into(), "missing", &token)
                .await
                .unwrap(),
            None
        );
    }
}
