use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use dsh_prelude::futures::{
    FutureExt,
    future::{AbortHandle, Abortable, LocalBoxFuture, Shared},
};
use dsh_ui_prelude::Locale;

use super::locales::{SkillKey, message};

/// The existing Session address on the skill wire, not an agent or active tab address.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionId(pub String);

/// Only the fields used by the skill composer and reference preview.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub model_invocable: bool,
    pub path: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
}

/// A temporary use-reference to a Session that was already retained.
pub trait SessionLease {
    /// Await initial history and propagate the open error if history fails.
    fn wait_open(&self) -> LocalBoxFuture<'_, Result<(), String>>;
}

/// Adapters for the already-owned Session, Remote, search, sidebar and UI executor.
pub trait SkillHost {
    fn is_addressed_child(&self, id: &SessionId) -> bool;
    fn has_scope(&self, id: &SessionId) -> bool;
    fn cwd(&self, id: &SessionId) -> Option<String>;
    fn retain_skill_catalog(&self, id: &SessionId) -> Option<Box<dyn SessionLease>>;
    fn list_skills(
        &self,
        id: &SessionId,
    ) -> LocalBoxFuture<'static, Result<Vec<SkillEntry>, RemoteError>>;
    /// Return the shared TextSearchIndex ordering, with only each entry's name as a fuzzy key.
    fn rank_names(&self, catalog: &[SkillEntry], query: &str) -> Vec<usize>;
    /// Resolve with the existing workspace-path rules and open in the right sidebar.
    fn open_file(&self, session: &SessionId, cwd: Option<&str>, path: &str);
    /// Current locale at candidate publication, not at fetch start.
    fn locale(&self) -> Locale;
    /// Enqueue a detached future on the UI executor, without polling it inline.
    fn spawn(&self, task: LocalBoxFuture<'static, ()>);
    fn report_preview_failure(&self, message: &str);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CatalogError {
    Cancelled,
    NotRetained(SessionId),
    History(String),
    Remote(RemoteError),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("skill catalog cancelled"),
            Self::NotRetained(id) => {
                write!(f, "skill catalog requires a retained session \"{}\"", id.0)
            }
            Self::History(error) => f.write_str(error),
            Self::Remote(error) => {
                write!(f, "skills/list failed: {}: {}", error.code, error.message)
            }
        }
    }
}

impl std::error::Error for CatalogError {}

type Catalog = Rc<Vec<SkillEntry>>;
type Fetch = Shared<LocalBoxFuture<'static, Result<Catalog, CatalogError>>>;
type Listener = Rc<dyn Fn()>;

struct Entry {
    generation: u64,
    fetch: Fetch,
    abort: AbortHandle,
    settled: Option<Catalog>,
}

struct Source {
    host: Rc<dyn SkillHost>,
    next_id: Cell<u64>,
    disposed: Cell<bool>,
    cache: RefCell<HashMap<SessionId, Entry>>,
    listeners: RefCell<HashMap<SessionId, BTreeMap<u64, Listener>>>,
}

impl Source {
    fn next_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    fn notify(&self, session: &SessionId) {
        let snapshot: Vec<_> = self
            .listeners
            .borrow()
            .get(session)
            .into_iter()
            .flat_map(|set| set.values().cloned())
            .collect();
        for listener in snapshot {
            if catch_unwind(AssertUnwindSafe(|| listener())).is_err() {
                dsh_prelude::tracing::error!("[ui-skill] lexicon listener failed");
            }
        }
    }
}

/// One client-plugin scope. All keystrokes, warm requests and previews share its cache.
#[derive(Clone)]
pub struct SkillSource(Rc<Source>);

impl SkillSource {
    pub fn new(host: Rc<dyn SkillHost>) -> Self {
        Self(Rc::new(Source {
            host,
            next_id: Cell::new(0),
            disposed: Cell::new(false),
            cache: RefCell::new(HashMap::new()),
            listeners: RefCell::new(HashMap::new()),
        }))
    }

    fn settled(&self, id: &SessionId) -> Option<Catalog> {
        self.0.cache.borrow().get(id)?.settled.clone()
    }

    fn fetch(&self, id: &SessionId) -> (Fetch, AbortHandle) {
        if let Some(entry) = self.0.cache.borrow().get(id) {
            return (entry.fetch.clone(), entry.abort.clone());
        }
        let generation = self.0.next_id();
        let (abort, registration) = AbortHandle::new_pair();
        let session = id.clone();
        let lease = self.0.host.retain_skill_catalog(id);
        let host = self.0.host.clone();
        let weak = Rc::downgrade(&self.0);
        let fetch = async move {
            let requested = async {
                let lease = lease.ok_or_else(|| CatalogError::NotRetained(session.clone()))?;
                lease.wait_open().await.map_err(CatalogError::History)?;
                host.list_skills(&session)
                    .await
                    .map(Rc::new)
                    .map_err(CatalogError::Remote)
            };
            let result = Abortable::new(requested, registration)
                .await
                .unwrap_or(Err(CatalogError::Cancelled));
            if let Some(source) = weak.upgrade() {
                let mut cache = source.cache.borrow_mut();
                if let Some(entry) = cache
                    .get_mut(&session)
                    .filter(|entry| entry.generation == generation)
                {
                    match &result {
                        Ok(catalog) => {
                            entry.settled = Some(catalog.clone());
                            drop(cache);
                            source.notify(&session);
                        }
                        Err(_) => {
                            cache.remove(&session);
                        }
                    }
                }
            }
            result
        }
        .boxed_local()
        .shared();
        self.0.cache.borrow_mut().insert(
            id.clone(),
            Entry {
                generation,
                fetch: fetch.clone(),
                abort: abort.clone(),
                settled: None,
            },
        );
        let drive = fetch.clone();
        self.0.host.spawn(
            async move {
                let _ = drive.await;
            }
            .boxed_local(),
        );
        (fetch, abort)
    }

    /// Prefetch ordinary Session catalogs when their composer scope is born.
    pub fn warm(&self, id: &SessionId) {
        if !self.0.disposed.get() && !self.0.host.is_addressed_child(id) {
            drop(self.fetch(id));
        }
    }

    /// Candidate-level cancellation suppresses the caller only, never the shared fetch.
    pub async fn candidates(
        &self,
        id: &SessionId,
        query: &str,
        caller_aborted: impl FnOnce() -> bool,
    ) -> Result<Vec<Candidate>, CatalogError> {
        if self.0.disposed.get() || self.0.host.is_addressed_child(id) {
            return Ok(Vec::new());
        }
        let catalog = self.fetch(id).0.await?;
        if caller_aborted() {
            return Ok(Vec::new());
        }
        let locale = self.0.host.locale();
        Ok(self
            .0
            .host
            .rank_names(&catalog, query)
            .into_iter()
            .map(|index| {
                let entry = &catalog[index];
                Candidate {
                    name: entry.name.clone(),
                    description: if entry.model_invocable {
                        entry.description.clone()
                    } else {
                        format!(
                            "{} · {}",
                            message(locale, SkillKey::UserOnly),
                            entry.description
                        )
                    },
                }
            })
            .collect())
    }

    /// A pick inserts plain text, without reference payloads or adjudication.
    pub fn on_pick(name: &str) -> String {
        format!("/{name} ")
    }

    /// A lexicon exists only after a successful catalog settlement.
    pub fn lexicon(&self, id: &SessionId) -> Option<Vec<String>> {
        self.settled(id)
            .map(|catalog| catalog.iter().map(|entry| entry.name.clone()).collect())
    }

    /// Subscribe to both settlement and invalidation of this Session's lexicon.
    pub fn subscribe_lexicon(
        &self,
        id: SessionId,
        listener: Rc<dyn Fn()>,
    ) -> impl FnOnce() + use<> {
        let key = self.0.next_id();
        self.0
            .listeners
            .borrow_mut()
            .entry(id.clone())
            .or_default()
            .insert(key, listener);
        let weak = Rc::downgrade(&self.0);
        move || {
            if let Some(source) = weak.upgrade() {
                let mut listeners = source.listeners.borrow_mut();
                if let Some(set) = listeners.get_mut(&id) {
                    set.remove(&key);
                    if set.is_empty() {
                        listeners.remove(&id);
                    }
                }
            }
        }
    }

    /// A sent reference is only actionable in its own live Session scope.
    pub fn open_sent(&self, id: &SessionId, name: &str) {
        if self.0.host.has_scope(id) {
            self.open_reference(id, &format!("/{name}"));
        }
    }

    /// Report whether a preview was opened or accepted for asynchronous resolution.
    pub fn open_reference(&self, id: &SessionId, reference: &str) -> bool {
        if self.0.disposed.get() || self.0.host.is_addressed_child(id) {
            return false;
        }
        let id = id.clone();
        let cwd = self.0.host.cwd(&id);
        let reference = reference.to_owned();
        let clicked = id.clone();
        let open = move |host: &dyn SkillHost, catalog: &[SkillEntry]| {
            let path = catalog
                .iter()
                .find(|skill| reference.strip_prefix('/') == Some(skill.name.as_str()))
                .and_then(|skill| skill.path.as_deref());
            if let Some(path) = path {
                host.open_file(&clicked, cwd.as_deref(), path);
                true
            } else {
                false
            }
        };
        if let Some(catalog) = self.settled(&id) {
            return open(&*self.0.host, &catalog);
        }
        let (fetch, abort) = self.fetch(&id);
        let host = self.0.host.clone();
        self.0.host.spawn(
            async move {
                let result = fetch.await;
                if !abort.is_aborted() {
                    match result {
                        Ok(catalog) => {
                            open(&*host, &catalog);
                        }
                        Err(error) => host.report_preview_failure(&error.to_string()),
                    }
                }
            }
            .boxed_local(),
        );
        true
    }

    /// A preset selection invalidates only its own Session.
    pub fn preset_selected(&self, id: &SessionId) {
        let entry = self.0.cache.borrow_mut().remove(id);
        if let Some(entry) = entry {
            entry.abort.abort();
            self.0.notify(id);
        }
    }

    /// Both plugin-manager changes and connection resets invalidate all Sessions.
    pub fn invalidate_all(&self) {
        let mut sessions: Vec<_> = self
            .0
            .cache
            .borrow()
            .iter()
            .map(|(id, entry)| (entry.generation, id.clone()))
            .collect();
        sessions.sort_unstable_by_key(|(generation, _)| *generation);
        for (_, id) in sessions {
            self.preset_selected(&id);
        }
    }

    /// Cancel outstanding work and prevent the old source from reopening after unmount.
    pub fn dispose(&self) {
        self.0.disposed.set(true);
        self.invalidate_all();
        self.0.listeners.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::{channel::oneshot, executor::LocalPool, task::LocalSpawnExt};

    struct Lease {
        open: RefCell<Option<oneshot::Receiver<()>>>,
        retained: Rc<Cell<usize>>,
    }

    impl SessionLease for Lease {
        fn wait_open(&self) -> LocalBoxFuture<'_, Result<(), String>> {
            let open = self.open.borrow_mut().take();
            async move {
                if let Some(open) = open {
                    open.await.map_err(|_| "history failed".to_owned())?;
                }
                Ok(())
            }
            .boxed_local()
        }
    }

    impl Drop for Lease {
        fn drop(&mut self) {
            self.retained.set(self.retained.get() - 1);
        }
    }

    struct Host {
        spawner: dsh_prelude::futures::executor::LocalSpawner,
        open: RefCell<Option<oneshot::Receiver<()>>>,
        retained: Rc<Cell<usize>>,
        lists: Cell<usize>,
        cwd: RefCell<String>,
        previews: RefCell<Vec<(SessionId, String, String)>>,
    }

    impl SkillHost for Host {
        fn is_addressed_child(&self, id: &SessionId) -> bool {
            id.0 == "child"
        }
        fn has_scope(&self, id: &SessionId) -> bool {
            id.0 != "missing"
        }
        fn cwd(&self, _: &SessionId) -> Option<String> {
            Some(self.cwd.borrow().clone())
        }
        fn retain_skill_catalog(&self, id: &SessionId) -> Option<Box<dyn SessionLease>> {
            if !self.has_scope(id) {
                return None;
            }
            self.retained.set(self.retained.get() + 1);
            Some(Box::new(Lease {
                open: RefCell::new(self.open.borrow_mut().take()),
                retained: self.retained.clone(),
            }))
        }
        fn list_skills(
            &self,
            _: &SessionId,
        ) -> LocalBoxFuture<'static, Result<Vec<SkillEntry>, RemoteError>> {
            self.lists.set(self.lists.get() + 1);
            async {
                Ok(vec![SkillEntry {
                    name: "demo".into(),
                    description: "test".into(),
                    model_invocable: false,
                    path: Some("/original/SKILL.md".into()),
                }])
            }
            .boxed_local()
        }
        fn rank_names(&self, catalog: &[SkillEntry], query: &str) -> Vec<usize> {
            catalog
                .iter()
                .enumerate()
                .filter_map(|(index, skill)| skill.name.starts_with(query).then_some(index))
                .collect()
        }
        fn open_file(&self, id: &SessionId, cwd: Option<&str>, path: &str) {
            self.previews
                .borrow_mut()
                .push((id.clone(), cwd.unwrap().into(), path.into()));
        }
        fn locale(&self) -> Locale {
            Locale::Pt
        }
        fn spawn(&self, task: LocalBoxFuture<'static, ()>) {
            self.spawner.spawn_local(task).unwrap();
        }
        fn report_preview_failure(&self, message: &str) {
            panic!("Unexpected preview failure: {message}");
        }
    }

    fn setup() -> (
        LocalPool,
        oneshot::Sender<()>,
        Rc<Host>,
        SkillSource,
        SessionId,
    ) {
        let pool = LocalPool::new();
        let (tx, rx) = oneshot::channel();
        let host = Rc::new(Host {
            spawner: pool.spawner(),
            open: RefCell::new(Some(rx)),
            retained: Rc::new(Cell::new(0)),
            lists: Cell::new(0),
            previews: RefCell::new(vec![]),
            cwd: RefCell::new("/original".into()),
        });
        let source = SkillSource::new(host.clone());
        (pool, tx, host, source, SessionId("session".into()))
    }

    #[test]
    fn warm_candidates_and_preview_share_a_lease_and_capture_click_cwd() {
        let (mut pool, opened, host, source, id) = setup();
        let notifications = Rc::new(Cell::new(0));
        let counter = notifications.clone();
        let unsubscribe =
            source.subscribe_lexicon(id.clone(), Rc::new(move || counter.set(counter.get() + 1)));
        source.warm(&id);
        assert!(source.open_reference(&id, "/demo"));
        *host.cwd.borrow_mut() = "/changed".into();
        pool.run_until_stalled();
        assert_eq!(host.retained.get(), 1);
        assert_eq!(host.lists.get(), 0);
        assert_eq!(source.lexicon(&id), None);
        opened.send(()).unwrap();
        let values = pool
            .run_until(source.candidates(&id, "de", || false))
            .unwrap();
        pool.run_until_stalled();
        assert_eq!(host.lists.get(), 1);
        assert_eq!(host.retained.get(), 0);
        assert_eq!(values[0].description, "somente usuário · test");
        assert_eq!(
            *host.previews.borrow(),
            vec![(id.clone(), "/original".into(), "/original/SKILL.md".into())]
        );
        assert_eq!(source.lexicon(&id), Some(vec!["demo".into()]));
        assert_eq!(notifications.get(), 1);
        source.preset_selected(&id);
        assert_eq!(notifications.get(), 2);
        unsubscribe();
    }

    #[test]
    fn invalidation_releases_history_wait_without_rpc_or_pending_preview() {
        let (mut pool, opened, host, source, id) = setup();
        assert!(source.open_reference(&id, "/demo"));
        pool.run_until_stalled();
        source.invalidate_all();
        pool.run_until_stalled();
        assert!(opened.send(()).is_err());
        assert_eq!(host.retained.get(), 0);
        assert_eq!(host.lists.get(), 0);
        assert!(host.previews.borrow().is_empty());
        assert!(!source.open_reference(&SessionId("child".into()), "/demo"));
        assert!(
            pool.run_until(source.candidates(&id, "", || true))
                .unwrap()
                .is_empty()
        );
        assert_eq!(host.lists.get(), 1);
        assert_eq!(source.lexicon(&id), Some(vec!["demo".into()]));
    }
}
