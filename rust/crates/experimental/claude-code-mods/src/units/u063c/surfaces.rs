//! The band above the prompt as the host draws it for one session.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dsh_prelude::{async_trait, tokio};
use tokio::sync::mpsc;

use super::elements::{UiAction, UiNode, serialize_tree, tree_problem};
use super::types::{SerializedNode, SurfaceSnapshot, UiComponent, UiRenderInput, UiViewport};

/// What the table needs from the host.
#[async_trait]
pub trait SurfaceHost: Send + Sync {
    /// Columns reported as `bodyColumns` and `viewport.columns`.
    fn columns(&self) -> u32;
    /// Rows reported as `maxRows`.
    fn rows(&self) -> u32;
    /// Raise `ui.render` for one session through the mods and return the tree.
    async fn render(&self, session_id: &str, input: UiRenderInput) -> Result<UiNode, String>;
    /// Run one button's callback inside the session; the host owns invocation and reporting.
    async fn run_action(&self, session_id: &str, action: UiAction);
    /// Receives diagnostics: invalid trees, failed presses, stale action ids.
    fn report(&self, line: &str);
}

struct SessionBand {
    generation: u64,
    tree: Option<Vec<SerializedNode>>,
    /// `$.state` slots the last render read, as `<plugin>\0<key>`.
    subscribed: HashSet<String>,
    /// Button callbacks of the current generation, by serialized action id.
    actions: HashMap<String, UiAction>,
    watchers: Vec<mpsc::Sender<SurfaceSnapshot>>,
    /// Watches end and no further pass renders after `forget`.
    closed: bool,
    /// Set while a render runs: state reads subscribe.
    collecting: Option<HashSet<String>>,
    rendering: bool,
    pending: bool,
    render_epoch: tokio::sync::watch::Sender<u64>,
}

impl Default for SessionBand {
    fn default() -> Self {
        Self {
            generation: 0,
            tree: None,
            subscribed: HashSet::new(),
            actions: HashMap::new(),
            watchers: Vec::new(),
            closed: false,
            collecting: None,
            rendering: false,
            pending: false,
            render_epoch: tokio::sync::watch::channel(0).0,
        }
    }
}

impl SessionBand {
    fn snapshot(&self) -> SurfaceSnapshot {
        SurfaceSnapshot {
            generation: self.generation,
            tree: self.tree.clone(),
        }
    }
}

struct TableState {
    bands: HashMap<String, Arc<Mutex<SessionBand>>>,
    disposed: bool,
}

/// Stream returned by [`SurfaceTable::watch`]. Dropping it ends the watch.
pub struct SurfaceWatch {
    receiver: mpsc::Receiver<SurfaceSnapshot>,
}

impl SurfaceWatch {
    pub async fn next(&mut self) -> Option<SurfaceSnapshot> {
        self.receiver.recv().await
    }
}

/// Bands by session id.
#[derive(Clone)]
pub struct SurfaceTable {
    host: Arc<dyn SurfaceHost>,
    state: Arc<Mutex<TableState>>,
}

impl SurfaceTable {
    pub fn new(host: Arc<dyn SurfaceHost>) -> Self {
        Self {
            host,
            state: Arc::new(Mutex::new(TableState {
                bands: HashMap::new(),
                disposed: false,
            })),
        }
    }

    fn band_of(&self, session_id: &str) -> Arc<Mutex<SessionBand>> {
        let mut state = self.state.lock().expect("surface table poisoned");
        state
            .bands
            .entry(session_id.into())
            .or_insert_with(|| Arc::new(Mutex::new(SessionBand::default())))
            .clone()
    }

    fn band(&self, session_id: &str) -> Option<Arc<Mutex<SessionBand>>> {
        self.state
            .lock()
            .expect("surface table poisoned")
            .bands
            .get(session_id)
            .cloned()
    }

    /// The latest snapshot of a session's band, drawing it first when nothing was drawn yet.
    pub async fn current(&self, session_id: &str) -> SurfaceSnapshot {
        let band = self.band_of(session_id);
        if band.lock().expect("surface band poisoned").generation == 0 {
            self.refresh(session_id).await;
        }
        band.lock().expect("surface band poisoned").snapshot()
    }

    /// Watch a session's band: the current snapshot first, then every redraw.
    /// Dropping the returned stream is the native cancellation signal.
    pub async fn watch(&self, session_id: &str) -> SurfaceWatch {
        let first = self.current(session_id).await;
        let (sender, receiver) = mpsc::channel(32);
        let band = self.band_of(session_id);
        band.lock()
            .expect("surface band poisoned")
            .watchers
            .push(sender.clone());
        // Preserve the documented first item even when the first redraw was
        // simultaneously queued through the watcher channel.
        let _ = sender.send(first).await;
        SurfaceWatch { receiver }
    }

    /// Redraw a session's band through the mods and notify watchers when the tree changed.
    ///
    /// Rust mutex serialization serves concurrent refreshes one at a time. The
    /// JavaScript implementation coalesces them to at most one extra pass; an
    /// unchanged tree keeps its generation here, so the client-visible effect is the same.
    pub async fn refresh(&self, session_id: &str) {
        let band = self.band_of(session_id);
        let (mut receiver, leader) = {
            let mut band_guard = band.lock().expect("surface band poisoned");
            let receiver = band_guard.render_epoch.subscribe();
            if band_guard.rendering {
                // One more pass after the one in flight serves every refresh
                // asked for meanwhile; subsequent callers share that same pass.
                band_guard.pending = true;
                (receiver, false)
            } else {
                band_guard.rendering = true;
                (receiver, true)
            }
        };
        if leader {
            self.render_loop(session_id, &band).await;
            return;
        }
        let started_at = *receiver.borrow();
        let _ = receiver.wait_for(|epoch| *epoch > started_at).await;
    }

    async fn render_loop(&self, session_id: &str, band: &Arc<Mutex<SessionBand>>) {
        loop {
            self.render_once(session_id, band).await;
            let mut band_guard = band.lock().expect("surface band poisoned");
            if band_guard.pending {
                band_guard.pending = false;
                continue;
            }
            band_guard.rendering = false;
            let epoch = band_guard.render_epoch.borrow().saturating_add(1);
            let _ = band_guard.render_epoch.send(epoch);
            break;
        }
    }

    /// Run the callback a button holds and redraw. A press from an earlier generation is ignored.
    pub async fn press(
        &self,
        session_id: &str,
        generation: u64,
        action_id: &str,
    ) -> SurfaceSnapshot {
        let band = self.band_of(session_id);
        let (action, current_generation) = {
            let band = band.lock().expect("surface band poisoned");
            (
                if generation == band.generation {
                    band.actions.get(action_id).cloned()
                } else {
                    None
                },
                band.generation,
            )
        };
        let Some(action) = action else {
            self.host.report(&format!(
                "band press ignored: {action_id} of generation {generation} is not on the current drawing ({current_generation})"
            ));
            return band.lock().expect("surface band poisoned").snapshot();
        };
        self.host.run_action(session_id, action).await;
        self.refresh(session_id).await;
        band.lock().expect("surface band poisoned").snapshot()
    }

    /// Note a `$.state` read: during a render it subscribes the band to the slot.
    pub fn state_read(&self, session_id: &str, slot: &str) {
        if let Some(band) = self.band(session_id) {
            if let Some(collecting) = &mut band.lock().expect("surface band poisoned").collecting {
                collecting.insert(slot.into());
            }
        }
    }

    /// Note a `$.state` write: a subscribed band redraws.
    pub fn state_written(&self, session_id: &str, slot: &str) {
        let Some(band) = self.band(session_id) else {
            return;
        };
        if !band
            .lock()
            .expect("surface band poisoned")
            .subscribed
            .contains(slot)
        {
            return;
        }
        let table = self.clone();
        let session_id = session_id.to_owned();
        tokio::spawn(async move {
            table.refresh(&session_id).await;
        });
    }

    /// Forget a session's band: its watch streams end and no further pass renders it.
    pub fn forget(&self, session_id: &str) {
        let band = self
            .state
            .lock()
            .expect("surface table poisoned")
            .bands
            .remove(session_id);
        if let Some(band) = band {
            let mut band = band.lock().expect("surface band poisoned");
            band.closed = true;
            band.watchers.clear();
        }
    }

    /// Stop drawing: every band is forgotten and its watch streams end.
    pub fn dispose(&self) {
        let session_ids = {
            let mut state = self.state.lock().expect("surface table poisoned");
            state.disposed = true;
            state.bands.keys().cloned().collect::<Vec<_>>()
        };
        for session_id in session_ids {
            self.forget(&session_id);
        }
    }

    async fn render_once(&self, session_id: &str, band: &Arc<Mutex<SessionBand>>) {
        {
            let state = self.state.lock().expect("surface table poisoned");
            let band_guard = band.lock().expect("surface band poisoned");
            if state.disposed || band_guard.closed {
                return;
            }
        }
        let input = UiRenderInput {
            component: UiComponent::AbovePrompt,
            surface: "AbovePrompt".into(),
            request_id: None,
            props: [
                ("bodyColumns".into(), self.host.columns().into()),
                ("hasSurvey".into(), false.into()),
                ("isWorking".into(), false.into()),
                ("maxRows".into(), self.host.rows().into()),
            ]
            .into_iter()
            .collect(),
            viewport: UiViewport {
                columns: self.host.columns(),
                rows: None,
            },
        };
        band.lock().expect("surface band poisoned").collecting = Some(HashSet::new());
        let mut tree = match self.host.render(session_id, input).await {
            Ok(tree) => tree,
            Err(error) => {
                self.host.report(&format!("band render failed: {error}"));
                UiNode::Empty
            }
        };
        {
            let mut band_guard = band.lock().expect("surface band poisoned");
            band_guard.subscribed.clear();
            if let Some(collecting) = band_guard.collecting.take() {
                band_guard.subscribed.extend(collecting);
            }
        }
        if let Some(problem) = tree_problem(&tree) {
            self.host.report(&format!(
                "a ui.render hook returned a tree that does not validate: {problem}"
            ));
            tree = UiNode::Empty;
        }
        // Action ids count up per drawing, so an unchanged tree serializes
        // identically and keeps its generation while receiving fresh closures.
        let mut actions = HashMap::new();
        let serialized = serialize_tree(&tree, |callback| {
            let id = format!("a{}", actions.len());
            actions.insert(id.clone(), callback);
            id
        });
        let next = if serialized.is_empty() {
            None
        } else {
            Some(serialized)
        };
        let mut watchers = Vec::new();
        let snapshot = {
            let mut band_guard = band.lock().expect("surface band poisoned");
            let unchanged = band_guard.generation > 0 && band_guard.tree == next;
            if unchanged {
                band_guard.actions = actions;
                None
            } else {
                band_guard.generation += 1;
                band_guard.tree = next;
                band_guard.actions = actions;
                watchers = band_guard.watchers.clone();
                Some(band_guard.snapshot())
            }
        };
        if let Some(snapshot) = snapshot {
            for watcher in watchers {
                let _ = watcher.send(snapshot.clone()).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::units::u063c::elements::{UiElement, UiElementKind, UiProps};

    struct Host {
        renders: AtomicUsize,
        reports: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SurfaceHost for Host {
        fn columns(&self) -> u32 {
            80
        }
        fn rows(&self) -> u32 {
            10
        }
        async fn render(&self, _session_id: &str, _input: UiRenderInput) -> Result<UiNode, String> {
            self.renders.fetch_add(1, Ordering::SeqCst);
            Ok(UiNode::element(UiElement::new(
                UiElementKind::Text,
                UiProps::new(),
                UiNode::text("band"),
            )))
        }
        async fn run_action(&self, _session_id: &str, action: UiAction) {
            action();
        }
        fn report(&self, line: &str) {
            self.reports.lock().unwrap().push(line.into());
        }
    }

    #[tokio::test]
    async fn unchanged_render_keeps_generation() {
        let table = SurfaceTable::new(Arc::new(Host {
            renders: AtomicUsize::new(0),
            reports: Mutex::new(Vec::new()),
        }));
        let first = table.current("s").await;
        table.refresh("s").await;
        let second = table.current("s").await;
        assert_eq!(first.generation, 1);
        assert_eq!(second.generation, 1);
        assert_eq!(second.tree, first.tree);
    }

    struct SlowHost {
        renders: AtomicUsize,
    }

    #[async_trait]
    impl SurfaceHost for SlowHost {
        fn columns(&self) -> u32 {
            120
        }
        fn rows(&self) -> u32 {
            10
        }
        async fn render(&self, _session_id: &str, _input: UiRenderInput) -> Result<UiNode, String> {
            let count = self.renders.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            Ok(UiNode::element(UiElement::new(
                UiElementKind::Text,
                UiProps::new(),
                UiNode::text(format!("render {count}")),
            )))
        }
        async fn run_action(&self, _session_id: &str, action: UiAction) {
            action();
        }
        fn report(&self, _line: &str) {}
    }

    #[tokio::test]
    async fn overlapping_refreshes_share_one_more_pass() {
        let host = Arc::new(SlowHost {
            renders: AtomicUsize::new(0),
        });
        let table = SurfaceTable::new(host.clone());
        let first = tokio::spawn({
            let table = table.clone();
            async move { table.refresh("s1").await }
        });
        tokio::task::yield_now().await;
        let second = tokio::spawn({
            let table = table.clone();
            async move { table.refresh("s1").await }
        });
        let third = tokio::spawn({
            let table = table.clone();
            async move { table.refresh("s1").await }
        });
        first.await.unwrap();
        second.await.unwrap();
        third.await.unwrap();
        assert_eq!(host.renders.load(Ordering::SeqCst), 2);
        let snapshot = table.current("s1").await;
        assert_eq!(snapshot.generation, 2);
    }
}
