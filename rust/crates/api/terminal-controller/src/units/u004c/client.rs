//! Client terminal model service; views are keyed independently from Host terminal identities.

use super::bindings::TerminalBindings;
use super::close_requests::{TerminalCloseRequest, TerminalCloseRequests};
use super::inventory::TerminalInventory;
use super::model::{TerminalRetain, TerminalView};
use super::remote::TerminalRemote;
use super::retention::TerminalWindowHold;
use super::roster::{TerminalRosterListener, TerminalRosterWatch, TerminalRosters};
use super::shell_preference::{preferred_shell, remember_shell};
use super::storage::KeyValueStorage;
use super::store::SnapshotStore;
use crate::units::u004b::types::{SessionId, TerminalShell, WebTerminalId, WebTerminalInfo};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Host-discovered shell menu with the browser's remembered available choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLaunchShells {
    pub shells: Vec<TerminalShell>,
    pub selected_shell: Option<String>,
}

/// A failed background close that can be retried without restoring its tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCloseFailure {
    pub id: WebTerminalId,
    pub title: String,
    pub message: String,
}

/// Terminal-kind tab membership supplied by the sidebar layout owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalOpenTab {
    pub session_id: SessionId,
    pub tab_id: String,
    pub content_id: String,
}

/// Session and occurrence lookup, independent tab and terminal identities and background cleanup.
pub struct ClientTerminals {
    pub close_failures: SnapshotStore<Vec<TerminalCloseFailure>>,
    remote: Arc<dyn TerminalRemote>,
    storage: Arc<dyn KeyValueStorage>,
    requests: Arc<TerminalCloseRequests>,
    closing: Mutex<HashSet<WebTerminalId>>,
    closed: Mutex<HashSet<WebTerminalId>>,
    disposed: Mutex<bool>,
    views: Mutex<HashMap<SessionId, HashMap<String, Arc<TerminalView>>>>,
    inventories: Mutex<HashMap<SessionId, Arc<TerminalInventory>>>,
    bindings: Arc<TerminalBindings>,
    holds: Mutex<HashMap<SessionId, HashMap<WebTerminalId, Arc<TerminalWindowHold>>>>,
    rosters: Arc<TerminalRosters>,
    adopted: Mutex<HashSet<WebTerminalId>>,
    open_tabs: Mutex<Vec<TerminalOpenTab>>,
    runtime: dsh_prelude::tokio::runtime::Handle,
}

impl ClientTerminals {
    pub fn start(remote: Arc<dyn TerminalRemote>, storage: Arc<dyn KeyValueStorage>) -> Arc<Self> {
        let runtime = dsh_prelude::tokio::runtime::Handle::current();
        let requests = Arc::new(TerminalCloseRequests::new(Arc::clone(&storage)));
        let closed: HashSet<_> = requests
            .pending()
            .into_iter()
            .map(|request| request.id)
            .collect();
        let storage_for_bindings = Arc::clone(&storage);
        let service: Arc<Self> = Arc::new_cyclic(|weak_service: &std::sync::Weak<Self>| {
            let roster_service = weak_service.clone();
            Self {
                close_failures: SnapshotStore::new(Vec::new()),
                remote: Arc::clone(&remote),
                storage,
                requests,
                closing: Mutex::new(HashSet::new()),
                closed: Mutex::new(closed),
                disposed: Mutex::new(false),
                views: Mutex::new(HashMap::new()),
                inventories: Mutex::new(HashMap::new()),
                bindings: Arc::new(TerminalBindings::new(storage_for_bindings)),
                holds: Mutex::new(HashMap::new()),
                rosters: TerminalRosters::new(
                    runtime.clone(),
                    Arc::clone(&remote),
                    Arc::new(move |session, terminals| {
                        if let Some(service) = roster_service.upgrade() {
                            if let Some(inventory) = service
                                .inventories
                                .lock()
                                .expect("client terminal inventories poisoned")
                                .get(session)
                            {
                                inventory.reconcile(terminals);
                            }
                        }
                    }),
                    Arc::new(
                        |error| dsh_prelude::tracing::warn!(error = %error, "Terminal roster failed"),
                    ),
                ),
                adopted: Mutex::new(HashSet::new()),
                open_tabs: Mutex::new(Vec::new()),
                runtime,
            }
        });
        for request in service.requests.pending() {
            service.cleanup(request, None);
        }
        service
    }

    /// Return the stable model for one sidebar occurrence.
    pub fn view(
        self: &Arc<Self>,
        session: &SessionId,
        key: &str,
        content_id: &str,
        terminal_id: Option<WebTerminalId>,
        shell_path: Option<String>,
    ) -> Arc<TerminalView> {
        let mut views = self.views.lock().expect("client terminal views poisoned");
        let session_views = views.entry(session.clone()).or_default();
        if let Some(view) = session_views.get(key) {
            return Arc::clone(view);
        }
        let saved = terminal_id.or_else(|| self.bindings.get(session, content_id));
        let id = saved
            .clone()
            .unwrap_or_else(|| dsh_prelude::uuid::Uuid::new_v4().to_string());
        self.bindings.set(session, content_id, &id);
        let retain_service = Arc::clone(self);
        let retain_session = session.clone();
        let retain_id = id.clone();
        let retain: TerminalRetain = Arc::new(move |cancellation| {
            let hold = retain_service.hold(&retain_session, &retain_id);
            Box::pin(async move { hold.ready(&cancellation).await })
        });
        let view = TerminalView::new(
            session.clone(),
            Arc::clone(&self.remote),
            self.inventory(session),
            Arc::clone(&self.storage),
            id.clone(),
            saved.is_none(),
            shell_path,
            retain,
        );
        session_views.insert(key.into(), Arc::clone(&view));
        drop(views);
        self.reconcile_holds();
        let refresh = Arc::clone(&view);
        self.runtime.spawn(async move {
            let _ = refresh.refresh().await;
        });
        view
    }

    /// Watch one Session's retained terminals; every watcher in this window shares one Host stream.
    pub fn watch(
        self: &Arc<Self>,
        session: &SessionId,
        listener: TerminalRosterListener,
    ) -> TerminalRosterWatch {
        self.rosters.watch(session, listener)
    }

    /// Read the Host terminal a tab's content is bound to in this window.
    pub fn bound_terminal(&self, session: &SessionId, content_id: &str) -> Option<WebTerminalId> {
        self.bindings.get(session, content_id)
    }

    /// Bind a just-opened tab to an existing Host terminal so reload and later mounts attach to it.
    pub fn bind(&self, session: &SessionId, content_id: &str, id: &WebTerminalId) {
        self.bindings.set(session, content_id, id);
        self.adopted
            .lock()
            .expect("client terminal adopted poisoned")
            .insert(id.clone());
        self.reconcile_holds();
    }

    /// Report whether this window already shows, binds or is closing a terminal.
    pub fn is_represented(&self, session: &SessionId, id: &WebTerminalId) -> bool {
        if self
            .adopted
            .lock()
            .expect("client terminal adopted poisoned")
            .contains(id)
            || self
                .closed
                .lock()
                .expect("client terminal closed poisoned")
                .contains(id)
            || self
                .closing
                .lock()
                .expect("client terminal closing poisoned")
                .contains(id)
        {
            return true;
        }
        if self
            .views
            .lock()
            .expect("client terminal views poisoned")
            .get(session)
            .is_some_and(|views| views.values().any(|view| view.id == *id))
        {
            return true;
        }
        self.open_tabs
            .lock()
            .expect("client terminal tabs poisoned")
            .iter()
            .any(|tab| {
                tab.session_id == *session
                    && self.bindings.get(&tab.session_id, &tab.content_id).as_ref() == Some(id)
            })
    }

    fn inventory(&self, session: &SessionId) -> Arc<TerminalInventory> {
        if let Some(inventory) = self
            .inventories
            .lock()
            .expect("client terminal inventories poisoned")
            .get(session)
        {
            return Arc::clone(inventory);
        }
        let remote = Arc::clone(&self.remote);
        let session_for_load = session.clone();
        let inventory = TerminalInventory::start(Arc::new(move || {
            let remote = Arc::clone(&remote);
            let session = session_for_load.clone();
            Box::pin(async move { remote.list(&session).await })
        }));
        self.inventories
            .lock()
            .expect("client terminal inventories poisoned")
            .insert(session.clone(), Arc::clone(&inventory));
        inventory
    }

    /// Discover available launch choices on demand without allocating a PTY.
    pub async fn launch_shells(
        &self,
        session: &SessionId,
        cancellation: &crate::units::u004b::signal::CancelToken,
    ) -> Result<TerminalLaunchShells, String> {
        let shells = self.remote.shells(session, cancellation).await?;
        let previous = preferred_shell(self.storage.as_ref());
        Ok(TerminalLaunchShells {
            selected_shell: shells
                .iter()
                .find(|shell| Some(&shell.path) == previous.as_ref())
                .or_else(|| shells.first())
                .map(|shell| shell.path.clone()),
            shells,
        })
    }

    /// Remember the guide selection before allocating its terminal tab.
    pub fn select_shell(&self, path: &str) {
        remember_shell(self.storage.as_ref(), path);
    }

    /// Save a close intent and release the tab immediately; cleanup outlives UI unmount and reload.
    pub fn close(
        self: &Arc<Self>,
        session: &SessionId,
        key: &str,
        content_id: &str,
        terminal_id: Option<WebTerminalId>,
    ) {
        let view = self
            .views
            .lock()
            .expect("client terminal views poisoned")
            .get(session)
            .and_then(|views| views.get(key).cloned());
        let id = view
            .as_ref()
            .map(|view| view.id.clone())
            .or(terminal_id)
            .or_else(|| self.bindings.get(session, content_id));
        let Some(id) = id else { return };
        let request = TerminalCloseRequest {
            session_id: session.clone(),
            id: id.clone(),
            title: view
                .as_ref()
                .and_then(|view| view.state.get_snapshot().title)
                .unwrap_or_else(|| key.into()),
        };
        self.closed
            .lock()
            .expect("client terminal closed poisoned")
            .insert(id.clone());
        self.requests.save(request.clone());
        self.bindings.delete(session, content_id);
        {
            let mut all_views = self.views.lock().expect("client terminal views poisoned");
            let remove_session = if let Some(views) = all_views.get_mut(session) {
                views.remove(key);
                views.is_empty()
            } else {
                false
            };
            if remove_session {
                all_views.remove(session);
            }
        }
        self.cleanup(request, view);
        self.reconcile_holds();
    }

    /// Reconcile this window's open terminal occurrences, including dormant saved Sessions.
    pub fn retain_tabs(&self, tabs: Vec<TerminalOpenTab>) {
        *self
            .open_tabs
            .lock()
            .expect("client terminal tabs poisoned") = tabs;
        self.reconcile_holds();
    }

    fn hold(&self, session: &SessionId, id: &WebTerminalId) -> Arc<TerminalWindowHold> {
        let mut holds = self.holds.lock().expect("client terminal holds poisoned");
        let session_holds = holds.entry(session.clone()).or_default();
        if let Some(existing) = session_holds.get(id) {
            if !existing.failed() {
                return Arc::clone(existing);
            }
        }
        let hold = TerminalWindowHold::start(
            self.runtime.clone(),
            Arc::clone(&self.remote),
            session.clone(),
            id.clone(),
        );
        session_holds.insert(id.clone(), Arc::clone(&hold));
        hold
    }

    fn reconcile_holds(&self) {
        if *self
            .disposed
            .lock()
            .expect("client terminal disposed poisoned")
        {
            return;
        }
        let mut wanted: HashMap<SessionId, HashSet<WebTerminalId>> = HashMap::new();
        for tab in self
            .open_tabs
            .lock()
            .expect("client terminal tabs poisoned")
            .iter()
        {
            let Some(id) = self.bindings.get(&tab.session_id, &tab.content_id) else {
                continue;
            };
            if self
                .closed
                .lock()
                .expect("client terminal closed poisoned")
                .contains(&id)
            {
                continue;
            }
            wanted
                .entry(tab.session_id.clone())
                .or_default()
                .insert(id.clone());
            let view_info = self
                .views
                .lock()
                .expect("client terminal views poisoned")
                .get(&tab.session_id)
                .and_then(|views| {
                    views
                        .get(&tab.tab_id)
                        .map(|view| view.state.get_snapshot().info.is_some())
                });
            if view_info != Some(false) {
                let has_hold = self
                    .holds
                    .lock()
                    .expect("client terminal holds poisoned")
                    .get(&tab.session_id)
                    .is_some_and(|holds| holds.contains_key(&id));
                if !has_hold {
                    self.hold(&tab.session_id, &id);
                }
            }
        }
        let mut holds = self.holds.lock().expect("client terminal holds poisoned");
        let mut releasing = Vec::new();
        for (session, session_holds) in holds.iter_mut() {
            let unwanted: Vec<_> = session_holds
                .iter()
                .filter(|(id, _)| !wanted.get(session).is_some_and(|ids| ids.contains(*id)))
                .map(|(id, _)| id.clone())
                .collect();
            for id in unwanted {
                if let Some(hold) = session_holds.remove(&id) {
                    releasing.push(hold);
                }
            }
        }
        holds.retain(|_, session_holds| !session_holds.is_empty());
        drop(holds);
        for hold in releasing {
            self.runtime.spawn(async move { hold.dispose().await });
        }
    }

    /// Read shared Session discovery without a live view or unfinished close.
    pub async fn recover(
        &self,
        session: &SessionId,
        refresh: bool,
    ) -> Result<Vec<WebTerminalInfo>, String> {
        let inventory = self.inventory(session);
        let available = inventory.read(refresh).await?;
        let held: HashSet<_> = self
            .views
            .lock()
            .expect("client terminal views poisoned")
            .get(session)
            .map(|views| views.values().map(|view| view.id.clone()).collect())
            .unwrap_or_default();
        let closing: HashSet<_> = self
            .requests
            .pending()
            .into_iter()
            .map(|request| request.id)
            .collect();
        let closed = self.closed.lock().expect("client terminal closed poisoned");
        Ok(available
            .into_values()
            .filter(|info| {
                !held.contains(&info.id)
                    && !closing.contains(&info.id)
                    && !closed.contains(&info.id)
            })
            .collect())
    }

    /// Retry a saved close request without reopening its tab.
    pub fn retry_close(self: &Arc<Self>, id: &WebTerminalId) {
        if let Some(record) = self
            .requests
            .pending()
            .into_iter()
            .find(|item| item.id == *id)
        {
            self.cleanup(record, None);
        }
    }

    fn cleanup(self: &Arc<Self>, record: TerminalCloseRequest, view: Option<Arc<TerminalView>>) {
        if self
            .closing
            .lock()
            .expect("client terminal closing poisoned")
            .contains(&record.id)
            || *self
                .disposed
                .lock()
                .expect("client terminal disposed poisoned")
        {
            return;
        }
        self.close_failures.set(
            self.close_failures
                .get_snapshot()
                .into_iter()
                .filter(|failure| failure.id != record.id)
                .collect(),
        );
        self.closing
            .lock()
            .expect("client terminal closing poisoned")
            .insert(record.id.clone());
        let service = Arc::clone(self);
        self.runtime.spawn(async move {
            let result = async {
                if let Some(view) = view.as_ref() {
                    view.close().await?;
                } else {
                    service.remote.close(&record.session_id, &record.id).await?;
                }
                if let Some(inventory) = service
                    .inventories
                    .lock()
                    .expect("client terminal inventories poisoned")
                    .get(&record.session_id)
                {
                    inventory.remove(&record.id);
                }
                service.requests.remove(&record.id);
                Ok::<(), String>(())
            }
            .await;
            if let Err(error) = result {
                if error.contains("session/not-found") {
                    service.requests.remove(&record.id);
                } else if !*service
                    .disposed
                    .lock()
                    .expect("client terminal disposed poisoned")
                {
                    let mut failures = service.close_failures.get_snapshot();
                    failures.push(TerminalCloseFailure {
                        id: record.id.clone(),
                        title: record.title.clone(),
                        message: error,
                    });
                    service.close_failures.set(failures);
                }
            }
            if let Some(view) = view {
                view.dispose().await;
            }
            service
                .closing
                .lock()
                .expect("client terminal closing poisoned")
                .remove(&record.id);
        });
    }

    /// Stop Client work on plugin unload without closing Host terminals.
    pub async fn dispose(&self) {
        *self
            .disposed
            .lock()
            .expect("client terminal disposed poisoned") = true;
        let views: Vec<_> = self
            .views
            .lock()
            .expect("client terminal views poisoned")
            .drain()
            .flat_map(|(_, views)| views.into_values())
            .collect();
        for view in views {
            view.dispose().await;
        }
        self.bindings.clear();
        let holds: Vec<_> = self
            .holds
            .lock()
            .expect("client terminal holds poisoned")
            .drain()
            .flat_map(|(_, holds)| holds.into_values())
            .collect();
        for hold in holds {
            hold.dispose().await;
        }
        self.rosters.dispose().await;
    }
}
