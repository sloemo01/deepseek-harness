//! Settings › Agent presets state: the roster, the new-task default, and the
//! read-only composition viewer (`section-store.ts`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dsh_ui_prelude::futures::future::{FutureExt, LocalBoxFuture, Shared};

use super::locale::PresetCopy;
use super::remote::{AgentPresetsRemote, SettingsRemote};
use super::settings_store::{requires_coding_tools, write_default_preset};
use super::store::{Observable, SnapshotStore, completion};
use super::types::{AgentPresetRow, ConfigFormStatus, PresetFormSnapshot};

/// The read-only composition viewer over one preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetView {
    /// The preset being read.
    pub id: String,
    /// Display name the preset published, or its id.
    pub title: String,
    /// The declared child plugin list as YAML.
    pub content: String,
}

/// Section roster status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionStatus {
    Idle,
    Loading,
    Ready,
    Error,
}

/// Settings page state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPresetSectionState {
    pub status: SectionStatus,
    pub error: Option<String>,
    pub saving: bool,
    /// Full roster, broken rows included.
    pub rows: Vec<AgentPresetRow>,
    /// The open viewer, or `None`.
    pub view: Option<PresetView>,
}

impl Default for AgentPresetSectionState {
    fn default() -> Self {
        Self {
            status: SectionStatus::Idle,
            error: None,
            saving: false,
            rows: Vec::new(),
            view: None,
        }
    }
}

/// Blank-session synchronization callback: resolves to a refusal message.
pub type BlankSessionSync = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Option<String>>>;

struct Inner {
    store: SnapshotStore<AgentPresetSectionState>,
    agent_presets: Rc<dyn AgentPresetsRemote>,
    settings: Rc<dyn SettingsRemote>,
    form: Rc<dyn Observable<PresetFormSnapshot>>,
    copy: Rc<dyn PresetCopy>,
    loading: RefCell<Option<Shared<LocalBoxFuture<'static, ()>>>>,
    pending_save: RefCell<Option<completion::Waiter>>,
    view_request: Cell<u64>,
}

/// Loads the roster, writes the default, and reads one composition at a time.
#[derive(Clone)]
pub struct AgentPresetSectionController {
    inner: Rc<Inner>,
}

impl AgentPresetSectionController {
    /// A controller over the Remote namespaces, the `agent-preset-registry`
    /// config form, and the bound `settings.agentPreset` translator.
    pub fn new(
        agent_presets: Rc<dyn AgentPresetsRemote>,
        settings: Rc<dyn SettingsRemote>,
        form: Rc<dyn Observable<PresetFormSnapshot>>,
        copy: Rc<dyn PresetCopy>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                store: SnapshotStore::new(AgentPresetSectionState::default()),
                agent_presets,
                settings,
                form,
                copy,
                loading: RefCell::new(None),
                pending_save: RefCell::new(None),
                view_request: Cell::new(0),
            }),
        }
    }

    /// Observable roster, selection and viewer state.
    pub fn store(&self) -> &SnapshotStore<AgentPresetSectionState> {
        &self.inner.store
    }

    /// Refresh the roster; concurrent calls share one read.
    pub fn load(&self) -> LocalBoxFuture<'static, ()> {
        if let Some(loading) = self.inner.loading.borrow().clone() {
            return loading.boxed_local();
        }
        let this = self.clone();
        let shared = async move {
            match this.inner.agent_presets.list().await {
                Ok(roster) => this.inner.store.update(|s| {
                    s.status = SectionStatus::Ready;
                    s.error = None;
                    s.rows = roster.presets;
                }),
                Err(error) => this.inner.store.update(|s| {
                    s.status = SectionStatus::Error;
                    s.error = Some(error.message);
                }),
            }
            *this.inner.loading.borrow_mut() = None;
        }
        .boxed_local()
        .shared();
        *self.inner.loading.borrow_mut() = Some(shared.clone());
        shared.boxed_local()
    }

    /// Open one preset's declared composition. A current failure lands in
    /// `error`; a read superseded by close or another read is ignored.
    pub async fn view(&self, id: &str) {
        let request = self.inner.view_request.get() + 1;
        self.inner.view_request.set(request);
        self.inner.store.update(|s| {
            s.error = None;
            s.view = None;
        });
        let result = self.inner.agent_presets.read(id).await;
        if request != self.inner.view_request.get() {
            return;
        }
        match result {
            Ok(document) => {
                let view = PresetView {
                    id: id.to_owned(),
                    title: document.name.unwrap_or_else(|| id.to_owned()),
                    content: document.content,
                };
                self.inner.store.update(|s| s.view = Some(view));
            }
            Err(error) => self.inner.store.update(|s| s.error = Some(error.message)),
        }
    }

    /// Close the viewer.
    pub fn close_view(&self) {
        self.inner
            .view_request
            .set(self.inner.view_request.get() + 1);
        self.inner.store.update(|s| s.view = None);
    }

    /// Set the default and synchronize the current blank task when supplied.
    pub async fn make_default(&self, id: &str, sync: Option<BlankSessionSync>) {
        let settings = self.inner.settings.clone();
        let id = id.to_owned();
        self.save(
            async move { write_default_preset(&*settings, &id, None).await },
            sync,
        )
        .await;
    }

    /// Replace a hidden built-in default after accepted Coding Tools changes.
    /// `should_reset` is rechecked after each wait; it is false when tools are
    /// enabled or the owner is disposed.
    pub async fn reconcile_coding_tools(&self, should_reset: &dyn Fn() -> bool) {
        loop {
            let pending = self.inner.pending_save.borrow().clone();
            match pending {
                Some(waiter) => {
                    let _ = waiter.await;
                }
                None => break,
            }
        }
        if !should_reset() {
            return;
        }
        let form = self.inner.form.get();
        let revision = match (form.status, form.writable, form.revision) {
            (ConfigFormStatus::Ready, true, Some(revision)) => revision,
            _ => return,
        };
        self.load().await;
        if !should_reset() || self.inner.store.snapshot().status != SectionStatus::Ready {
            return;
        }
        let snapshot = self.inner.store.snapshot();
        let hidden = snapshot
            .rows
            .iter()
            .find(|row| row.is_default)
            .is_some_and(|row| requires_coding_tools(&row.id, row.name.as_deref()));
        if !hidden {
            return;
        }
        if !snapshot
            .rows
            .iter()
            .any(|row| row.id == "standard" && row.broken.is_none())
        {
            let message = self.inner.copy.t("standardUnavailable");
            self.inner.store.update(|s| s.error = Some(message));
            return;
        }
        let settings = self.inner.settings.clone();
        self.save(
            async move { write_default_preset(&*settings, "standard", Some(revision)).await },
            None,
        )
        .await;
    }

    async fn save(
        &self,
        write: impl std::future::Future<Output = Option<String>>,
        sync: Option<BlankSessionSync>,
    ) {
        if self.inner.store.snapshot().saving {
            return;
        }
        let (resolve, waiter) = completion::new();
        *self.inner.pending_save.borrow_mut() = Some(waiter);
        self.inner.store.update(|s| {
            s.saving = true;
            s.error = None;
        });
        let failure = async {
            let error = write.await;
            self.load().await;
            if error.is_some() {
                return error;
            }
            let selected = self
                .inner
                .store
                .snapshot()
                .rows
                .iter()
                .find(|row| row.is_default)
                .map(|r| r.id.clone());
            match (selected, sync) {
                (Some(selected), Some(sync)) => sync(selected).await,
                _ => None,
            }
        }
        .await;
        if let Some(error) = failure {
            self.inner.store.update(|s| s.error = Some(error));
        }
        *self.inner.pending_save.borrow_mut() = None;
        self.inner.store.update(|s| s.saving = false);
        let _ = resolve.send(());
    }
}
