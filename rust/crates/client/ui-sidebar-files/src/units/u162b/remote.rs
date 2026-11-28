//! Narrow Host Remote capability seams used by the files face.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use super::directory_node::{DirectoryWatchError, DirectoryWatchStream};
use crate::units::u162c::cancellation::CancellationToken;
use crate::units::u162c::store::{DirLevel, RemoteResult, SessionId, WorkspaceDirectoryEntry};

/// Raw Host directory-listing response. The tree drops `path` because it keys
/// levels by the absolute path it asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDirectoryListing {
    pub path: String,
    pub entries: Vec<WorkspaceDirectoryEntry>,
    pub truncated: bool,
}

/// Generated `workspaceFiles.list` method slice.
#[async_trait]
pub trait WorkspaceFilesListRemote: Send + Sync {
    async fn workspace_files_list(
        &self,
        session_id: SessionId,
        path: String,
        signal: CancellationToken,
    ) -> RemoteResult<WorkspaceDirectoryListing>;
}

/// Bound one-directory listing operation.
#[derive(Clone)]
pub struct ListWorkspaceDirectory {
    remote: Arc<dyn WorkspaceFilesListRemote>,
}

impl ListWorkspaceDirectory {
    pub async fn list(
        &self,
        session_id: SessionId,
        path: String,
        signal: CancellationToken,
    ) -> RemoteResult<DirLevel> {
        match self
            .remote
            .workspace_files_list(session_id, path, signal)
            .await
        {
            RemoteResult::Ok(value) => RemoteResult::Ok(DirLevel {
                entries: value.entries,
                truncated: value.truncated,
            }),
            RemoteResult::Err(error) => RemoteResult::Err(error),
        }
    }
}

/// Bind the listing to one Remote face, dropping the endpoint's redundant path field.
pub fn create_list(remote: Arc<dyn WorkspaceFilesListRemote>) -> ListWorkspaceDirectory {
    ListWorkspaceDirectory { remote }
}

/// Generated non-recursive directory-watch stream slice.
pub trait WorkspaceFilesWatchRemote: Send + Sync {
    fn workspace_files_changes(
        &self,
        session_id: SessionId,
        path: String,
        signal: CancellationToken,
    ) -> DirectoryWatchStream;
}

/// Bound watch operation. The stream supervisor/acceptance protocol belongs to
/// the Remote adapter; this face consumes only settled ready/change frames or a stream failure.
#[derive(Clone)]
pub struct WatchWorkspaceDirectory {
    remote: Arc<dyn WorkspaceFilesWatchRemote>,
    session_id: SessionId,
}

impl WatchWorkspaceDirectory {
    pub fn watch(&self, path: &str, signal: CancellationToken) -> DirectoryWatchStream {
        self.remote
            .workspace_files_changes(self.session_id.clone(), path.to_owned(), signal)
    }
}

pub fn create_watch(
    remote: Arc<dyn WorkspaceFilesWatchRemote>,
    session_id: SessionId,
) -> WatchWorkspaceDirectory {
    WatchWorkspaceDirectory { remote, session_id }
}

/// One registered right-sidebar tab type. Only identity is needed by this feature;
/// the registry owner carries the complete definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRightTabDefinition {
    pub kind: String,
}

/// Right-sidebar tab type registry slice used to decide whether an address can open.
pub trait TabTypeRegistry: Send + Sync {
    fn entries(&self) -> Vec<SidebarRightTabDefinition>;
    fn candidates(&self, address: &str) -> Vec<SidebarRightTabDefinition>;
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
}

/// Observable Host-value shape used by injected hooks.
pub struct HostObservable<T> {
    pub get_snapshot: Box<dyn Fn() -> T + Send + Sync>,
    pub subscribe:
        Box<dyn Fn(Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> + Send + Sync>,
}

impl<T> HostObservable<T> {
    pub fn snapshot(&self) -> T {
        (self.get_snapshot)()
    }

    pub fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        (self.subscribe)(listener)
    }
}

/// Observe whether any registered tab type can open an address. The predicate
/// closure is replaced whenever the registry entries value changes, matching
/// the identity-sensitive TypeScript source.
pub fn can_open_of(
    registry: Arc<dyn TabTypeRegistry>,
) -> HostObservable<Arc<dyn Fn(&str) -> bool + Send + Sync>> {
    struct State {
        seen_entries: Vec<SidebarRightTabDefinition>,
        predicate: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    }
    let make_predicate = |registry: Arc<dyn TabTypeRegistry>| {
        Arc::new(move |address: &str| !registry.candidates(address).is_empty())
            as Arc<dyn Fn(&str) -> bool + Send + Sync>
    };
    let state = Arc::new(Mutex::new(State {
        seen_entries: registry.entries(),
        predicate: make_predicate(registry.clone()),
    }));
    let get_registry = registry.clone();
    let get_state = state.clone();
    HostObservable {
        get_snapshot: Box::new(move || {
            let entries = get_registry.entries();
            let mut state = get_state.lock().expect("can-open registry state poisoned");
            if entries != state.seen_entries {
                state.seen_entries = entries;
                state.predicate = make_predicate(get_registry.clone());
            }
            state.predicate.clone()
        }),
        subscribe: Box::new(move |listener| registry.subscribe(listener)),
    }
}

/// Convert an uncoded stream/assembly error into the internal Remote failure
/// shape used when the face itself must report a defect.
pub fn internal_watch_error(message: impl Into<String>) -> DirectoryWatchError {
    DirectoryWatchError::uncoded(message)
}
