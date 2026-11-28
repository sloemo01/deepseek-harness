//! Page-owned Loader entries; transport-independent reconciliation, retries and code replacement.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::join_all;
use serde_json::Value;

use super::entry_lifecycle::tear_down_entry_fiber;
use super::manifest::{BootManifest, parse_boot_manifest, read_release};
use super::notify::notify_subscribers;
use super::release_change::{ClientReleaseChange, ReleaseChangeGate};
use super::synced_config::{SyncedConfigActivation, SyncedConfigEntry};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientEntryFailure {
    pub id: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientEntryState {
    pub syncing: bool,
    pub failures: Vec<ClientEntryFailure>,
}

/// Numeric values mirror Cordis's const enum.
pub const FIBER_ACTIVE: i32 = 2;
pub const FIBER_FAILED: i32 = 3;

/// Module-table capabilities used within serialized entry operations.
pub trait ModuleIndex: Send + Sync {
    fn update(&self, manifest: BootManifest, managed: Vec<String>) -> Result<(), String>;
    fn invalidate_for_replacement(&self, id: &str, rev: &str) -> Result<(), String>;
    fn release_replaced(&self, id: &str);
    fn prune(&self, roots: Vec<String>);
}

#[async_trait]
pub trait EntryModulePort: Send + Sync {
    fn manifest(&self) -> BootManifest;
    async fn prefetch(&self, id: &str) -> Result<(), String>;
    async fn import(&self, id: &str) -> Result<(), String>;
    fn invalidate(&self, id: &str, rev: Option<&str>) -> Result<(), String>;
}

/// Native port of the Loader entry operations consumed by reconciliation.
#[async_trait]
pub trait ClientEntryPort: Send + Sync {
    /// Loader registry key (not the package id).
    fn loader_key(&self) -> String;
    /// Current fiber state, using the Cordis numeric states; none when no fiber exists.
    fn fiber_state(&self) -> Option<i32>;
    fn options_config(&self) -> Value;
    async fn refresh(&self) -> Result<(), String>;
    async fn update(&self, config: Value, retry_unchanged: bool) -> Result<(), String>;
    async fn await_fiber(&self) -> Result<(), String>;
    async fn wait_inertia(&self);
    async fn tear_down_fiber(&self) -> Result<(), String>;
}

/// Native port of the vendored Loader's entry operations.
#[async_trait]
pub trait ClientLoaderPort: Send + Sync {
    fn ensure_id(&self, package: &str) -> String;
    async fn create(&self, package: &str) -> Result<(), String>;
    fn resolve(&self, loader_key: &str) -> Option<Arc<dyn ClientEntryPort>>;
    fn remove(&self, loader_key: &str);
    async fn await_all(&self);
    fn entry_names(&self) -> Vec<String>;
    fn log_error(&self, message: &str) {
        dsh_ui_prelude::tracing::error!("{message}");
    }
}

fn entry_targets(manifest: &BootManifest) -> String {
    let rows = manifest
        .modules
        .iter()
        .map(|row| {
            serde_json::json!([
                row.id.clone(),
                row.rev.clone(),
                row.inject.clone(),
                row.external.clone()
            ])
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&rows).expect("entry targets serialize")
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Manages only entries created from the Host manifest; other Loader contributors retain ownership.
pub struct ClientEntries {
    snapshot: Mutex<ClientEntryState>,
    listeners: Arc<Mutex<Vec<Listener>>>,
    release: ReleaseChangeGate,
    managed: Mutex<BTreeMap<String, Arc<dyn ClientEntryPort>>>,
    synced: Mutex<BTreeMap<String, Arc<SyncedConfigEntry>>>,
    revisions: Mutex<BTreeMap<String, String>>,
    loader: Mutex<Option<Arc<dyn ClientLoaderPort>>>,
    queue: dsh_prelude::tokio::sync::Mutex<()>,
    desired: Mutex<BootManifest>,
    generation: Mutex<u64>,
    stopped: Mutex<bool>,
    modules: Arc<dyn EntryModulePort>,
    index: Arc<dyn ModuleIndex>,
}

impl ClientEntries {
    pub fn new(modules: Arc<dyn EntryModulePort>, index: Arc<dyn ModuleIndex>) -> Self {
        let manifest = modules.manifest();
        Self {
            snapshot: Mutex::new(ClientEntryState::default()),
            listeners: Arc::new(Mutex::new(Vec::new())),
            release: ReleaseChangeGate::new(manifest.release.clone()),
            managed: Mutex::new(BTreeMap::new()),
            synced: Mutex::new(BTreeMap::new()),
            revisions: Mutex::new(BTreeMap::new()),
            loader: Mutex::new(None),
            queue: dsh_prelude::tokio::sync::Mutex::new(()),
            desired: Mutex::new(manifest),
            generation: Mutex::new(0),
            stopped: Mutex::new(false),
            modules,
            index,
        }
    }

    pub fn state(&self) -> ClientEntryState {
        self.snapshot.lock().expect("entries poisoned").clone()
    }

    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: Listener = Arc::new(listener);
        self.listeners
            .lock()
            .expect("entry listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.listeners);
        move || {
            listeners
                .lock()
                .expect("entry listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    pub fn release_change(&self) -> Option<ClientReleaseChange> {
        self.release.change()
    }

    pub fn subscribe_release_change(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl FnOnce() {
        self.release.subscribe(listener)
    }

    pub fn dismiss_release(&self) {
        self.release.dismiss();
    }

    /// Create the initial roster and retain its entry identities for subsequent reconciliation.
    pub async fn start(
        &self,
        loader: Arc<dyn ClientLoaderPort>,
        manifest: BootManifest,
    ) -> Result<(), String> {
        {
            let mut slot = self.loader.lock().expect("entries poisoned");
            if slot.is_some() {
                return Err("client-modules: entries already started".to_owned());
            }
            *slot = Some(Arc::clone(&loader));
        }
        *self.desired.lock().expect("entries poisoned") = manifest.clone();
        self.apply_config(&manifest);
        let _guard = self.queue.lock().await;
        let desired = self.desired.lock().expect("entries poisoned").clone();
        let creations = desired.plugins.iter().map(|row| {
            let loader = Arc::clone(&loader);
            async move {
                if let Err(error) =
                    Self::create_static(loader.clone(), &row.id, &self.managed).await
                {
                    loader.log_error(&error);
                }
            }
        });
        join_all(creations).await;
        loader.await_all().await;
        for row in self.modules.manifest().modules {
            self.revisions
                .lock()
                .expect("entries poisoned")
                .insert(row.id, row.rev);
        }
        Ok(())
    }

    async fn create_static(
        loader: Arc<dyn ClientLoaderPort>,
        id: &str,
        managed: &Mutex<BTreeMap<String, Arc<dyn ClientEntryPort>>>,
    ) -> Result<(), String> {
        let key = loader.ensure_id(id);
        let result = loader.create(id).await;
        if let Some(entry) = loader.resolve(&key) {
            managed
                .lock()
                .expect("entries poisoned")
                .insert(id.to_owned(), entry);
        }
        result
    }

    /// Validate and queue the latest full Host graph. Other-release graphs are
    /// compared before validation and never enter the queue.
    pub async fn sync(&self, graph: &Value) -> Result<(), String> {
        if !self.release.observe(read_release(graph)) {
            return Ok(());
        }
        let manifest = parse_boot_manifest(graph)?;
        let generation = {
            let mut desired = self.desired.lock().expect("entries poisoned");
            let mut generation = self.generation.lock().expect("entries poisoned");
            if entry_targets(&manifest) != entry_targets(&desired) {
                *generation += 1;
            }
            *desired = manifest.clone();
            *generation
        };
        if self.loader.lock().expect("entries poisoned").is_some() {
            self.apply_config(&manifest);
        }
        let _guard = self.queue.lock().await;
        let result = self.reconcile(generation).await;
        if let Err(error) = &result {
            self.publish_task_failure("graph", error);
        }
        result
    }

    /// Retry failed entries against the latest graph, including unchanged revisions.
    pub async fn retry(&self) -> Result<(), String> {
        let generation = {
            let mut generation = self.generation.lock().expect("entries poisoned");
            *generation += 1;
            *generation
        };
        let _guard = self.queue.lock().await;
        let result = self.reconcile(generation).await;
        if let Err(error) = &result {
            self.publish_task_failure("graph", error);
        }
        result
    }

    /// Replace one entry's code in the same serialized operation stream as graph updates.
    pub async fn reload(&self, id: &str, rev: &str) -> Result<(), String> {
        let result = self.reload_queued(id, rev).await;
        if let Err(error) = &result {
            self.publish_task_failure(id, error);
        }
        result
    }

    async fn reload_queued(&self, id: &str, rev: &str) -> Result<(), String> {
        if !self.release.matches() {
            return Ok(());
        }
        {
            let mut desired = self.desired.lock().expect("entries poisoned");
            desired.modules = desired
                .modules
                .iter()
                .cloned()
                .map(|mut row| {
                    if row.id == id {
                        row.rev = rev.to_owned();
                    }
                    row
                })
                .collect();
        }
        let _guard = self.queue.lock().await;
        let desired = self
            .desired
            .lock()
            .expect("entries poisoned")
            .modules
            .iter()
            .find(|row| row.id == id)
            .cloned();
        if *self.stopped.lock().expect("entries poisoned") || desired.is_none() {
            return Ok(());
        }
        let desired = desired.expect("checked above");
        let entry = self
            .managed
            .lock()
            .expect("entries poisoned")
            .get(id)
            .cloned();
        if entry.is_none() {
            self.modules.invalidate(id, Some(desired.rev.as_str()))?;
            return self
                .reconcile(*self.generation.lock().expect("entries poisoned"))
                .await;
        }
        if self
            .revisions
            .lock()
            .expect("entries poisoned")
            .get(id)
            .is_some_and(|current| current == rev)
        {
            return Ok(());
        }
        self.publish(ClientEntryState {
            syncing: true,
            failures: self
                .state()
                .failures
                .into_iter()
                .filter(|failure| failure.id != id)
                .collect(),
        });
        let generation = *self.generation.lock().expect("entries poisoned");
        self.replace(entry.expect("checked above"), id, rev, generation)
            .await?;
        self.publish(ClientEntryState {
            syncing: false,
            failures: self.state().failures,
        });
        Ok(())
    }

    /// The synced Config object of a package's current plugin activation.
    pub fn resolve_config_by_package(
        &self,
        package_name: &str,
    ) -> Option<Arc<SyncedConfigActivation>> {
        self.synced
            .lock()
            .expect("entries poisoned")
            .get(package_name)
            .and_then(|entry| entry.config())
    }

    /// Create the Config object a native activation receives. This explicit
    /// hook is the Rust equivalent of the source's Cordis `internal/config`
    /// waterfall interception.
    pub fn activate_config(&self, package_name: &str) -> Option<Arc<SyncedConfigActivation>> {
        self.synced
            .lock()
            .expect("entries poisoned")
            .get(package_name)
            .map(|entry| entry.activate())
    }

    pub fn release_config_object(
        &self,
        package_name: &str,
        config: Option<&Arc<SyncedConfigActivation>>,
    ) {
        if let Some(entry) = self
            .synced
            .lock()
            .expect("entries poisoned")
            .get(package_name)
        {
            entry.release(config);
        }
    }

    fn release_config(&self, id: &str) {
        if let Some(entry) = self.synced.lock().expect("entries poisoned").get(id) {
            entry.release_current();
        }
    }

    fn apply_config(&self, manifest: &BootManifest) {
        for row in &manifest.plugins {
            let values = row.config.clone().unwrap_or_default();
            let mut synced = self.synced.lock().expect("entries poisoned");
            if let Some(entry) = synced.get(&row.id) {
                entry.update(values);
            } else {
                synced.insert(row.id.clone(), Arc::new(SyncedConfigEntry::new(values)));
            }
        }
    }

    fn publish(&self, snapshot: ClientEntryState) {
        *self.snapshot.lock().expect("entries poisoned") = snapshot;
        notify_subscribers(
            &self
                .listeners
                .lock()
                .expect("entry listeners poisoned")
                .clone(),
            "synchronization",
        );
    }

    fn publish_task_failure(&self, subject: &str, message: &str) {
        let mut failures = self.state().failures;
        failures.retain(|failure| failure.id != subject);
        failures.push(ClientEntryFailure {
            id: subject.to_owned(),
            message: message.to_owned(),
        });
        self.publish(ClientEntryState {
            syncing: false,
            failures,
        });
    }

    fn current(&self, generation: u64) -> bool {
        !*self.stopped.lock().expect("entries poisoned")
            && generation == *self.generation.lock().expect("entries poisoned")
    }

    async fn create(&self, loader: Arc<dyn ClientLoaderPort>, id: &str) -> Result<(), String> {
        Self::create_static(loader, id, &self.managed).await
    }

    async fn replace(
        &self,
        entry: Arc<dyn ClientEntryPort>,
        id: &str,
        rev: &str,
        generation: u64,
    ) -> Result<(), String> {
        self.index.invalidate_for_replacement(id, rev)?;
        self.modules.prefetch(id).await?;
        if !self.current(generation) {
            return Ok(());
        }
        self.release_config(id);
        tear_down_entry_fiber(&entry).await?;
        self.index.release_replaced(id);
        if !self.current(generation) {
            return Ok(());
        }
        self.modules.import(id).await?;
        if !self.current(generation) {
            return Ok(());
        }
        entry.refresh().await?;
        entry.await_fiber().await?;
        if entry.fiber_state().is_none() {
            return Err(format!("client-modules: {id} import failed (see console)"));
        }
        self.revisions
            .lock()
            .expect("entries poisoned")
            .insert(id.to_owned(), rev.to_owned());
        Ok(())
    }

    async fn reconcile(&self, generation: u64) -> Result<(), String> {
        if !self.current(generation) {
            return Ok(());
        }
        let Some(loader) = self.loader.lock().expect("entries poisoned").clone() else {
            return Err("client-modules: entries have not started".to_owned());
        };
        let manifest = self.desired.lock().expect("entries poisoned").clone();
        self.publish(ClientEntryState {
            syncing: true,
            failures: Vec::new(),
        });
        let mut failures = Vec::<ClientEntryFailure>::new();
        self.index.update(
            manifest.clone(),
            self.managed
                .lock()
                .expect("entries poisoned")
                .keys()
                .cloned()
                .collect(),
        )?;
        let wanted = manifest
            .plugins
            .iter()
            .map(|row| row.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let managed_rows = self
            .managed
            .lock()
            .expect("entries poisoned")
            .iter()
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .collect::<Vec<_>>();
        for (id, entry) in managed_rows {
            if wanted.contains(&id) {
                continue;
            }
            self.release_config(&id);
            loader.remove(&entry.loader_key());
            self.managed.lock().expect("entries poisoned").remove(&id);
            self.revisions.lock().expect("entries poisoned").remove(&id);
            entry.wait_inertia().await;
        }
        for row in &manifest.modules {
            if !self.current(generation) {
                break;
            }
            let result: Result<(), String> = async {
                let entry = self
                    .managed
                    .lock()
                    .expect("entries poisoned")
                    .get(&row.id)
                    .cloned();
                if entry.is_none() {
                    self.modules.prefetch(&row.id).await?;
                    if !self.current(generation) {
                        return Ok(());
                    }
                    self.modules.import(&row.id).await?;
                    if !self.current(generation) {
                        return Ok(());
                    }
                    self.create(Arc::clone(&loader), &row.id).await?;
                    self.revisions
                        .lock()
                        .expect("entries poisoned")
                        .insert(row.id.clone(), row.rev.clone());
                } else {
                    let entry = entry.expect("checked above");
                    let revision = self
                        .revisions
                        .lock()
                        .expect("entries poisoned")
                        .get(&row.id)
                        .cloned();
                    if revision.as_deref() != Some(row.rev.as_str())
                        || entry.fiber_state().is_none()
                    {
                        self.replace(entry, &row.id, &row.rev, generation).await?;
                    } else if entry.fiber_state() == Some(FIBER_FAILED) {
                        entry.update(entry.options_config(), true).await?;
                    }
                }
                Ok(())
            }
            .await;
            if let Err(error) = result {
                failures.push(ClientEntryFailure {
                    id: row.id.clone(),
                    message: error,
                });
            }
        }
        loader.await_all().await;
        let managed_rows = self
            .managed
            .lock()
            .expect("entries poisoned")
            .iter()
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .collect::<Vec<_>>();
        for (id, entry) in managed_rows {
            if failures.iter().any(|failure| failure.id == id)
                || entry.fiber_state() == Some(FIBER_ACTIVE)
            {
                continue;
            }
            if entry.fiber_state().is_none() {
                failures.push(ClientEntryFailure {
                    message: format!("client-modules: {id} import failed (see console)"),
                    id,
                });
                continue;
            }
            match entry.await_fiber().await {
                Ok(()) => failures.push(ClientEntryFailure {
                    message: format!("client-modules: {id} is waiting for activation"),
                    id,
                }),
                Err(error) => failures.push(ClientEntryFailure { id, message: error }),
            }
        }
        self.index.prune(loader.entry_names());
        if self.current(generation) {
            self.publish(ClientEntryState {
                syncing: false,
                failures,
            });
        }
        Ok(())
    }

    /// Stop reconciliation and invalidate any queued generation.
    pub fn stop(&self) {
        *self.stopped.lock().expect("entries poisoned") = true;
        *self.generation.lock().expect("entries poisoned") += 1;
    }
}
