//! Watch and read ownership for the Files panel's expanded directory tree.
//!
//! Native port of `directory-node.ts`. The backend is a narrow capability seam:
//! Host listing/watch transport lives outside this unit, while node lifetime,
//! restoration, coalescing, reconciliation, and automatic-refresh semantics are
//! implemented here exactly.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::{Stream, StreamExt, future::join_all};
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::tokio::task::JoinHandle;

use crate::units::u162c::cancellation::CancellationToken;
use crate::units::u162c::store::{DirLevel, WorkspaceEntryType, child_path};

/// Watch invalidation delivered by the Host stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryWatchEvent {
    Ready,
    Change,
}

/// A watch stream failure. Non-Remote exceptions carry no code, matching the
/// oracle's distinction between coded workspace failures and arbitrary stream errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryWatchError {
    pub code: Option<String>,
    pub message: String,
}

impl DirectoryWatchError {
    pub fn uncoded(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }

    pub fn coded(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: Some(code.into()),
            message: message.into(),
        }
    }

    pub fn watch_unsupported(&self) -> bool {
        self.code.as_deref() == Some("workspace-file/watch-unsupported")
    }
}

impl fmt::Display for DirectoryWatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DirectoryWatchError {}

pub type DirectoryWatchStream =
    Pin<Box<dyn Stream<Item = Result<DirectoryWatchEvent, DirectoryWatchError>> + Send>>;

/// Host operations owned by the Remote adapter. `load` returns `None` for a
/// settled failure after that adapter has written the failure to the store,
/// exactly like the TypeScript `load` closure.
#[async_trait]
pub trait DirectoryNodeDriver: Send + Sync {
    async fn load(&self, path: &str, signal: CancellationToken) -> Option<DirLevel>;
    fn watch(&self, path: &str, signal: CancellationToken) -> DirectoryWatchStream;
    fn failed(&self, path: &str, error: DirectoryWatchError);
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

struct NodeState {
    children: BTreeMap<String, DirectoryNode>,
    follow: Option<JoinHandle<()>>,
    read: Option<JoinHandle<()>>,
    reading_ticket: Option<u64>,
    next_ticket: u64,
    dirty: bool,
    initialized: bool,
    automatic: bool,
    restore: Vec<String>,
}

impl NodeState {
    fn new(restore: Vec<String>) -> Self {
        Self {
            children: BTreeMap::new(),
            follow: None,
            read: None,
            reading_ticket: None,
            next_ticket: 1,
            dirty: false,
            initialized: false,
            automatic: true,
            restore,
        }
    }
}

/// One open directory and its active child nodes; cached view preferences live
/// in the store and are passed through `restore`/`set_expanded`.
pub struct DirectoryNode {
    path: String,
    driver: Arc<dyn DirectoryNodeDriver>,
    token: CancellationToken,
    state: Arc<Mutex<NodeState>>,
    read_epoch: watch::Sender<u64>,
}

impl Clone for DirectoryNode {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            driver: Arc::clone(&self.driver),
            token: self.token.clone(),
            state: Arc::clone(&self.state),
            read_epoch: self.read_epoch.clone(),
        }
    }
}

impl DirectoryNode {
    pub fn new(
        path: impl Into<String>,
        driver: Arc<dyn DirectoryNodeDriver>,
        lifetime: CancellationToken,
        restore: Vec<String>,
    ) -> Self {
        let (read_epoch, _) = watch::channel(0u64);
        Self {
            path: path.into(),
            driver,
            token: lifetime.child(),
            state: Arc::new(Mutex::new(NodeState::new(restore))),
            read_epoch,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Start observation once; readiness triggers the initial listing.
    pub fn open(&self) -> Self {
        let already_open = {
            let mut state = self.state.lock().expect("directory node poisoned");
            if state.follow.is_some() {
                true
            } else {
                let node = self.clone();
                state.follow = Some(dsh_prelude::tokio::spawn(async move {
                    node.follow().await;
                }));
                false
            }
        };
        let _ = already_open;
        self.clone()
    }

    /// Find an active node in this subtree.
    pub fn find(&self, path: &str) -> Option<DirectoryNode> {
        if path == self.path {
            return Some(self.clone());
        }
        let children: Vec<DirectoryNode> = self
            .state
            .lock()
            .expect("directory node poisoned")
            .children
            .values()
            .cloned()
            .collect();
        children.into_iter().find_map(|child| child.find(path))
    }

    /// Current direct-child nodes, keyed by absolute path.
    pub fn children(&self) -> BTreeMap<String, DirectoryNode> {
        self.state
            .lock()
            .expect("directory node poisoned")
            .children
            .clone()
    }

    /// Update the expansion preferences used by pending directory listings.
    pub fn set_expanded(&self, expanded: Vec<String>) {
        let children: Vec<DirectoryNode> = {
            let mut state = self.state.lock().expect("directory node poisoned");
            state.restore = expanded.clone();
            state.children.values().cloned().collect()
        };
        for child in children {
            child.set_expanded(expanded.clone());
        }
    }

    /// Open a direct child using this node's lifetime and automatic-refresh setting.
    pub fn expand(&self, path: &str, restore: Vec<String>) -> Option<DirectoryNode> {
        if self.token.is_cancelled() {
            return None;
        }
        let mut state = self.state.lock().expect("directory node poisoned");
        if let Some(child) = state.children.get(path) {
            return Some(child.clone());
        }
        let child = DirectoryNode::new(
            path.to_owned(),
            Arc::clone(&self.driver),
            self.token.clone(),
            restore,
        );
        {
            let mut child_state = child.state.lock().expect("directory node poisoned");
            child_state.automatic = state.automatic;
        }
        state.children.insert(path.to_owned(), child.clone());
        drop(state);
        Some(child.open())
    }

    /// Remove a child and its pending restoration preferences, awaiting the
    /// child subtree's reads and watches.
    pub fn collapse<'a>(&'a self, path: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let child = {
                let mut state = self.state.lock().expect("directory node poisoned");
                let descendant = format!("{path}/");
                state
                    .restore
                    .retain(|value| value != path && !value.starts_with(&descendant));
                state.children.remove(path)
            };
            if let Some(child) = child {
                child.close().await;
            }
        })
    }

    /// Control subtree rereads without ending subscriptions.
    pub fn set_automatic(&self, enabled: bool) {
        let (dirty, children) = {
            let mut state = self.state.lock().expect("directory node poisoned");
            state.automatic = enabled;
            (
                state.dirty,
                state.children.values().cloned().collect::<Vec<_>>(),
            )
        };
        if enabled && dirty {
            self.request_refresh();
        }
        for child in children {
            child.set_automatic(enabled);
        }
    }

    /// Queue a reread, coalescing with active work, and await the active read
    /// plus its coalesced rereads.
    pub async fn refresh(&self) {
        let ticket = self.request_refresh();
        if ticket == 0 {
            return;
        }
        let mut receiver = self.read_epoch.subscribe();
        let _ = receiver.wait_for(|epoch| *epoch >= ticket).await;
    }

    /// Refresh this node and its open descendants.
    pub fn refresh_tree<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let this = self.clone();
            let own = dsh_prelude::tokio::spawn(async move { this.refresh().await });
            let children: Vec<DirectoryNode> = self
                .state
                .lock()
                .expect("directory node poisoned")
                .children
                .values()
                .cloned()
                .collect();
            let _ = own.await;
            join_all(children.iter().map(|child| child.refresh_tree())).await;
        })
    }

    /// Cancel the active subtree and await all owned reads and watches.
    pub fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.token.cancel();
            let (follow, read, children) = {
                let mut state = self.state.lock().expect("directory node poisoned");
                (
                    state.follow.take(),
                    state.read.take(),
                    state.children.values().cloned().collect::<Vec<_>>(),
                )
            };
            if let Some(follow) = follow {
                follow.abort();
                let _ = follow.await;
            }
            if let Some(read) = read {
                read.abort();
                let _ = read.await;
            }
            join_all(children.iter().map(|child| child.close())).await;
            self.state
                .lock()
                .expect("directory node poisoned")
                .children
                .clear();
        })
    }

    /// Fire-and-forget equivalent of TypeScript `void this.refresh()`.
    fn spawn_refresh(&self) {
        self.request_refresh();
    }

    fn request_refresh(&self) -> u64 {
        if self.token.is_cancelled() {
            return 0;
        }
        let mut spawn_node = None;
        let ticket = {
            let mut state = self.state.lock().expect("directory node poisoned");
            state.dirty = true;
            if let Some(ticket) = state.reading_ticket {
                ticket
            } else {
                let ticket = state.next_ticket;
                state.next_ticket += 1;
                state.reading_ticket = Some(ticket);
                spawn_node = Some((self.clone(), ticket));
                ticket
            }
        };
        if let Some((node, ticket)) = spawn_node {
            let handle = dsh_prelude::tokio::spawn(async move {
                node.read_loop().await;
                let mut state = node.state.lock().expect("directory node poisoned");
                state.reading_ticket = None;
                state.read = None;
                drop(state);
                let _ = node.read_epoch.send(ticket);
            });
            self.state.lock().expect("directory node poisoned").read = Some(handle);
        }
        ticket
    }

    async fn follow(self) {
        let mut stream = self.driver.watch(&self.path, self.token.clone());
        while let Some(item) = stream.next().await {
            if self.token.is_cancelled() {
                return;
            }
            match item {
                Ok(_event) => {
                    let (initialized, automatic) = {
                        let mut state = self.state.lock().expect("directory node poisoned");
                        state.dirty = true;
                        (state.initialized, state.automatic)
                    };
                    if !initialized || automatic {
                        self.spawn_refresh();
                    }
                }
                Err(error) => {
                    if !self.token.is_cancelled() {
                        let initialized = self
                            .state
                            .lock()
                            .expect("directory node poisoned")
                            .initialized;
                        if !initialized {
                            self.refresh().await;
                        }
                        if !error.watch_unsupported() {
                            self.driver.failed(&self.path, error);
                        }
                    }
                    return;
                }
            }
        }
    }

    async fn read_loop(&self) {
        loop {
            {
                let mut state = self.state.lock().expect("directory node poisoned");
                state.dirty = false;
            }
            let level = self.driver.load(&self.path, self.token.clone()).await;
            if self.token.is_cancelled() {
                return;
            }
            let Some(level) = level else {
                return;
            };
            {
                self.state
                    .lock()
                    .expect("directory node poisoned")
                    .initialized = true;
            }
            let directories: BTreeSet<String> = level
                .entries
                .iter()
                .filter(|entry| entry.kind == WorkspaceEntryType::Directory)
                .map(|entry| child_path(&self.path, &entry.name))
                .collect();
            let existing: Vec<String> = self
                .state
                .lock()
                .expect("directory node poisoned")
                .children
                .keys()
                .cloned()
                .collect();
            for path in existing {
                if !directories.contains(&path) {
                    self.collapse(&path).await;
                }
            }
            let restore = self
                .state
                .lock()
                .expect("directory node poisoned")
                .restore
                .clone();
            for path in &directories {
                if restore.iter().any(|restored| restored == path) {
                    self.expand(path, restore.clone());
                }
            }
            self.state
                .lock()
                .expect("directory node poisoned")
                .restore
                .clear();
            let read_again = {
                let state = self.state.lock().expect("directory node poisoned");
                state.dirty && state.automatic && !self.token.is_cancelled()
            };
            if !read_again {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    struct Script {
        levels: StdMutex<Vec<DirLevel>>,
        loads: StdMutex<Vec<String>>,
    }

    #[async_trait]
    impl DirectoryNodeDriver for Script {
        async fn load(&self, path: &str, _signal: CancellationToken) -> Option<DirLevel> {
            self.loads.lock().unwrap().push(path.to_owned());
            Some(
                self.levels
                    .lock()
                    .unwrap()
                    .first()
                    .cloned()
                    .unwrap_or_default(),
            )
        }

        fn watch(&self, _path: &str, _signal: CancellationToken) -> DirectoryWatchStream {
            Box::pin(dsh_prelude::futures::stream::pending())
        }

        fn failed(&self, _path: &str, _error: DirectoryWatchError) {}
    }

    #[test]
    fn close_cancels_and_clears_subtree() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let driver = Arc::new(Script {
                levels: StdMutex::new(vec![DirLevel {
                    entries: vec![crate::units::u162c::store::WorkspaceDirectoryEntry {
                        name: "src".into(),
                        kind: WorkspaceEntryType::Directory,
                        size: None,
                    }],
                    truncated: false,
                }]),
                loads: StdMutex::new(Vec::new()),
            });
            let lifetime = CancellationToken::new();
            let root = DirectoryNode::new("/w", driver.clone(), lifetime, vec!["/w/src".into()]);
            let _open = root.open();
            root.refresh().await;
            assert!(root.find("/w/src").is_some());
            root.close().await;
            assert!(root.children().is_empty());
            assert!(root.expand("/w/src", vec![]).is_none());
        });
    }
}
