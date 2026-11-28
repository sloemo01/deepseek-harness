//! Workspace-search request/answer contract bound to the Host `workspaceFiles.search` call.

use std::sync::Arc;

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use super::cancellation::CancellationToken;
use super::search_tree::SearchMatch;
use super::store::{RemoteResult, SessionId};

/// What one search asks the Host for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchRequest {
    /// The query without surrounding whitespace; never empty.
    pub query: String,
    /// Paths of the enabled exclusion rules, in list order.
    #[serde(rename = "excludedPaths")]
    pub excluded_paths: Vec<String>,
    /// Whether hidden entries may match.
    #[serde(rename = "includeHidden")]
    pub include_hidden: bool,
    /// Whether entries ignored by `.gitignore` files are left out.
    #[serde(rename = "respectGitignore")]
    pub respect_gitignore: bool,
}

/// One settled search's matches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchAnswer {
    /// The matches, in the Host's order.
    pub matches: Vec<SearchMatch>,
    /// The Host returned only its first matches because more matched than it returns.
    pub truncated: bool,
    /// Part of the workspace was not searched.
    pub incomplete: bool,
}

/// The generated `workspaceFiles.search` method slice used by this package.
#[async_trait]
pub trait WorkspaceFilesSearchRemote: Send + Sync {
    async fn workspace_files_search(
        &self,
        session_id: SessionId,
        request: WorkspaceSearchRequest,
        signal: CancellationToken,
    ) -> RemoteResult<WorkspaceSearchAnswer>;
}

/// Bound workspace search. This cloneable callable is the native equivalent of
/// the function returned by TypeScript `createSearch`.
#[derive(Clone)]
pub struct SearchWorkspace {
    remote: Arc<dyn WorkspaceFilesSearchRemote>,
}

impl SearchWorkspace {
    pub async fn search(
        &self,
        session_id: SessionId,
        request: WorkspaceSearchRequest,
        signal: CancellationToken,
    ) -> RemoteResult<WorkspaceSearchAnswer> {
        self.remote
            .workspace_files_search(session_id, request, signal)
            .await
    }
}

/// Bind the workspace search to one Remote face.
pub fn create_search(remote: Arc<dyn WorkspaceFilesSearchRemote>) -> SearchWorkspace {
    SearchWorkspace { remote }
}
