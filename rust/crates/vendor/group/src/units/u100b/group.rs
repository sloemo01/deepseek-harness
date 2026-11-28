//! `EntryGroup` and `Group` ported from `vendor/loader/src/config/group.ts`.
//!
//! An `EntryGroup` is the runtime owner for a list of child loader entries:
//! it creates or replaces entries from entry options, reconciles its `data`
//! against updated config lists, and unregisters entries before disposal so
//! observers can distinguish removal from self-disposal. `Group` is the
//! plugin that mounts such a nested group inside a cordis runtime.

use dsh_cordis::js_bridge::validate_entry_options;
use dsh_prelude::{anyhow::Result, async_trait, serde_json::Value, tokio, tracing};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::units::u100b::driver::{EntryDriver, EntryFiber};
use crate::units::u100b::error::EntryValidationError;
use crate::units::u100b::options::{
    ReconKey, ensure_id, keyed_entries, merged_key_order, sort_keys,
};

/// Tree-local id separator, `EntryTree.sep` in the source. Nested entry ids
/// are prefixed with their owning entry's full id joined by this separator.
pub const ENTRY_TREE_SEP: char = ':';

static GROUP_TOKENS: AtomicU64 = AtomicU64::new(1);

/// Shared state of one entry tree: the tree-local entry store plus the
/// anonymous-key token seed used by reconciliation.
///
/// The store mirrors `EntryTree.store`: entries are keyed by tree-local id
/// and shared by every group of the same tree, so generated ids are unique
/// across nested groups.
pub struct TreeState {
    store: HashMap<String, Entry>,
    token_seed: u64,
}

impl TreeState {
    pub fn new() -> Self {
        Self {
            store: HashMap::new(),
            token_seed: 0,
        }
    }

    /// Tree-local entry ids currently registered in this tree.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.store.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn contains(&self, id: &str) -> bool {
        self.store.contains_key(id)
    }
}

impl Default for TreeState {
    fn default() -> Self {
        Self::new()
    }
}

/// One configured plugin node owned by a group, analogous to the loader
/// `Entry` as far as `vendor/group` drives it.
pub struct Entry {
    /// The entry's options. After a successful create this is the same shared
    /// object the group's `data` list carries, matching the reference
    /// identity upstream relies on for `unlink`.
    pub options: Arc<Value>,
    /// Token of the group that currently owns this entry.
    parent: u64,
    fiber: Option<Box<dyn EntryFiber>>,
}

/// Payload of the `loader/partial-dispose` observation, mirroring the event
/// upstream emits on the group context as
/// `emit('loader/partial-dispose', entry, entry.options, restart)`.
///
/// The canonical Rust runtime context has no event bus yet; the group reports
/// through this hook instead, and integration can re-publish it wherever the
/// runtime grows an event surface.
#[derive(Debug, Clone)]
pub struct PartialDispose {
    /// Tree-local id of the entry being disposed.
    pub id: String,
    /// The entry's options at disposal time.
    pub options: Arc<Value>,
    /// `true` when the disposal precedes an in-place restart, `false` for
    /// removal-driven disposal. `EntryGroup` removal paths always report
    /// `false`, matching the source.
    pub restart: bool,
}

type PartialDisposeHook = Arc<dyn Fn(PartialDispose) + Send + Sync>;

/// Runtime owner for a list of child loader entries.
///
/// Mirrors `EntryGroup` in `group.ts`. Entries are keyed in the tree store
/// by local id; `data` is the group's ordered config list and carries the
/// same shared option objects as the entries created from them.
pub struct EntryGroup {
    tree: Arc<Mutex<TreeState>>,
    driver: Arc<dyn EntryDriver>,
    token: u64,
    /// Full id of the entry that owns this group's tree, if any. Entry full
    /// ids prefix the tree-local id with it, mirroring the `Entry.id` getter.
    path_prefix: Option<String>,
    data: Vec<Arc<Value>>,
    on_partial_dispose: Option<PartialDisposeHook>,
}

impl EntryGroup {
    pub fn new(tree: Arc<Mutex<TreeState>>, driver: Arc<dyn EntryDriver>) -> Self {
        Self {
            tree,
            driver,
            token: GROUP_TOKENS.fetch_add(1, Ordering::Relaxed),
            path_prefix: None,
            data: Vec::new(),
            on_partial_dispose: None,
        }
    }

    /// Root group of a fresh in-memory tree.
    pub fn root(driver: Arc<dyn EntryDriver>) -> Self {
        Self::new(Arc::new(Mutex::new(TreeState::new())), driver)
    }

    /// The shared tree state, for constructing nested groups whose entries
    /// live in the same tree store.
    pub fn tree(&self) -> Arc<Mutex<TreeState>> {
        self.tree.clone()
    }

    /// Set the owning entry chain's full id prefix, mirroring how upstream
    /// nested entry ids are prefixed by `tree.ctx.fiber.entry.id`.
    pub fn with_path_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.path_prefix = Some(prefix.into());
        self
    }

    /// Install the `loader/partial-dispose` observation hook.
    pub fn on_partial_dispose(&mut self, hook: PartialDisposeHook) {
        self.on_partial_dispose = Some(hook);
    }

    /// The group's ordered config list, `data` in the source.
    pub fn data(&self) -> &[Arc<Value>] {
        &self.data
    }

    /// Full id of a tree-local id, mirroring the `Entry.id` getter: when the
    /// tree is owned by an entry chain, the chain's full id prefixes the
    /// local id with `EntryTree.sep`.
    pub fn full_id(&self, local: &str) -> String {
        match &self.path_prefix {
            Some(prefix) => format!("{prefix}{ENTRY_TREE_SEP}{local}"),
            None => local.to_owned(),
        }
    }

    fn emit_partial_dispose(&self, id: &str, options: Arc<Value>, restart: bool) {
        if let Some(hook) = &self.on_partial_dispose {
            hook(PartialDispose {
                id: id.to_owned(),
                options,
                restart,
            });
        }
    }

    /// Create or replace the entry for `options`.
    ///
    /// Invalid options reject with `EntryValidationError` and dispose any
    /// entry already registered under their id, mirroring `_reject`. A
    /// missing id is generated and written into `options` before activation,
    /// mirroring `ensureId`. Returns the full entry id.
    pub async fn create(&mut self, options: &mut Value) -> Result<String> {
        let issues = validate_entry_options(options, false);
        if !issues.is_empty() {
            return Err(self.reject(options, issues).await.into());
        }
        let id = {
            let tree = self.tree.lock().expect("tree poisoned");
            ensure_id(options, |candidate| tree.contains(candidate))
                .expect("validated options are objects")
        };
        // Upstream mutates the caller's object in place: `ensureId` writes
        // the generated id and `sortKeys` reorders the keys of the object
        // that both the entry and the group's data list reference.
        sort_keys(options);
        let shared = Arc::new(options.clone());
        let fiber = {
            let mut tree = self.tree.lock().expect("tree poisoned");
            let entry = tree.store.entry(id.clone()).or_insert_with(|| Entry {
                options: shared.clone(),
                parent: self.token,
                fiber: None,
            });
            // The entry may be moved from another group, so the parent
            // reference updates unconditionally, as in the source.
            entry.parent = self.token;
            entry.options = shared.clone();
            entry.fiber.take()
        };
        self.activate_entry(&id, shared, fiber).await?;
        Ok(self.full_id(&id))
    }

    /// The restart path of `entry.update(options, true, true)`: dispose any
    /// running fiber and activate the entry afresh unless it is disabled.
    /// `legacy_fiber` is the fiber displaced by the options replacement.
    async fn activate_entry(
        &mut self,
        id: &str,
        options: Arc<Value>,
        legacy_fiber: Option<Box<dyn EntryFiber>>,
    ) -> Result<()> {
        let disabled = self.entry_disabled(&options)?;
        if let Some(fiber) = legacy_fiber {
            if !disabled {
                self.emit_partial_dispose(id, options.clone(), true);
            }
            fiber.dispose().await;
        }
        if disabled {
            return Ok(());
        }
        let fiber = self.driver.activate(&options).await?;
        let mut tree = self.tree.lock().expect("tree poisoned");
        if let Some(entry) = tree.store.get_mut(id) {
            entry.fiber = Some(fiber);
        }
        Ok(())
    }

    /// Effective disabled state of one entry's own options, mirroring
    /// `Entry.disabled` restricted to the entry itself: group entries are
    /// always enabled. Parent-chain disabling depends on fiber ancestry,
    /// which is loader-runtime integration outside this crate's boundary.
    fn entry_disabled(&self, options: &Value) -> Result<bool> {
        if options.get("group") == Some(&Value::Bool(true)) {
            return Ok(false);
        }
        match options.get("disabled") {
            None => Ok(false),
            Some(disabled) => self.driver.resolve_disabled(disabled),
        }
    }

    /// Build the validation error for rejected options, disposing any entry
    /// already registered under their id, mirroring `_reject`. In-memory
    /// trees have no source positions, so no relocation frames exist and the
    /// error keeps its unrelocated message, matching upstream behavior for
    /// entries outside any source.
    async fn reject(
        &mut self,
        options: &Value,
        issues: Vec<dsh_cordis::js_bridge::ValidationIssue>,
    ) -> EntryValidationError {
        let error = EntryValidationError::new(issues);
        let Some(id) = options.get("id").and_then(Value::as_str) else {
            return error;
        };
        let removed = {
            let mut tree = self.tree.lock().expect("tree poisoned");
            tree.store.remove(id)
        };
        if let Some(mut entry) = removed {
            // Unregistered first, so the disposal is not taken for a
            // self-dispose. Upstream kicks the disposal without awaiting it
            // and emits synchronously; here the emission is synchronous and
            // the disposal is awaited before the error propagates.
            let options = entry.options.clone();
            self.emit_partial_dispose(id, options, false);
            if let Some(fiber) = entry.fiber.take() {
                fiber.dispose().await;
            }
        }
        error
    }

    /// Remove the exact options object from `data` if present, mirroring
    /// `unlink` with its reference-identity `indexOf` semantics.
    pub fn unlink(&mut self, options: &Arc<Value>) {
        if let Some(index) = self.data.iter().position(|item| Arc::ptr_eq(item, options)) {
            self.data.remove(index);
        }
    }

    /// Stop and remove the entry `id` when this group owns it.
    ///
    /// The entry is unregistered from the tree store before disposal so the
    /// loader can distinguish removal from self-disposal; unless `is_dispose`
    /// is set the entry's options are also unlinked from `data`.
    pub async fn remove(&mut self, id: &str, is_dispose: bool) {
        let entry = {
            let mut tree = self.tree.lock().expect("tree poisoned");
            match tree.store.get(id) {
                Some(entry) if entry.parent == self.token => {
                    tree.store.remove(id).expect("entry present")
                }
                _ => return,
            }
        };
        // Upstream order: unregister (above), kick the unawaited disposal,
        // unlink, then emit synchronously. Here the disposal is awaited
        // deterministically after the synchronous observations.
        if !is_dispose {
            self.unlink(&entry.options);
        }
        self.emit_partial_dispose(id, entry.options.clone(), false);
        if let Some(fiber) = entry.fiber {
            fiber.dispose().await;
        }
    }

    /// Reconcile the group against a new config list, mirroring `update`.
    ///
    /// Entries present in the new list are created (which replaces existing
    /// entries under the same id); entries only present in the old list are
    /// removed. Entries without ids are anonymous: they key under fresh
    /// symbols in the new map, so they are never matched across updates and
    /// are recreated every time, while old anonymous entries key under the
    /// literal string `"undefined"`. Falsy config elements never reach
    /// creation, matching the truthiness check of `if (newMap[id])`.
    ///
    /// Creation errors are logged, not propagated, as upstream does through
    /// `this.ctx.logger.error(error)`. Upstream reconciles the entries
    /// concurrently through `Promise.all`; here they are processed in the
    /// deterministic `Reflect.ownKeys` order of the merged key set.
    pub async fn update(&mut self, config: Vec<Value>) {
        let old_config = std::mem::take(&mut self.data);
        let old_values: Vec<Value> = old_config.iter().map(|v| (**v).clone()).collect();
        let mut token_seed = self.tree.lock().expect("tree poisoned").token_seed;
        let old_entries = keyed_entries(&old_values, true, &mut token_seed);
        let new_entries = keyed_entries(&config, false, &mut token_seed);
        self.tree.lock().expect("tree poisoned").token_seed = token_seed;

        let old_keys: Vec<ReconKey> = old_entries.iter().map(|e| e.key.clone()).collect();
        let new_keys: Vec<ReconKey> = new_entries.iter().map(|e| e.key.clone()).collect();
        let order = merged_key_order(&old_keys, &new_keys);

        // `this.data = config` is assigned before reconciliation in the
        // source; elements are upgraded in place to the id-injected shared
        // objects as entries are successfully created.
        self.data = config.iter().cloned().map(Arc::new).collect();

        for key in order {
            let new_entry = new_entries.iter().find(|e| e.key == key);
            let create = match new_entry {
                Some(entry) if entry.truthy => Some(entry.index),
                _ => None,
            };
            match create {
                Some(index) => {
                    let mut options = config[index].clone();
                    let result = self.create(&mut options).await;
                    // Propagate the object mutation of the source: whenever
                    // validation passed, the store entry's options are the
                    // shared id-injected, key-sorted object the data list
                    // must carry, regardless of the activation outcome.
                    if let Some(id) = options.get("id").and_then(Value::as_str) {
                        let shared = {
                            let tree = self.tree.lock().expect("tree poisoned");
                            tree.store.get(id).map(|entry| entry.options.clone())
                        };
                        if let (Some(shared), Some(slot)) = (shared, self.data.get_mut(index)) {
                            *slot = shared;
                        }
                    }
                    if let Err(error) = result {
                        tracing::error!("{error:#}");
                    }
                }
                None => {
                    if let ReconKey::Key(id) = &key {
                        self.remove(id, false).await;
                    }
                }
            }
        }
    }

    /// Dispose every entry of the group, mirroring `stop`: removals count as
    /// disposal, so `data` is not unlinked.
    pub async fn stop(&mut self) {
        let ids: Vec<String> = self
            .data
            .iter()
            .filter_map(|options| options.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        for id in ids {
            self.remove(&id, true).await;
        }
    }
}

/// Plugin that mounts a nested loader entry group, mirroring `Group` in
/// `group.ts`.
///
/// The initialization order of the source's `Service.init` generator is
/// preserved: the stop disposer is registered before the initial
/// reconciliation runs, so teardown stops the group even when mounting is
/// interrupted. Upstream subscribes to `internal/update` for live config
/// updates; the canonical Rust context has no event surface yet, so the
/// group's `update` entry point is exposed through the shared handle for
/// integration to wire once the hook exists.
#[derive(Clone)]
pub struct Group {
    inner: Arc<tokio::sync::Mutex<EntryGroup>>,
    config: Vec<Value>,
}

impl Group {
    /// Entries mounting this plugin pass their config — the nested entry
    /// list — plus the driver and tree of their parent group, mirroring
    /// `super(ctx, ctx.fiber.entry!.parent.tree)`.
    pub fn new(
        config: Vec<Value>,
        tree: Arc<Mutex<TreeState>>,
        driver: Arc<dyn EntryDriver>,
    ) -> Self {
        Self {
            inner: Arc::new(tokio::sync::Mutex::new(EntryGroup::new(tree, driver))),
            config,
        }
    }

    /// Shared handle to the mounted group, for reconciliation updates and
    /// teardown integration.
    pub fn handle(&self) -> Arc<tokio::sync::Mutex<EntryGroup>> {
        self.inner.clone()
    }

    /// Reconcile the group against a new config list. This is the
    /// `internal/update` listener body of the source.
    pub async fn update(&self, config: Vec<Value>) {
        self.inner.lock().await.update(config).await;
    }

    /// Default plugin config, `Group.initial` in the source: an empty entry
    /// list.
    pub fn initial() -> Vec<Value> {
        Vec::new()
    }
}

#[async_trait]
impl dsh_cordis::Plugin for Group {
    fn name(&self) -> &'static str {
        "group"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> Result<()> {
        // `yield () => this.stop()` precedes `await this.update(this.config)`
        // in the source generator: the stop disposer is registered first.
        let inner = self.inner.clone();
        ctx.effect(move || async move {
            inner.lock().await.stop().await;
        })?;
        let config = self.config.clone();
        self.inner.lock().await.update(config).await;
        Ok(())
    }
}
