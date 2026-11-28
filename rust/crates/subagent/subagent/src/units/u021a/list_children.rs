//! Direct-child and recursive descendant discovery from parent-owned catalogs.

use std::collections::HashSet;
use std::future::Future;

use dsh_core::ids::SessionId;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u021a::cancellation::AbortSignal;
use crate::units::u021a::control_types::{
    SubagentActivity, SubagentDiagnosticReason, SubagentListEntry,
};
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::names::{is_agent_name, join_agent_path};
use crate::units::u021a::projection_types::SubagentCatalogEntry;

/// One catalog descendant with its direct parent and edge distance from the requested root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentDescendantListEntry {
    #[serde(flatten)]
    pub entry: SubagentListEntry,
    pub parent_id: SessionId,
    pub depth: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Read failure whose stable code classifies corrupt versus unavailable branches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogReadError {
    pub message: String,
    pub code: Option<String>,
}

impl std::fmt::Display for CatalogReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CatalogReadError {}

/// Errors that abort the complete listing rather than producing a branch diagnostic.
#[derive(Debug)]
pub enum ListDescendantsError {
    Subagent(SubagentError),
    Root(CatalogReadError),
}

impl From<SubagentError> for ListDescendantsError {
    fn from(value: SubagentError) -> Self {
        Self::Subagent(value)
    }
}

impl std::fmt::Display for ListDescendantsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Subagent(error) => error.fmt(f),
            Self::Root(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ListDescendantsError {}

fn assert_listing_not_cancelled(signal: Option<&AbortSignal>) -> Result<(), SubagentError> {
    if signal.is_some_and(AbortSignal::aborted) {
        Err(SubagentError::new(
            "subagent listing was cancelled",
            SubagentErrorCode::Cancelled,
        ))
    } else {
        Ok(())
    }
}

fn entry_into_list_entry(
    entry: &SubagentCatalogEntry,
    activity: SubagentActivity,
    has_children: bool,
) -> SubagentListEntry {
    SubagentListEntry::Child {
        id: entry.id().clone(),
        activity,
        mode: entry.mode().to_owned(),
        label: entry.label().map(ToOwned::to_owned),
        name: entry.name().map(ToOwned::to_owned),
        has_children,
    }
}

struct Position {
    entry: SubagentCatalogEntry,
    parent_id: SessionId,
    depth: u64,
    parent_path: Option<String>,
}

/// Walk reachable parent catalogs in stable pre-order without loading Agents.
///
/// `read_children` is the integration hook that observes one parent's catalog;
/// `is_running` is the session-store residency hook. Keeping those hooks explicit
/// preserves the ownership boundary while making traversal behavior complete and testable.
pub async fn list_descendants_with<Read, ReadFut, Running>(
    root_session_id: SessionId,
    signal: Option<AbortSignal>,
    mut read_children: Read,
    mut is_running: Running,
) -> Result<Vec<SubagentDescendantListEntry>, ListDescendantsError>
where
    Read: FnMut(SessionId) -> ReadFut,
    ReadFut: Future<Output = Result<Vec<SubagentCatalogEntry>, CatalogReadError>>,
    Running: FnMut(&SessionId) -> bool,
{
    async fn read_checked<Read, ReadFut>(
        read: &mut Read,
        id: SessionId,
        signal: Option<&AbortSignal>,
    ) -> Result<Vec<SubagentCatalogEntry>, ListDescendantsError>
    where
        Read: FnMut(SessionId) -> ReadFut,
        ReadFut: Future<Output = Result<Vec<SubagentCatalogEntry>, CatalogReadError>>,
    {
        assert_listing_not_cancelled(signal)?;
        let children = match read(id).await {
            Ok(children) => children,
            Err(error) => {
                assert_listing_not_cancelled(signal)?;
                return Err(ListDescendantsError::Root(error));
            }
        };
        assert_listing_not_cancelled(signal)?;
        Ok(children)
    }

    let mut stack: Vec<Position> =
        read_checked(&mut read_children, root_session_id.clone(), signal.as_ref())
            .await?
            .into_iter()
            .map(|entry| Position {
                entry,
                parent_id: root_session_id.clone(),
                depth: 1,
                parent_path: Some(String::new()),
            })
            .rev()
            .collect();
    let mut visited = HashSet::from([root_session_id]);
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
        let children = if entry.mode() == "external" {
            Vec::new()
        } else {
            match read_children(entry.id().clone()).await {
                Ok(children) => {
                    assert_listing_not_cancelled(signal.as_ref())?;
                    children
                }
                Err(error) => {
                    assert_listing_not_cancelled(signal.as_ref())?;
                    result.push(SubagentDescendantListEntry {
                        entry: SubagentListEntry::Diagnostic {
                            id: entry.id().clone(),
                            reason: if matches!(
                                error.code.as_deref(),
                                Some("SESSION_QUERY_CORRUPT_SESSION")
                                    | Some("SESSION_QUERY_SOURCE_CONFLICT")
                            ) {
                                SubagentDiagnosticReason::Corrupt
                            } else {
                                SubagentDiagnosticReason::Unavailable
                            },
                        },
                        parent_id,
                        depth,
                        path,
                    });
                    continue;
                }
            }
        };
        if entry.mode() == "unknown" {
            result.push(SubagentDescendantListEntry {
                entry: SubagentListEntry::Diagnostic {
                    id: entry.id().clone(),
                    reason: SubagentDiagnosticReason::Unsupported,
                },
                parent_id,
                depth,
                path: path.clone(),
            });
        } else {
            result.push(SubagentDescendantListEntry {
                entry: entry_into_list_entry(
                    &entry,
                    if is_running(entry.id()) {
                        SubagentActivity::Running
                    } else {
                        SubagentActivity::Inactive
                    },
                    !children.is_empty(),
                ),
                parent_id,
                depth,
                path: path.clone(),
            });
        }
        // Catalog event order defines siblings; the stack visits the first one next.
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
pub async fn resolve_agent_path_with<Read, ReadFut>(
    root_session_id: SessionId,
    name: &str,
    mut read_children: Read,
) -> Result<Option<SessionId>, CatalogReadError>
where
    Read: FnMut(SessionId) -> ReadFut,
    ReadFut: Future<Output = Result<Vec<SubagentCatalogEntry>, CatalogReadError>>,
{
    let segments: Vec<&str> = name.split('/').collect();
    if !segments.iter().all(|segment| is_agent_name(segment)) {
        return Ok(None);
    }
    let mut current = root_session_id;
    for (index, segment) in segments.iter().enumerate() {
        let children = read_children(current.clone()).await?;
        let Some(child) = children.iter().find(|entry| entry.name() == Some(*segment)) else {
            return Ok(None);
        };
        if index < segments.len() - 1 && child.mode() != "continuable" && child.mode() != "one-shot"
        {
            return Ok(None);
        }
        current = child.id().clone();
    }
    Ok(Some(current))
}
