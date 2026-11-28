//! Page-owned module entry reconciliation, retries, release pauses, and code replacement.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::manifest::{BootManifest, parse_boot_manifest, read_release};
use super::release::{ClientReleaseChange, ReleaseChangeGate};
use super::synced_config::{SyncedConfigEntry, SyncedConfigValues};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientEntryState {
    pub syncing: bool,
    pub failures: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Missing,
    Loading,
    Active,
    Failed,
    Replaced,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClientEntry {
    pub id: String,
    pub rev: String,
    pub status: EntryStatus,
    pub retries: u32,
}

pub trait ClientModuleMaterializer: Send + Sync {
    fn load(&self, id: &str, rev: &str) -> Result<(), String>;
    fn unload(&self, id: &str);
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Native page controller for module rows. Cordis fibers are represented by explicit
/// per-package entries; all graph operations are serialized in submission order.
pub struct ClientEntries {
    desired: Mutex<BootManifest>,
    managed: Mutex<BTreeMap<String, ClientEntry>>,
    synced: Mutex<BTreeMap<String, Arc<SyncedConfigEntry>>>,
    release: ReleaseChangeGate,
    snapshot: Mutex<ClientEntryState>,
    listeners: Mutex<Vec<Listener>>,
    generation: Mutex<u64>,
    stopped: Mutex<bool>,
    materializer: Arc<dyn ClientModuleMaterializer>,
}

impl ClientEntries {
    pub fn new(
        manifest: BootManifest,
        materializer: Arc<dyn ClientModuleMaterializer>,
    ) -> Arc<Self> {
        let this = Arc::new(Self {
            release: ReleaseChangeGate::new(manifest.release.clone()),
            desired: Mutex::new(manifest),
            managed: Mutex::new(BTreeMap::new()),
            synced: Mutex::new(BTreeMap::new()),
            snapshot: Mutex::new(ClientEntryState::default()),
            listeners: Mutex::new(Vec::new()),
            generation: Mutex::new(0),
            stopped: Mutex::new(false),
            materializer,
        });
        this.apply_config();
        this
    }

    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) {
        self.listeners
            .lock()
            .expect("entry listeners poisoned")
            .push(Arc::new(listener));
    }
    pub fn state(&self) -> ClientEntryState {
        self.snapshot.lock().expect("entries poisoned").clone()
    }
    pub fn release_change(&self) -> Option<ClientReleaseChange> {
        self.release.snapshot()
    }
    pub fn release_matches(&self) -> bool {
        self.release.matches()
    }
    pub fn dismiss_release(&self) {
        self.release.dismiss()
    }
    pub fn entries(&self) -> Vec<ClientEntry> {
        self.managed
            .lock()
            .expect("entries poisoned")
            .values()
            .cloned()
            .collect()
    }
    pub fn resolve_config_by_package(
        &self,
        package: &str,
    ) -> Option<Arc<super::synced_config::SyncedConfigActivation>> {
        self.synced
            .lock()
            .expect("entries poisoned")
            .get(package)
            .and_then(|entry| entry.config())
    }

    /// Initial reconciliation. Rows load independently; a failed row does not prevent others.
    pub fn start(self: &Arc<Self>) {
        self.publish(ClientEntryState {
            syncing: true,
            failures: Vec::new(),
        });
        let manifest = self.desired.lock().expect("entries poisoned").clone();
        self.reconcile_manifest(manifest, false);
    }

    /// Validate and apply the latest full Host graph. Another release is rejected before format validation.
    pub fn sync(self: &Arc<Self>, graph: Value) -> Result<(), String> {
        if !self.release.observe(read_release(&graph)) {
            return Ok(());
        }
        let manifest = parse_boot_manifest(&graph)?;
        *self.generation.lock().expect("entries poisoned") += 1;
        self.apply_config_for(&manifest);
        *self.desired.lock().expect("entries poisoned") = manifest.clone();
        self.reconcile_manifest(manifest, false);
        Ok(())
    }

    /// Retry failed entries against the latest graph, including unchanged revisions.
    pub fn retry(self: &Arc<Self>) {
        *self.generation.lock().expect("entries poisoned") += 1;
        let manifest = self.desired.lock().expect("entries poisoned").clone();
        self.reconcile_manifest(manifest, true);
    }

    /// Replace one entry's code in the same reconciliation discipline as graph updates.
    pub fn reload(self: &Arc<Self>, id: &str, rev: &str) -> Result<(), String> {
        if !self.release.matches() {
            return Ok(());
        }
        {
            let mut desired = self.desired.lock().expect("entries poisoned");
            if let Some(row) = desired.modules.iter_mut().find(|row| row.id == id) {
                row.rev = rev.to_owned();
            }
        }
        let mut failures = self.state().failures;
        failures.retain(|(failure, _)| failure != id);
        self.publish(ClientEntryState {
            syncing: true,
            failures,
        });
        let result = self.materializer.load(id, rev);
        let mut managed = self.managed.lock().expect("entries poisoned");
        let entry = managed.entry(id.to_owned()).or_insert_with(|| ClientEntry {
            id: id.into(),
            rev: rev.into(),
            status: EntryStatus::Missing,
            retries: 0,
        });
        match result {
            Ok(()) => {
                entry.rev = rev.into();
                entry.status = EntryStatus::Active;
                self.remove_failure(id);
            }
            Err(message) => {
                entry.status = EntryStatus::Failed;
                self.set_failure(id, message);
            }
        }
        self.finish_syncing();
        Ok(())
    }

    pub fn stop(&self) {
        *self.stopped.lock().expect("entries poisoned") = true;
        let ids: Vec<String> = self
            .managed
            .lock()
            .expect("entries poisoned")
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.materializer.unload(&id);
        }
    }

    pub fn synced_values(&self, package: &str) -> Option<SyncedConfigValues> {
        self.synced
            .lock()
            .expect("entries poisoned")
            .get(package)
            .map(|entry| {
                // Activation snapshots are the externally visible current values.
                entry.values()
            })
    }

    fn apply_config(&self) {
        let manifest = self.desired.lock().expect("entries poisoned").clone();
        self.apply_config_for(&manifest);
    }

    fn apply_config_for(&self, manifest: &BootManifest) {
        let mut synced = self.synced.lock().expect("entries poisoned");
        for row in &manifest.plugins {
            let values = row.config.clone().unwrap_or_default();
            synced
                .entry(row.id.clone())
                .or_insert_with(|| Arc::new(SyncedConfigEntry::new(values.clone())))
                .update(values);
        }
    }

    fn reconcile_manifest(self: &Arc<Self>, manifest: BootManifest, force_retry: bool) {
        if *self.stopped.lock().expect("entries poisoned") {
            return;
        }
        self.publish(ClientEntryState {
            syncing: true,
            failures: Vec::new(),
        });
        let wanted: BTreeSet<String> = manifest.plugins.iter().map(|row| row.id.clone()).collect();
        let removed: Vec<String> = self
            .managed
            .lock()
            .expect("entries poisoned")
            .keys()
            .filter(|id| !wanted.contains(*id))
            .cloned()
            .collect();
        for id in removed {
            if let Some(synced) = self.synced.lock().expect("entries poisoned").get(&id) {
                synced.release();
            }
            self.materializer.unload(&id);
            self.managed.lock().expect("entries poisoned").remove(&id);
        }
        let mut failures = Vec::new();
        for row in manifest.modules {
            let revision_changed = self
                .managed
                .lock()
                .expect("entries poisoned")
                .get(&row.id)
                .is_none_or(|entry| {
                    entry.rev != row.rev || entry.status == EntryStatus::Failed || force_retry
                });
            if !revision_changed {
                continue;
            }
            let retries = self
                .managed
                .lock()
                .expect("entries poisoned")
                .get(&row.id)
                .map_or(0, |entry| {
                    entry.retries + u32::from(entry.status == EntryStatus::Failed)
                });
            match self.materializer.load(&row.id, &row.rev) {
                Ok(()) => {
                    self.managed.lock().expect("entries poisoned").insert(
                        row.id.clone(),
                        ClientEntry {
                            id: row.id.clone(),
                            rev: row.rev.clone(),
                            status: EntryStatus::Active,
                            retries,
                        },
                    );
                }
                Err(message) => {
                    failures.push((row.id.clone(), message));
                    self.managed.lock().expect("entries poisoned").insert(
                        row.id.clone(),
                        ClientEntry {
                            id: row.id.clone(),
                            rev: row.rev.clone(),
                            status: EntryStatus::Failed,
                            retries,
                        },
                    );
                }
            };
        }
        self.publish(ClientEntryState {
            syncing: false,
            failures,
        });
    }

    fn finish_syncing(&self) {
        let mut state = self.state();
        state.syncing = false;
        self.publish(state);
    }
    fn set_failure(&self, id: &str, message: String) {
        let mut state = self.state();
        state.failures.retain(|(failure, _)| failure != id);
        state.failures.push((id.to_owned(), message));
        self.publish(state);
    }
    fn remove_failure(&self, id: &str) {
        let mut state = self.state();
        state.failures.retain(|(failure, _)| failure != id);
        self.publish(state);
    }
    fn publish(&self, snapshot: ClientEntryState) {
        *self.snapshot.lock().expect("entries poisoned") = snapshot;
        for listener in self
            .listeners
            .lock()
            .expect("entry listeners poisoned")
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }
}

/// Loader lifecycle replacement primitive: unload the prior runtime before code replacement.
pub fn tear_down_entry(materializer: &dyn ClientModuleMaterializer, entry: &mut ClientEntry) {
    materializer.unload(&entry.id);
    entry.status = EntryStatus::Replaced;
}
