//! Session-owned terminal discovery shared across view occurrences.

use crate::units::u004b::types::{WebTerminalId, WebTerminalInfo};
use dsh_prelude::futures::future::{BoxFuture, FutureExt, Shared};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

pub type InventoryMap = BTreeMap<WebTerminalId, WebTerminalInfo>;
pub type InventoryResult = Result<InventoryMap, String>;
pub type InventoryLoad =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Vec<WebTerminalInfo>, String>> + Send + Sync>;
type SharedInventory = Shared<BoxFuture<'static, InventoryResult>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadKind {
    Unloaded,
    Ready,
    Failed,
    Disposed,
}

#[derive(Debug)]
struct LoadingState {
    generation: u64,
    future: SharedInventory,
    updates: BTreeMap<WebTerminalId, Option<WebTerminalInfo>>,
    /// Terminals of the latest whole roster received while loading; the response keeps no other unchanged terminal.
    roster: Option<BTreeSet<WebTerminalId>>,
}

#[derive(Debug)]
struct InventoryState {
    kind: LoadKind,
    items: InventoryMap,
    failure: Option<String>,
    loading: Option<LoadingState>,
    generation: u64,
    pending: usize,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self {
            kind: LoadKind::Unloaded,
            items: BTreeMap::new(),
            failure: None,
            loading: None,
            generation: 0,
            pending: 0,
        }
    }
}

/// One Session's cached list, retained failures and in-flight mutation reconciliation.
pub struct TerminalInventory {
    load: InventoryLoad,
    state: Arc<Mutex<InventoryState>>,
}

impl TerminalInventory {
    pub fn start(load: InventoryLoad) -> Arc<Self> {
        Arc::new(Self {
            load,
            state: Arc::new(Mutex::new(InventoryState::default())),
        })
    }

    /// Read the cached list or join its single in-flight request.
    pub async fn read(self: &Arc<Self>, refresh: bool) -> InventoryResult {
        let existing = {
            let state = self.state.lock().expect("terminal inventory poisoned");
            match state.kind {
                LoadKind::Disposed => return Err("Terminal inventory disposed".into()),
                LoadKind::Ready if !refresh => return Ok(state.items.clone()),
                LoadKind::Failed if !refresh => {
                    return Err(state
                        .failure
                        .clone()
                        .unwrap_or_else(|| "Terminal discovery failed".into()));
                }
                _ => state.loading.as_ref().map(|loading| loading.future.clone()),
            }
        };
        if let Some(existing) = existing {
            return existing.await;
        }

        let (future, generation) = {
            let mut state = self.state.lock().expect("terminal inventory poisoned");
            if state.kind == LoadKind::Disposed {
                return Err("Terminal inventory disposed".into());
            }
            state.generation += 1;
            let generation = state.generation;
            state.pending += 1;
            (generation, generation)
        };
        let inventory = Arc::clone(self);
        let load_state = Arc::clone(&self.state);
        let load = Arc::clone(&self.load);
        let task = async move {
            let result = load().await;
            inventory.complete_load(generation, result).await
        }
        .boxed()
        .shared();
        {
            let mut state = load_state.lock().expect("terminal inventory poisoned");
            state.kind = LoadKind::Unloaded;
            state.loading = Some(LoadingState {
                generation,
                future: task.clone(),
                updates: BTreeMap::new(),
                roster: None,
            });
        }
        // Shared futures are lazy. Drive the shared request even if the first caller drops, mirroring promise eagerness.
        let driver = task.clone();
        dsh_prelude::tokio::spawn(async move {
            let _ = driver.await;
        });
        let _ = future;
        task.await
    }

    async fn complete_load(
        self: Arc<Self>,
        generation: u64,
        result: Result<Vec<WebTerminalInfo>, String>,
    ) -> InventoryResult {
        enum Action {
            Publish(InventoryMap),
            Fail(String),
            Restart(Option<SharedInventory>),
            Disposed,
        }
        let action = {
            let mut state = self.state.lock().expect("terminal inventory poisoned");
            state.pending = state.pending.saturating_sub(1);
            if state.kind == LoadKind::Disposed {
                Action::Disposed
            } else if state
                .loading
                .as_ref()
                .is_none_or(|loading| loading.generation != generation)
            {
                Action::Restart(state.loading.as_ref().map(|loading| loading.future.clone()))
            } else {
                match result {
                    Ok(list) => {
                        let loading = state.loading.take().expect("loading checked");
                        let mut items: InventoryMap = list
                            .into_iter()
                            .map(|info| (info.id.clone(), info))
                            .collect();
                        if let Some(roster) = loading.roster {
                            let ids: Vec<_> = items.keys().cloned().collect();
                            for id in ids {
                                if !roster.contains(&id) && !loading.updates.contains_key(&id) {
                                    items.remove(&id);
                                }
                            }
                        }
                        for (id, update) in loading.updates {
                            match update {
                                Some(info) => {
                                    items.insert(id, info);
                                }
                                None => {
                                    items.remove(&id);
                                }
                            }
                        }
                        state.items = items.clone();
                        state.kind = LoadKind::Ready;
                        state.failure = None;
                        Action::Publish(items)
                    }
                    Err(error) => {
                        state.loading = None;
                        state.kind = LoadKind::Failed;
                        state.failure = Some(error.clone());
                        Action::Fail(error)
                    }
                }
            }
        };
        match action {
            Action::Publish(items) => Ok(items),
            Action::Fail(error) => Err(error),
            Action::Disposed => Err("Terminal inventory disposed".into()),
            Action::Restart(Some(replacement)) => replacement.await,
            Action::Restart(None) => {
                Err("Terminal discovery was replaced before it started".into())
            }
        }
    }

    /// Preserve acknowledged mutations and attachment metadata across a pending list response.
    pub fn update(&self, info: WebTerminalInfo) {
        let mut state = self.state.lock().expect("terminal inventory poisoned");
        if state.kind == LoadKind::Disposed {
            return;
        }
        let id = info.id.clone();
        state.items.insert(id.clone(), info.clone());
        if let Some(loading) = state.loading.as_mut() {
            loading.updates.insert(id, Some(info));
        }
    }

    /// Remove a terminal after confirmed closure or unavailability.
    pub fn remove(&self, id: &WebTerminalId) {
        let mut state = self.state.lock().expect("terminal inventory poisoned");
        if state.kind == LoadKind::Disposed {
            return;
        }
        state.items.remove(id);
        if let Some(loading) = state.loading.as_mut() {
            loading.updates.insert(id.clone(), None);
        }
    }

    /// Apply a whole Host roster: listed terminals update their metadata and the others leave the list.
    pub fn reconcile(&self, terminals: &[WebTerminalInfo]) {
        let mut state = self.state.lock().expect("terminal inventory poisoned");
        if state.kind == LoadKind::Disposed {
            return;
        }
        let listed: BTreeSet<_> = terminals.iter().map(|info| info.id.clone()).collect();
        let current: Vec<_> = state.items.keys().cloned().collect();
        for id in current {
            if !listed.contains(&id) {
                state.items.remove(&id);
                if let Some(loading) = state.loading.as_mut() {
                    loading.updates.insert(id, None);
                }
            }
        }
        for info in terminals {
            state.items.insert(info.id.clone(), info.clone());
            if let Some(loading) = state.loading.as_mut() {
                loading.updates.insert(info.id.clone(), Some(info.clone()));
            }
        }
        if let Some(loading) = state.loading.as_mut() {
            loading.roster = Some(listed);
        }
    }

    /// Replace discovery after a connection change; never discover a Session that has not needed a list.
    pub async fn reset(self: &Arc<Self>) -> Option<InventoryResult> {
        {
            let mut state = self.state.lock().expect("terminal inventory poisoned");
            if matches!(state.kind, LoadKind::Unloaded | LoadKind::Disposed)
                && state.loading.is_none()
            {
                return None;
            }
            state.kind = LoadKind::Unloaded;
            state.loading = None;
        }
        Some(self.read(true).await)
    }

    /// Discard metadata and prevent late responses from publishing.
    pub async fn dispose(&self) {
        {
            let mut state = self.state.lock().expect("terminal inventory poisoned");
            state.kind = LoadKind::Disposed;
            state.loading = None;
            state.items.clear();
        }
        // Requests are driven to completion by their spawned drivers. They settle promptly unless the underlying
        // transport leaves them pending; there is no cancellation hook in the oracle's load callback either.
    }
}
