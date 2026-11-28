//! The navigator's business face outside the native render tree.
//!
//! This is the platform-neutral port of `face.ts`. Browser-only DOM objects are
//! replaced by opaque native element handles and a narrow `FilesNativeHost`
//! adapter; pane lifetime, listing ownership, reveal, search, scroll/focus
//! handoff, and navigation decisions remain implemented here rather than in GPUI.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::async_trait;
use serde_json::json;

use super::directory_node::{
    DirectoryNode, DirectoryNodeDriver, DirectoryWatchError, DirectoryWatchStream,
};
use super::navigator_layout::FILL_BELOW;
use super::remote::{HostObservable, ListWorkspaceDirectory, WatchWorkspaceDirectory};
use super::search_preferences::WorkspaceSearchPreferenceBook;
use crate::units::u162c::cancellation::CancellationToken;
use crate::units::u162c::search_rules::{
    WorkspaceSearchPreferences, WorkspaceSearchPreferencesPatch, enabled_paths,
};
use crate::units::u162c::search_tree::build_search_tree;
use crate::units::u162c::search_workspace::SearchWorkspace;
use crate::units::u162c::store::{
    DirLevel, FilesSearchResult, FilesStore, PaneId, RemoteFailure, RemoteResult, SessionId, TabId,
    child_path, locate_file, relative_file_of,
};

/// Opaque native element handle. GPUI adapters use stable focus/entity ids here.
pub type ElementHandle = String;

/// Native host services that replace the browser's focus, scroll, layout, and
/// media-query primitives. Implementations are adapters only; decisions stay in `FilesFace`.
pub trait FilesNativeHost: Send + Sync {
    fn focus_search(&self, pane_id: &str, input: &ElementHandle);
    fn focus_tree(
        &self,
        pane_id: &str,
        body: Option<&ElementHandle>,
        current: Option<&ElementHandle>,
    );
    fn focus_toggle(&self, pane_id: &str, toggle: &ElementHandle);
    fn scroll_body_to_top(&self, pane_id: &str, body: &ElementHandle);
    fn set_body_scroll_top(&self, pane_id: &str, body: &ElementHandle, scroll_top: f64);
    fn scroll_current_into_view(&self, pane_id: &str, row: &ElementHandle);
    fn navigator_contains_focus(&self, pane_id: &str, navigator: &ElementHandle) -> bool;
    fn body_contains_focus(&self, pane_id: &str, body: &ElementHandle) -> bool;
    fn input_has_focus(&self, pane_id: &str, input: &ElementHandle) -> bool;
    /// Observe the laid-out row and return the unobserve operation. The adapter
    /// reports measurements through `FilesFace::row_width_reported` and Escape
    /// through `FilesFace::escape_in_row` after applying native event filtering.
    fn observe_navigator(
        &self,
        pane_id: &str,
        navigator: &ElementHandle,
        closable: bool,
    ) -> Box<dyn Fn() + Send + Sync>;
    fn fullscreen_viewport(&self) -> bool;
    fn focus_is_in_covered_content(&self, pane_id: &str, navigator: &ElementHandle) -> bool;
    fn resize_edge_has_focus_or_was_blurred(&self, pane_id: &str) -> bool;
    fn resize_edge_still_visible(&self, pane_id: &str) -> bool;
}

/// Navigation fact published for a sidebar tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarRightTabNavigation {
    pub revision: u64,
    pub address: String,
}

type NavigationOf =
    Arc<dyn Fn(SessionId, TabId) -> Arc<HostObservable<SidebarRightTabNavigation>> + Send + Sync>;
type CanOpenObservable = Arc<HostObservable<Arc<dyn Fn(&str) -> bool + Send + Sync>>>;

struct Following {
    cwd: String,
    seen: WorkspaceSearchPreferences,
    stop: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusTarget {
    Tree,
    Search,
}

struct DrawnBody {
    body: ElementHandle,
    address: String,
}

struct PaneRecord {
    generation: u64,
    lifetime: Option<CancellationToken>,
    mounts: usize,
    tabs: BTreeSet<TabId>,
    holds: usize,
    root: Option<DirectoryNode>,
    scroll_top: f64,
    search_scroll_top: f64,
    search_query: String,
    following: Option<Following>,
    searching: Option<(u64, CancellationToken)>,
    input: Option<ElementHandle>,
    revealed: Option<String>,
    revealing: Option<String>,
    drawn: Option<DrawnBody>,
    current: Option<ElementHandle>,
    scroll_to_current: bool,
    focus: Option<FocusTarget>,
    show: bool,
    width: Arc<dsh_client_store::units::u139b::SnapshotStore<Option<f64>>>,
    navigator: Option<ElementHandle>,
    closable: bool,
    filling: bool,
    unobserve: Option<Box<dyn Fn() + Send + Sync>>,
    toggle: Option<ElementHandle>,
}

impl PaneRecord {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            lifetime: None,
            mounts: 0,
            tabs: BTreeSet::new(),
            holds: 0,
            root: None,
            scroll_top: 0.0,
            search_scroll_top: 0.0,
            search_query: String::new(),
            following: None,
            searching: None,
            input: None,
            revealed: None,
            revealing: None,
            drawn: None,
            current: None,
            scroll_to_current: false,
            focus: None,
            show: false,
            width: Arc::new(dsh_client_store::units::u139b::SnapshotStore::new(
                None,
                dsh_client_store::units::u139b::FlushMode::Sync,
                None,
            )),
            navigator: None,
            closable: false,
            filling: false,
            unobserve: None,
            toggle: None,
        }
    }
}

struct TabHome {
    pane_id: PaneId,
    mounts: usize,
    revision: u64,
    navigation: Arc<HostObservable<SidebarRightTabNavigation>>,
    unsubscribe: Option<Box<dyn Fn() + Send + Sync>>,
}

/// Release returned by `attach`, `place_beside`, and `hold`. Dropping it is the
/// native equivalent of React effect cleanup; calling `release` is explicit.
pub struct ReleaseGuard {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl ReleaseGuard {
    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
        }
    }

    pub fn noop() -> Self {
        Self::new(|| {})
    }

    pub fn release(mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl Drop for ReleaseGuard {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

/// Directory driver connecting one pane's `DirectoryNode` to the face's store
/// writes and Host listing/watch capabilities.
struct FaceDirectoryDriver {
    face: Weak<FilesFace>,
    pane_id: PaneId,
    root_path: String,
}

#[async_trait]
impl DirectoryNodeDriver for FaceDirectoryDriver {
    async fn load(&self, path: &str, signal: CancellationToken) -> Option<DirLevel> {
        let Some(face) = self.face.upgrade() else {
            return None;
        };
        if signal.is_cancelled() {
            return None;
        }
        face.store.loading(&self.pane_id, path);
        let result = face
            .list
            .list(face.session_id.clone(), path.to_owned(), signal.clone())
            .await;
        if signal.is_cancelled() {
            return None;
        }
        match result {
            RemoteResult::Ok(level) => {
                face.store.loaded(&self.pane_id, path, level.clone());
                Some(level)
            }
            RemoteResult::Err(failure) => {
                face.store.failed(&self.pane_id, path, failure);
                None
            }
        }
    }

    fn watch(&self, path: &str, signal: CancellationToken) -> DirectoryWatchStream {
        self.face.upgrade().map_or_else(
            || Box::pin(dsh_prelude::futures::stream::empty()) as DirectoryWatchStream,
            |face| face.watch.watch(path, signal),
        )
    }

    fn failed(&self, path: &str, error: DirectoryWatchError) {
        let Some(face) = self.face.upgrade() else {
            return;
        };
        if face.root_is_current(&self.pane_id, &self.root_path) {
            face.store.failed(
                &self.pane_id,
                path,
                RemoteFailure::new("gateway/internal", error.message, json!({})),
            );
        }
    }
}

/// Session-bound injected files face. Construct through [`FilesFace::new`];
/// orchestration methods take `&Arc<Self>` because their asynchronous work must
/// verify that it is still the latest operation before writing.
pub struct FilesFace {
    session_id: SessionId,
    store: FilesStore,
    list: ListWorkspaceDirectory,
    watch: WatchWorkspaceDirectory,
    can_open: CanOpenObservable,
    navigation_of: NavigationOf,
    search: SearchWorkspace,
    preferences: Arc<WorkspaceSearchPreferenceBook>,
    host: Arc<dyn FilesNativeHost>,
    panes: Mutex<BTreeMap<PaneId, PaneRecord>>,
    homes: Mutex<BTreeMap<TabId, TabHome>>,
    batching: AtomicBool,
    next_pane_generation: AtomicU64,
    next_search_generation: AtomicU64,
}

impl FilesFace {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: SessionId,
        store: FilesStore,
        list: ListWorkspaceDirectory,
        watch: WatchWorkspaceDirectory,
        can_open: CanOpenObservable,
        navigation_of: NavigationOf,
        search: SearchWorkspace,
        preferences: Arc<WorkspaceSearchPreferenceBook>,
        host: Arc<dyn FilesNativeHost>,
    ) -> Arc<Self> {
        let face = Arc::new(Self {
            session_id,
            store,
            list,
            watch,
            can_open,
            navigation_of,
            search,
            preferences,
            host,
            panes: Mutex::new(BTreeMap::new()),
            homes: Mutex::new(BTreeMap::new()),
            batching: AtomicBool::new(false),
            next_pane_generation: AtomicU64::new(1),
            next_search_generation: AtomicU64::new(1),
        });
        let weak = Arc::downgrade(&face);
        face.store.subscribe(Box::new(move || {
            if let Some(face) = weak.upgrade() {
                if !face.batching.load(Ordering::SeqCst) {
                    dsh_prelude::tokio::spawn(async move {
                        dsh_prelude::tokio::task::yield_now().await;
                        face.reveal();
                    });
                }
            }
        }));
        face
    }

    pub fn store(&self) -> FilesStore {
        self.store.clone()
    }

    pub fn can_open_hook(&self) -> CanOpenObservable {
        Arc::clone(&self.can_open)
    }

    pub fn row_width(
        &self,
        pane_id: &str,
    ) -> Arc<dsh_client_store::units::u139b::SnapshotStore<Option<f64>>> {
        let mut panes = self.panes.lock().expect("files panes poisoned");
        Arc::clone(&self.record_locked(&mut panes, pane_id).width)
    }

    pub fn search_preferences_hook(
        &self,
        cwd: &str,
    ) -> Arc<super::search_preferences::WorkspacePreferenceSource> {
        self.preferences.source(cwd)
    }

    fn record_locked<'a>(
        &self,
        panes: &'a mut BTreeMap<PaneId, PaneRecord>,
        pane_id: &str,
    ) -> &'a mut PaneRecord {
        if !panes.contains_key(pane_id) {
            let generation = self.next_pane_generation.fetch_add(1, Ordering::SeqCst);
            panes.insert(pane_id.to_owned(), PaneRecord::new(generation));
        }
        panes.get_mut(pane_id).expect("record inserted")
    }

    fn root_is_current(&self, pane_id: &str, root_path: &str) -> bool {
        self.panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .and_then(|pane| pane.root.as_ref())
            .is_some_and(|root| root.path() == root_path)
    }

    fn deferred(job: impl FnOnce() + Send + 'static) {
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::task::yield_now().await;
            job();
        });
    }

    fn forget(&self, pane_id: &str, generation: u64) {
        let taken = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if panes
                .get(pane_id)
                .is_some_and(|pane| pane.generation != generation)
            {
                return;
            }
            panes.remove(pane_id)
        };
        if let Some(mut pane) = taken {
            if let Some(token) = &pane.lifetime {
                token.cancel();
            }
            if let Some(root) = pane.root.take() {
                dsh_prelude::tokio::spawn(async move { root.close().await });
            }
            if let Some(unobserve) = pane.unobserve.take() {
                unobserve();
            }
            Self::end_search_record(&mut pane);
            self.store.forget(pane_id);
        }
    }

    fn settle_now_if_still_idle(&self, pane_id: &str, generation: u64) {
        let idle = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .is_some_and(|pane| {
                pane.generation == generation && pane.mounts == 0 && pane.tabs.is_empty()
            });
        if idle {
            self.forget(pane_id, generation);
        }
    }

    fn settle_arc(self: &Arc<Self>, pane_id: &str, generation: u64) {
        let face = Arc::clone(self);
        let pane = pane_id.to_owned();
        Self::deferred(move || face.settle_now_if_still_idle(&pane, generation));
    }

    fn leave_tab(self: &Arc<Self>, tab_id: &str, pane_id: &str) {
        let generation = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            pane.tabs.remove(tab_id);
            pane.generation
        };
        self.settle_arc(pane_id, generation);
    }

    /// Register a navigator mounted for one tab in one pane until the returned release.
    pub fn attach(
        self: &Arc<Self>,
        pane_id: &str,
        tab_id: &str,
        tab_signal: CancellationToken,
    ) -> ReleaseGuard {
        if tab_signal.is_cancelled() {
            return ReleaseGuard::noop();
        }

        let generation = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let pane = self.record_locked(&mut panes, pane_id);
            let generation = pane.generation;
            if pane.lifetime.is_none() {
                pane.lifetime = Some(CancellationToken::new());
            }
            if pane.show {
                pane.show = false;
                if pane.navigator.is_none() || pane.closable {
                    self.store.shown(pane_id, true);
                } else {
                    self.store.search_bar_shown(pane_id, true);
                }
            }
            pane.mounts += 1;
            pane.tabs.insert(tab_id.to_owned());
            generation
        };

        let navigation = (self.navigation_of)(self.session_id.clone(), tab_id.to_owned());
        let mut moved_from = None;
        {
            let mut homes = self.homes.lock().expect("files tab homes poisoned");
            if let Some(home) = homes.get_mut(tab_id) {
                if home.pane_id != pane_id {
                    moved_from = Some(home.pane_id.clone());
                    home.pane_id = pane_id.to_owned();
                }
                home.mounts += 1;
            } else {
                let weak = Arc::downgrade(self);
                let tab_for_callback = tab_id.to_owned();
                let unsubscribe = navigation.subscribe(Box::new(move || {
                    if let Some(face) = weak.upgrade() {
                        face.answer_navigation(&tab_for_callback);
                    }
                }));
                homes.insert(
                    tab_id.to_owned(),
                    TabHome {
                        pane_id: pane_id.to_owned(),
                        mounts: 1,
                        revision: 0,
                        navigation,
                        unsubscribe: Some(unsubscribe),
                    },
                );
            }
        }
        if let Some(old_pane) = moved_from {
            self.leave_tab(tab_id, &old_pane);
        }
        self.answer_navigation(tab_id);

        let face = Arc::clone(self);
        let tab_for_cancel = tab_id.to_owned();
        dsh_prelude::tokio::spawn(async move {
            tab_signal.cancelled().await;
            face.finish_tab(&tab_for_cancel);
        });

        let face = Arc::clone(self);
        let pane = pane_id.to_owned();
        let tab = tab_id.to_owned();
        ReleaseGuard::new(move || {
            let generation = {
                let mut panes = face.panes.lock().expect("files panes poisoned");
                if let Some(pane_record) = panes.get_mut(&pane) {
                    pane_record.mounts = pane_record.mounts.saturating_sub(1);
                    pane_record.generation
                } else {
                    return;
                }
            };
            {
                let mut homes = face.homes.lock().expect("files tab homes poisoned");
                if let Some(home) = homes.get_mut(&tab) {
                    home.mounts = home.mounts.saturating_sub(1);
                }
            }
            face.settle_arc(&pane, generation);
        })
    }

    fn finish_tab(self: &Arc<Self>, tab_id: &str) {
        let home = {
            let mut homes = self.homes.lock().expect("files tab homes poisoned");
            homes.remove(tab_id)
        };
        if let Some(mut home) = home {
            if let Some(unsubscribe) = home.unsubscribe.take() {
                unsubscribe();
            }
            self.leave_tab(tab_id, &home.pane_id);
        }
    }

    /// Open or replace a pane's directory listing root.
    fn open_root(self: &Arc<Self>, pane_id: &str, root_path: &str) {
        let (lifetime, old_root, kept_expanded, kept_auto_refresh, address) = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            if pane
                .root
                .as_ref()
                .is_some_and(|root| root.path() == root_path)
            {
                return;
            }
            let Some(lifetime) = pane.lifetime.clone() else {
                return;
            };
            let tree = self
                .store
                .snapshot()
                .by_pane
                .get(pane_id)
                .and_then(|state| state.tree.clone());
            let kept = tree.filter(|tree| tree.root == root_path);
            if kept.is_none() {
                self.store.start(pane_id, root_path);
                pane.scroll_top = 0.0;
                pane.revealed = None;
                pane.revealing = pane.drawn.as_ref().map(|drawn| drawn.address.clone());
            }
            (
                lifetime,
                pane.root.take(),
                kept.as_ref()
                    .map(|tree| tree.expanded.clone())
                    .unwrap_or_default(),
                kept.as_ref().map(|tree| tree.auto_refresh),
                pane.drawn.as_ref().map(|drawn| drawn.address.clone()),
            )
        };
        if let Some(old) = old_root {
            dsh_prelude::tokio::spawn(async move { old.close().await });
        }
        let driver = Arc::new(FaceDirectoryDriver {
            face: Arc::downgrade(self),
            pane_id: pane_id.to_owned(),
            root_path: root_path.to_owned(),
        });
        let node = DirectoryNode::new(root_path, driver, lifetime, kept_expanded.clone());
        if kept_auto_refresh == Some(false) {
            node.set_automatic(false);
        }
        {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if let Some(pane) = panes.get_mut(pane_id) {
                pane.root = Some(node.clone());
            }
        }
        node.open();
        if !kept_expanded.is_empty() {
            self.batch(|| {
                self.relisting(pane_id, &kept_expanded);
            });
        }
        let should_search = {
            let panes = self.panes.lock().expect("files panes poisoned");
            panes.get(pane_id).is_some_and(|pane| {
                !pane.search_query.is_empty()
                    && pane
                        .following
                        .as_ref()
                        .is_none_or(|following| following.cwd != root_path)
            })
        };
        if should_search {
            self.follow(pane_id, root_path);
            self.run_search(pane_id, root_path);
        }
        let _ = address;
        self.step(pane_id);
    }

    /// List an attached pane's tree while the returned hold lives.
    pub fn hold(self: &Arc<Self>, pane_id: &str, root: &str) -> ReleaseGuard {
        let active = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            match panes.get_mut(pane_id) {
                Some(pane) if pane.lifetime.is_some() => {
                    pane.holds += 1;
                    true
                }
                _ => false,
            }
        };
        if !active {
            return ReleaseGuard::noop();
        }
        self.open_root(pane_id, root);
        let face = Arc::clone(self);
        let pane = pane_id.to_owned();
        ReleaseGuard::new(move || {
            let root = {
                let mut panes = face.panes.lock().expect("files panes poisoned");
                let Some(record) = panes.get_mut(&pane) else {
                    return;
                };
                record.holds = record.holds.saturating_sub(1);
                if record.holds == 0 {
                    record.root.take()
                } else {
                    None
                }
            };
            if let Some(root) = root {
                dsh_prelude::tokio::spawn(async move { root.close().await });
            }
        })
    }

    /// Refresh the open directory tree and run the pane's search again when it has one.
    pub fn refresh(self: &Arc<Self>, pane_id: &str) {
        let root = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .and_then(|pane| pane.root.clone());
        if let Some(root) = root {
            dsh_prelude::tokio::spawn(async move { root.refresh_tree().await });
        }
        self.retry_search(pane_id);
    }

    pub fn set_auto_refresh(&self, pane_id: &str, enabled: bool) {
        self.store.auto_refresh(pane_id, enabled);
        if let Some(root) = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .and_then(|pane| pane.root.clone())
        {
            root.set_automatic(enabled);
        }
    }

    fn batch(&self, write: impl FnOnce()) {
        self.batching.store(true, Ordering::SeqCst);
        write();
        self.batching.store(false, Ordering::SeqCst);
    }

    fn relisting(&self, pane_id: &str, paths: &[String]) {
        let snapshot = self.store.snapshot();
        let Some(tree) = snapshot
            .by_pane
            .get(pane_id)
            .and_then(|pane| pane.tree.as_ref())
        else {
            return;
        };
        for path in paths {
            if matches!(
                tree.levels.get(path),
                Some(crate::units::u162c::store::LevelState::Ready { .. })
            ) {
                self.store.loading(pane_id, path);
            }
        }
    }

    fn expand(
        &self,
        pane_id: &str,
        parent_path: &str,
        path: &str,
        expanded: &[String],
        manual: bool,
    ) {
        let (root, generation) = {
            let panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get(pane_id) else {
                return;
            };
            (pane.root.clone(), pane.generation)
        };
        let Some(root) = root else {
            return;
        };
        let parent = root.find(parent_path);
        if parent.is_none() && !expanded.iter().any(|value| value == parent_path) {
            return;
        }
        let collapsing = expanded.iter().any(|value| value == path);
        if manual && collapsing {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if let Some(pane) = panes.get_mut(pane_id) {
                if pane.revealing.is_some() {
                    pane.revealed = pane.revealing.clone();
                    pane.revealing = None;
                }
            }
        }
        let next: Vec<String> = if collapsing {
            expanded
                .iter()
                .filter(|value| value.as_str() != path)
                .cloned()
                .collect()
        } else {
            expanded.iter().cloned().chain([path.to_owned()]).collect()
        };
        root.set_expanded(next.clone());
        if collapsing {
            if let Some(parent) = parent {
                let path = path.to_owned();
                dsh_prelude::tokio::spawn(async move { parent.collapse(&path).await });
            }
        } else if let Some(parent) = parent {
            parent.expand(path, next.clone());
        }
        self.batch(|| {
            self.store.toggled(pane_id, path);
            if !collapsing {
                let prefix = child_path(path, "");
                let relist: Vec<String> = next
                    .iter()
                    .filter(|value| value.as_str() == path || value.starts_with(&prefix))
                    .cloned()
                    .collect();
                self.relisting(pane_id, &relist);
            }
        });
        let _ = generation;
        self.reveal();
    }

    /// Reader-driven directory toggle.
    pub fn toggle(&self, pane_id: &str, parent_path: &str, path: &str, expanded: Vec<String>) {
        self.expand(pane_id, parent_path, path, &expanded, true)
    }

    fn results_shown(&self, pane_id: &str) -> bool {
        self.store
            .snapshot()
            .by_pane
            .get(pane_id)
            .is_some_and(|pane| pane.search.is_some())
    }

    /// Record where a pane's tree or search results are scrolled to.
    pub fn scrolled(&self, pane_id: &str, scroll_top: f64) {
        let mut panes = self.panes.lock().expect("files panes poisoned");
        let Some(pane) = panes.get_mut(pane_id) else {
            return;
        };
        if pane.lifetime.is_none() {
            return;
        }
        if self.results_shown(pane_id) {
            pane.search_scroll_top = scroll_top;
        } else {
            pane.scroll_top = scroll_top;
        }
    }

    /// Hide a pane's navigator, moving keyboard ownership to its toggle when needed.
    pub fn hide(&self, pane_id: &str) {
        let (held, toggle) = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            if pane.lifetime.is_none() {
                return;
            }
            let held = pane.focus.is_some()
                || pane.navigator.as_ref().is_some_and(|navigator| {
                    self.host.navigator_contains_focus(pane_id, navigator)
                });
            pane.focus = None;
            (held, pane.toggle.clone())
        };
        self.store.shown(pane_id, false);
        if held {
            if let Some(toggle) = toggle {
                let pane = pane_id.to_owned();
                let host = Arc::clone(&self.host);
                Self::deferred(move || host.focus_toggle(&pane, &toggle));
            }
        }
    }

    /// Show the navigator/search bar and focus the search field now or at its next drawing.
    pub fn focus(&self, pane_id: &str) {
        let input = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            if pane.lifetime.is_none() {
                pane.show = true;
            } else if pane.navigator.is_none() || pane.closable {
                self.store.shown(pane_id, true);
            } else {
                self.store.search_bar_shown(pane_id, true);
            }
            if pane.input.is_none() {
                pane.focus = Some(FocusTarget::Search);
                None
            } else {
                pane.input.clone()
            }
        };
        if let Some(input) = input {
            self.focus_input(pane_id, &input);
        }
    }

    fn focus_input(&self, pane_id: &str, input: &ElementHandle) {
        {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if let Some(pane) = panes.get_mut(pane_id) {
                pane.focus = None;
            }
        }
        let host = Arc::clone(&self.host);
        let pane = pane_id.to_owned();
        let input = input.clone();
        Self::deferred(move || host.focus_search(&pane, &input));
    }

    fn focus_tree(&self, pane_id: &str) {
        let (body, current) = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            pane.focus = Some(FocusTarget::Tree);
            (
                pane.drawn.as_ref().map(|drawn| drawn.body.clone()),
                pane.current.clone(),
            )
        };
        let host = Arc::clone(&self.host);
        let pane = pane_id.to_owned();
        Self::deferred(move || host.focus_tree(&pane, body.as_ref(), current.as_ref()));
    }

    fn end_search_record(pane: &mut PaneRecord) {
        pane.search_query.clear();
        pane.search_scroll_top = 0.0;
        if let Some(following) = pane.following.take() {
            (following.stop)();
        }
        if let Some((_, token)) = pane.searching.take() {
            token.cancel();
        }
    }

    fn end_search(&self, pane_id: &str) {
        let mut panes = self.panes.lock().expect("files panes poisoned");
        if let Some(pane) = panes.get_mut(pane_id) {
            Self::end_search_record(pane);
        }
    }

    /// Record an attached pane's search text and start/end its workspace search.
    pub fn set_query(self: &Arc<Self>, pane_id: &str, cwd: &str, query: &str) {
        let active = {
            let panes = self.panes.lock().expect("files panes poisoned");
            panes
                .get(pane_id)
                .is_some_and(|pane| pane.lifetime.is_some())
        };
        if !active {
            return;
        }
        self.store.queried(pane_id, query);
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self.end_search(pane_id);
            return;
        }
        let unchanged = {
            let panes = self.panes.lock().expect("files panes poisoned");
            panes.get(pane_id).is_some_and(|pane| {
                pane.search_query == trimmed
                    && pane
                        .following
                        .as_ref()
                        .is_some_and(|following| following.cwd == cwd)
            })
        };
        if unchanged {
            return;
        }
        {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if let Some(pane) = panes.get_mut(pane_id) {
                pane.search_query = trimmed.to_owned();
            }
        }
        self.follow(pane_id, cwd);
        self.run_search(pane_id, cwd);
    }

    fn follow(self: &Arc<Self>, pane_id: &str, cwd: &str) {
        let already = {
            let panes = self.panes.lock().expect("files panes poisoned");
            panes.get(pane_id).and_then(|pane| {
                pane.following
                    .as_ref()
                    .map(|following| following.cwd.clone())
            })
        };
        if already.as_deref() == Some(cwd) {
            return;
        }
        {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            if let Some(pane) = panes.get_mut(pane_id) {
                if let Some(following) = pane.following.take() {
                    (following.stop)();
                }
            }
        }
        let source = self.preferences.source(cwd);
        let seen = source.get_snapshot();
        let weak = Arc::downgrade(self);
        let pane_for_callback = pane_id.to_owned();
        let cwd_for_callback = cwd.to_owned();
        let source_for_callback = Arc::clone(&source);
        let stop = source.subscribe(Box::new(move || {
            let Some(face) = weak.upgrade() else {
                return;
            };
            let now = source_for_callback.get_snapshot();
            let changed = {
                let mut panes = face.panes.lock().expect("files panes poisoned");
                let Some(pane) = panes.get_mut(&pane_for_callback) else {
                    return;
                };
                let Some(following) = pane.following.as_mut() else {
                    return;
                };
                if following.seen == now {
                    false
                } else {
                    following.seen = now;
                    true
                }
            };
            if changed {
                face.run_search(&pane_for_callback, &cwd_for_callback);
            }
        }));
        let mut panes = self.panes.lock().expect("files panes poisoned");
        if let Some(pane) = panes.get_mut(pane_id) {
            pane.following = Some(Following {
                cwd: cwd.to_owned(),
                seen,
                stop,
            });
        }
    }

    fn run_search(self: &Arc<Self>, pane_id: &str, cwd: &str) {
        let (query, generation, token) = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            if pane.search_query.is_empty() {
                return;
            }
            if let Some((_, old)) = pane.searching.take() {
                old.cancel();
            }
            let generation = self.next_search_generation.fetch_add(1, Ordering::SeqCst);
            let token = CancellationToken::new();
            pane.searching = Some((generation, token.clone()));
            (pane.search_query.clone(), generation, token)
        };
        let preferences = self.preferences.source(cwd).get_snapshot();
        let excluded_paths = enabled_paths(&preferences.rules);
        self.store.searching(pane_id);
        let face = Arc::clone(self);
        let pane = pane_id.to_owned();
        let cwd_owned = cwd.to_owned();
        dsh_prelude::tokio::spawn(async move {
            let answer = face
                .search
                .search(
                    face.session_id.clone(),
                    crate::units::u162c::search_workspace::WorkspaceSearchRequest {
                        query: query.clone(),
                        excluded_paths: excluded_paths.clone(),
                        include_hidden: preferences.show_hidden,
                        respect_gitignore: preferences.respect_gitignore,
                    },
                    token.clone(),
                )
                .await;
            if token.is_cancelled() {
                return;
            }
            let result = match answer {
                RemoteResult::Ok(answer) => FilesSearchResult::Found {
                    query: query.clone(),
                    count: answer.matches.len(),
                    tree: Box::new(build_search_tree(&cwd_owned, &answer.matches)),
                    truncated: answer.truncated,
                    incomplete: answer.incomplete,
                    hidden_left_out: !preferences.show_hidden,
                    excluded: !excluded_paths.is_empty(),
                    ignored: preferences.respect_gitignore,
                },
                RemoteResult::Err(failure) => FilesSearchResult::Failed {
                    query: query.clone(),
                    failure,
                },
            };
            face.settle_search(&pane, generation, result);
        });
    }

    fn settle_search(&self, pane_id: &str, generation: u64, result: FilesSearchResult) {
        let drawn = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            if !pane
                .searching
                .as_ref()
                .is_some_and(|(current, _)| *current == generation)
            {
                return;
            }
            pane.searching = None;
            pane.search_scroll_top = 0.0;
            pane.drawn.as_ref().map(|drawn| drawn.body.clone())
        };
        if let Some(body) = drawn {
            self.host.scroll_body_to_top(pane_id, &body);
        }
        self.store.searched(pane_id, result);
    }

    /// Run an attached pane's search again with its current query and preferences.
    pub fn retry_search(self: &Arc<Self>, pane_id: &str) {
        let cwd = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .and_then(|pane| {
                pane.following
                    .as_ref()
                    .map(|following| following.cwd.clone())
            });
        if let Some(cwd) = cwd {
            self.run_search(pane_id, &cwd);
        }
    }

    pub fn toggle_search(&self, pane_id: &str, path: &str) {
        self.store.search_toggled(pane_id, path);
    }

    pub fn set_search_preferences(&self, cwd: &str, patch: WorkspaceSearchPreferencesPatch) {
        self.preferences.update(cwd, patch);
    }

    /// Register the drawn search field, or `None` as gone.
    pub fn search_drawn(&self, pane_id: &str, input: Option<ElementHandle>) {
        match input {
            None => {
                let gone = {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    let Some(pane) = panes.get_mut(pane_id) else {
                        return;
                    };
                    let gone = pane.input.take();
                    if gone
                        .as_ref()
                        .is_some_and(|input| self.host.input_has_focus(pane_id, input))
                    {
                        pane.focus = Some(FocusTarget::Search);
                    }
                    gone
                };
                if gone.is_some() {
                    // A replacement drawing in the same commit clears this handoff.
                    let panes = self.panes.lock().expect("files panes poisoned");
                    drop(panes);
                }
            }
            Some(input) => {
                let focus = {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    let pane = self.record_locked(&mut panes, pane_id);
                    pane.input = Some(input.clone());
                    pane.focus == Some(FocusTarget::Search)
                };
                if focus {
                    self.focus_input(pane_id, &input);
                }
            }
        }
    }

    /// Register the tree's scroll container as drawn for one tab, or `None` as gone.
    pub fn body_drawn(&self, pane_id: &str, address: &str, body: Option<ElementHandle>) {
        match body {
            None => {
                let (gone, focus) = {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    let Some(pane) = panes.get_mut(pane_id) else {
                        return;
                    };
                    let gone = pane.drawn.take().map(|drawn| drawn.body);
                    pane.revealing = None;
                    pane.scroll_to_current = false;
                    let focus = gone
                        .as_ref()
                        .is_some_and(|body| self.host.body_contains_focus(pane_id, body));
                    if focus {
                        pane.focus = Some(FocusTarget::Tree);
                    }
                    (gone, focus)
                };
                let _ = (gone, focus);
            }
            Some(body) => {
                let (scroll_top, focus, reveal_address) = {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    let pane = self.record_locked(&mut panes, pane_id);
                    let scroll = if self.results_shown(pane_id) {
                        pane.search_scroll_top
                    } else {
                        pane.scroll_top
                    };
                    pane.drawn = Some(DrawnBody {
                        body: body.clone(),
                        address: address.to_owned(),
                    });
                    pane.revealing = if pane.revealed.as_deref() == Some(address) {
                        None
                    } else {
                        Some(address.to_owned())
                    };
                    (
                        scroll,
                        pane.focus == Some(FocusTarget::Tree),
                        Some(address.to_owned()),
                    )
                };
                self.host.set_body_scroll_top(pane_id, &body, scroll_top);
                if focus {
                    self.focus_tree(pane_id);
                }
                let _ = reveal_address;
                self.step(pane_id);
            }
        }
    }

    /// Register the drawn row of the tab's file, or `None` as gone.
    pub fn current_drawn(&self, pane_id: &str, row: Option<ElementHandle>) {
        match row {
            None => {
                let mut panes = self.panes.lock().expect("files panes poisoned");
                if let Some(pane) = panes.get_mut(pane_id) {
                    pane.current = None;
                }
            }
            Some(row) => {
                let scroll = {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    let pane = self.record_locked(&mut panes, pane_id);
                    pane.current = Some(row.clone());
                    pane.scroll_to_current
                };
                if scroll {
                    let mut panes = self.panes.lock().expect("files panes poisoned");
                    if let Some(pane) = panes.get_mut(pane_id) {
                        pane.scroll_to_current = false;
                    }
                    self.host.scroll_current_into_view(pane_id, &row);
                }
            }
        }
    }

    /// Register a navigator's native element, or `None` as gone.
    pub fn navigator_drawn(&self, pane_id: &str, navigator: Option<ElementHandle>, closable: bool) {
        let mut panes = self.panes.lock().expect("files panes poisoned");
        let Some(pane) = (if navigator.is_some() {
            Some(self.record_locked(&mut panes, pane_id))
        } else {
            panes.get_mut(pane_id)
        }) else {
            return;
        };
        if let Some(unobserve) = pane.unobserve.take() {
            unobserve();
        }
        pane.navigator = navigator.clone();
        pane.closable = closable;
        if let Some(handle) = navigator {
            pane.unobserve = Some(self.host.observe_navigator(pane_id, &handle, closable));
        }
    }

    /// Register the drawn show/hide control.
    pub fn toggle_drawn(&self, pane_id: &str, toggle: Option<ElementHandle>) {
        let mut panes = self.panes.lock().expect("files panes poisoned");
        if let Some(toggle) = toggle {
            self.record_locked(&mut panes, pane_id).toggle = Some(toggle);
        } else if let Some(pane) = panes.get_mut(pane_id) {
            pane.toggle = None;
        }
    }

    /// Native row measurement report. `fullscreen` is the already-evaluated
    /// equivalent of `(width < 768px)`; GPUI supplies it because CSS media queries do not exist natively.
    pub fn row_width_reported(&self, pane_id: &str, width: f64, fullscreen: bool) {
        let (focus_tree, answer) = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            pane.width.set(Some(width));
            let fills = pane.closable && (width < FILL_BELOW || fullscreen);
            let entering = fills && !pane.filling;
            pane.filling = fills;
            let navigator = pane.navigator.clone();
            let in_covered = navigator
                .as_ref()
                .is_some_and(|navigator| self.host.focus_is_in_covered_content(pane_id, navigator));
            let open = self
                .store
                .snapshot()
                .by_pane
                .get(pane_id)
                .and_then(|state| state.open)
                == Some(true);
            let focus_tree = entering && open && in_covered && pane.focus.is_none();
            let edge_needs_handoff = self.host.resize_edge_has_focus_or_was_blurred(pane_id)
                && !self.host.resize_edge_still_visible(pane_id);
            (focus_tree || edge_needs_handoff, true)
        };
        if focus_tree {
            self.focus_tree(pane_id);
        }
        if answer {
            self.answer_drawn(pane_id);
        }
    }

    /// Escape pressed inside the navigator's row after the native adapter has
    /// applied the browser-equivalent filters (unmodified, non-composing, not default-prevented).
    pub fn escape_in_row(&self, pane_id: &str) {
        let toggle = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .get(pane_id)
            .and_then(|pane| pane.toggle.clone());
        if let Some(toggle) = toggle {
            self.host.focus_toggle(pane_id, &toggle);
        }
        self.store.shown(pane_id, false);
    }

    fn step(&self, pane_id: &str) {
        let (address, tree, root, current) = {
            let panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get(pane_id) else {
                return;
            };
            (
                pane.revealing.clone(),
                self.store
                    .snapshot()
                    .by_pane
                    .get(pane_id)
                    .and_then(|state| state.tree.clone()),
                pane.root.clone(),
                pane.current.clone(),
            )
        };
        let (Some(address), Some(tree), Some(_root)) = (address, tree, root) else {
            return;
        };
        let Some(path) = relative_file_of(&address, &self.session_id, &tree.root) else {
            self.finish_reveal(pane_id, address, false);
            return;
        };
        let location = locate_file(&tree, &path);
        if let Some(next) = location
            .ancestors
            .iter()
            .find(|ancestor| !tree.expanded.contains(&ancestor.path))
        {
            self.expand(pane_id, &next.parent, &next.path, &tree.expanded, false);
            return;
        }
        if location.pending {
            return;
        }
        let found = location.current.is_some();
        self.finish_reveal(pane_id, address, found);
    }

    fn finish_reveal(&self, pane_id: &str, address: String, found: bool) {
        let row = {
            let mut panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get_mut(pane_id) else {
                return;
            };
            pane.revealing = None;
            pane.revealed = Some(address);
            if !found {
                None
            } else if let Some(row) = pane.current.clone() {
                Some(row)
            } else {
                pane.scroll_to_current = true;
                None
            }
        };
        if let Some(row) = row {
            self.host.scroll_current_into_view(pane_id, &row);
        }
    }

    fn reveal(&self) {
        let panes: Vec<PaneId> = self
            .panes
            .lock()
            .expect("files panes poisoned")
            .iter()
            .filter_map(|(pane_id, pane)| pane.revealing.is_some().then(|| pane_id.clone()))
            .collect();
        for pane_id in panes {
            self.step(&pane_id);
        }
    }

    fn answer_navigation(&self, tab_id: &str) {
        let (pane_id, navigation) = {
            let mut homes = self.homes.lock().expect("files tab homes poisoned");
            let Some(home) = homes.get_mut(tab_id) else {
                return;
            };
            if home.mounts == 0 {
                return;
            }
            let navigation = home.navigation.snapshot();
            if navigation.revision <= home.revision {
                return;
            }
            home.revision = navigation.revision;
            (home.pane_id.clone(), navigation)
        };
        let should_hide = {
            let panes = self.panes.lock().expect("files panes poisoned");
            let Some(pane) = panes.get(&pane_id) else {
                return;
            };
            let open = self
                .store
                .snapshot()
                .by_pane
                .get(&pane_id)
                .and_then(|state| state.open)
                == Some(true);
            if !open || pane.navigator.is_none() {
                false
            } else if pane
                .drawn
                .as_ref()
                .is_none_or(|drawn| drawn.address != navigation.address)
            {
                false
            } else {
                let width =
                    dsh_client_store::units::u139b::ObservableSnapshot::get_snapshot(&*pane.width);
                pane.closable
                    && (width.is_some_and(|width| width < FILL_BELOW)
                        || self.host.fullscreen_viewport())
            }
        };
        if should_hide {
            self.hide(&pane_id);
        }
    }

    fn answer_drawn(&self, pane_id: &str) {
        let tabs: Vec<TabId> = {
            let panes = self.panes.lock().expect("files panes poisoned");
            let homes = self.homes.lock().expect("files tab homes poisoned");
            homes
                .iter()
                .filter(|(_, home)| home.pane_id == pane_id)
                .map(|(tab, _)| tab.clone())
                .collect()
        };
        for tab in tabs {
            self.answer_navigation(&tab);
        }
    }
}

#[cfg(test)]
mod tests {
    // Integration-level tests live with the GPUI adapter because this face's
    // visible effects require a native focus/scroll host. Pure state transitions
    // are covered through store/directory-node tests in their owning modules.
}
