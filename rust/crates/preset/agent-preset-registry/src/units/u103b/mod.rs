//! Declarative agent preset definitions and retained activation revisions.

use dsh_cordis::{Context, EVENT_PLANE_SERVICE_KEY, EventPlane, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow, ensure},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    tokio::sync::watch,
};
use std::{
    any::Any,
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub const SERVICE: &str = "agentPresets";

#[derive(Debug, Clone, Deserialize)]
pub struct Definition {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub order: Option<f64>,
    pub plugins: Value,
}

fn validate_rows(rows: &Value, at: &str) -> Result<()> {
    let rows = rows.as_array().ok_or_else(|| {
        if at.is_empty() {
            anyhow!("the composition must be a top-level list of plugin rows")
        } else {
            anyhow!("group {at} must hold a list of plugin rows")
        }
    })?;
    for (index, row) in rows.iter().enumerate() {
        let label = format!("{at} row {}", index + 1);
        let label = label.trim_start();
        ensure!(
            row.is_object(),
            "{label} is not a plugin row (expected a map with a \"name\")"
        );
        ensure!(
            row["name"].as_str().is_some_and(|name| !name.is_empty()),
            "{label} names no plugin (a \"name\" string is required)"
        );
        if row["group"] == true {
            validate_rows(&row["config"], label)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RosterRow {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub agent_preset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub content: String,
}

/// The owning agent runtime provides the scoped Loader mount and parent binding.
#[async_trait]
pub trait PresetMounter: Send + Sync {
    async fn mount(&self, ctx: &Context, definition: &Definition)
    -> Result<Arc<dyn MountedPreset>>;
}

#[async_trait]
pub trait MountedPreset: Send + Sync {
    async fn diagnostic(&self) -> Option<String>;
    fn bind(&self, agent: &Context) -> Result<()>;
    async fn dispose(&self);

    /// Type-erased service lookup inside this revision's scoped realm.
    /// Production loader mounts override this; simple test mounts may not
    /// publish inspectable services.
    fn service(&self, _key: &str) -> Option<Arc<dyn Any + Send + Sync>> {
        None
    }

    /// Process-global services accidentally published by the revision. The
    /// oracle refuses such revisions; a mount that cannot inspect its realm
    /// reports none rather than claiming isolation.
    fn leaked_services(&self) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Default)]
struct Usage {
    retired: bool,
    consumers: usize,
}

struct Revision {
    key: u64,
    preset_id: String,
    mount: Arc<dyn MountedPreset>,
    usage: Mutex<Usage>,
    owner: std::sync::Weak<AgentPresetRegistry>,
}

impl Revision {
    fn retain(&self) -> bool {
        let mut usage = self.usage.lock().unwrap();
        if usage.retired {
            return false;
        }
        usage.consumers += 1;
        true
    }

    /// Retain through exact parent inheritance. A retired revision remains a
    /// valid inheritance source while at least one inherited or direct binding
    /// still uses it; only a fully collectable revision is unavailable.
    fn retain_inherited(&self) -> bool {
        let mut usage = self.usage.lock().unwrap();
        if usage.retired && usage.consumers == 0 {
            return false;
        }
        usage.consumers += 1;
        true
    }

    fn release(&self) -> bool {
        let mut usage = self.usage.lock().unwrap();
        usage.consumers -= 1;
        usage.retired && usage.consumers == 0
    }

    fn remove_from_owner(&self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.revisions_by_key.lock().unwrap().remove(&self.key);
        }
    }

    async fn retire(&self) {
        let collect = {
            let mut usage = self.usage.lock().unwrap();
            let collect = !usage.retired && usage.consumers == 0;
            usage.retired = true;
            collect
        };
        if collect {
            self.mount.dispose().await;
            self.remove_from_owner();
        }
    }
}

struct Lease {
    revision: Arc<Revision>,
    released: AtomicBool,
}

impl Lease {
    fn new(revision: Arc<Revision>) -> Option<Arc<Self>> {
        Self::with_retention(revision, false)
    }

    fn inherited(revision: Arc<Revision>) -> Option<Arc<Self>> {
        Self::with_retention(revision, true)
    }

    fn with_retention(revision: Arc<Revision>, inherited: bool) -> Option<Arc<Self>> {
        let retained = if inherited {
            revision.retain_inherited()
        } else {
            revision.retain()
        };
        if !retained {
            return None;
        }
        Some(Arc::new(Self {
            revision,
            released: AtomicBool::new(false),
        }))
    }

    fn can_collect(&self) -> bool {
        !self.released.swap(true, Ordering::AcqRel) && self.revision.release()
    }

    async fn close(&self) {
        if self.can_collect() {
            self.revision.mount.dispose().await;
            self.revision.remove_from_owner();
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.can_collect() {
            let revision = self.revision.clone();
            let dispose = async move {
                revision.mount.dispose().await;
                revision.remove_from_owner();
            };
            if let Ok(handle) = dsh_prelude::tokio::runtime::Handle::try_current() {
                handle.spawn(dispose);
            } else {
                // Tests and embedders may drop the final lease outside Tokio.
                // Disposal is an effect, not a best-effort hint, so complete it
                // synchronously where no runtime exists to receive a spawn.
                dsh_prelude::futures::executor::block_on(dispose);
            }
        }
    }
}

#[derive(Clone)]
enum Activation {
    Ready(Arc<Revision>),
    Broken(String),
}

struct Entry {
    definition: Definition,
    activation: watch::Receiver<Option<Activation>>,
}

impl Entry {
    async fn activated(&self) -> Activation {
        let mut activation = self.activation.clone();
        let result = activation.wait_for(Option::is_some).await;
        match result {
            Ok(state) => state.clone().expect("ready preset"),
            Err(_) => Activation::Broken("preset activation was interrupted".into()),
        }
    }

    async fn diagnostic(&self) -> Option<String> {
        match self.activated().await {
            Activation::Ready(revision) => {
                let Some(lease) = Lease::new(revision) else {
                    return Some("preset was removed while loading".into());
                };
                let diagnostic = lease.revision.mount.diagnostic().await;
                lease.close().await;
                diagnostic
            }
            Activation::Broken(error) => Some(error),
        }
    }
}

struct ScopeBinding {
    _lease: Arc<Lease>,
}

/// Oracle configuration contract for the canonical registry. `default` is
/// required deployment composition; `selectedDefault` is volatile user state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPresetRegistryConfig {
    pub default: String,
    pub selected_default: Option<String>,
}

pub struct AgentPresetRegistry {
    mounter: Arc<dyn PresetMounter>,
    entries: Mutex<BTreeMap<String, Arc<Entry>>>,
    deployment_default: String,
    selected_default: Mutex<Option<String>>,
    next_generation: AtomicU64,
    /// semantic parent generation keyed by the bound scope's Cordis key.
    scope_parents: Mutex<HashMap<u64, u64>>,
    scope_bindings: Mutex<HashMap<u64, ScopeBinding>>,
    revisions_by_key: Mutex<HashMap<u64, Arc<Revision>>>,
    event_plane: Mutex<Option<Arc<EventPlane>>>,
    selection_locks: Mutex<HashMap<String, Arc<dsh_prelude::tokio::sync::Mutex<()>>>>,
}

impl AgentPresetRegistry {
    pub fn new(
        mounter: Arc<dyn PresetMounter>,
        deployment_default: String,
        selected: Option<String>,
    ) -> Self {
        Self {
            mounter,
            entries: Mutex::default(),
            deployment_default,
            selected_default: Mutex::new(selected),
            next_generation: AtomicU64::new(1),
            scope_parents: Mutex::new(HashMap::new()),
            scope_bindings: Mutex::new(HashMap::new()),
            revisions_by_key: Mutex::new(HashMap::new()),
            event_plane: Mutex::new(None),
            selection_locks: Mutex::new(HashMap::new()),
        }
    }

    pub fn from_config(mounter: Arc<dyn PresetMounter>, config: AgentPresetRegistryConfig) -> Self {
        Self::new(mounter, config.default, config.selected_default)
    }

    pub fn set_default(&self, selection: Option<String>) {
        *self.selected_default.lock().unwrap() = selection;
    }

    pub fn default_id(&self) -> String {
        self.selected_default
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| self.deployment_default.clone())
    }

    fn get(&self, id: &str) -> Result<Arc<Entry>> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Unknown agent preset: {id}"))
    }

    pub async fn register(self: &Arc<Self>, ctx: &Context, definition: Definition) -> Result<()> {
        let id = definition.id.clone();
        ensure!(!id.trim().is_empty(), "Preset id must not be empty");
        let (ready, activation) = watch::channel(None);
        let entry = Arc::new(Entry {
            definition,
            activation,
        });
        {
            let mut entries = self.entries.lock().unwrap();
            ensure!(!entries.contains_key(&id), "Duplicate agent preset: {id}");
            entries.insert(id.clone(), entry.clone());
        }
        let registry = self.clone();
        let effect_entry = entry.clone();
        let effect_id = id.clone();
        if let Err(error) = ctx.effect(move || async move {
            registry.remove(&effect_id, &effect_entry);
            if let Activation::Ready(revision) = effect_entry.activated().await {
                revision.retire().await;
            }
        }) {
            self.remove(&id, &entry);
            return Err(error.into());
        }
        let activation = match validate_rows(&entry.definition.plugins, "") {
            Ok(()) => self.mounter.mount(ctx, &entry.definition).await,
            Err(error) => Err(error),
        };
        ready.send_replace(Some(match activation {
            Ok(mount) => {
                let leaked = mount.leaked_services();
                if leaked.is_empty() {
                    let key = self.next_generation.fetch_add(1, Ordering::Relaxed);
                    let revision = Arc::new(Revision {
                        key,
                        preset_id: id.clone(),
                        mount,
                        usage: Mutex::default(),
                        owner: Arc::downgrade(self),
                    });
                    self.revisions_by_key
                        .lock()
                        .unwrap()
                        .insert(key, revision.clone());
                    Activation::Ready(revision)
                } else {
                    Activation::Broken(format!(
                        "Preset services require isolate realms: {}",
                        leaked.join(", ")
                    ))
                }
            }
            Err(error) => {
                dsh_prelude::tracing::warn!(preset = %id, %error, "agent preset activation failed");
                Activation::Broken(error.to_string())
            }
        }));
        Ok(())
    }

    fn remove(&self, id: &str, entry: &Arc<Entry>) {
        let mut entries = self.entries.lock().unwrap();
        if entries
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(entry, current))
        {
            entries.remove(id);
        }
    }

    pub fn document(&self, id: &str) -> Result<Document> {
        let entry = self.get(id)?;
        let Definition {
            id,
            name,
            description,
            plugins,
            ..
        } = &entry.definition;
        Ok(Document {
            agent_preset: id.clone(),
            name: name.clone(),
            description: description.clone(),
            content: stringify_entry_yaml(plugins),
        })
    }

    pub async fn roster(&self) -> Vec<RosterRow> {
        let default_id = self.default_id();
        let entries: Vec<_> = self.entries.lock().unwrap().values().cloned().collect();
        let mut rows = dsh_prelude::futures::future::join_all(entries.iter().map(|entry| async {
            let Definition {
                id,
                name,
                description,
                order,
                ..
            } = &entry.definition;
            RosterRow {
                id: id.clone(),
                name: name.clone(),
                description: description.clone(),
                order: *order,
                broken: entry.diagnostic().await,
                is_default: id == &default_id,
            }
        }))
        .await;
        rows.sort_by(|a, b| {
            a.order
                .unwrap_or(f64::INFINITY)
                .total_cmp(&b.order.unwrap_or(f64::INFINITY))
                .then_with(|| a.id.cmp(&b.id))
        });
        rows
    }

    /// Bind the requested revision to an agent context for its full lifetime.
    pub async fn bind(
        self: &Arc<Self>,
        requested: Option<&str>,
        agent: &Context,
    ) -> Result<String> {
        let id = requested
            .map(str::to_owned)
            .unwrap_or_else(|| self.default_id());
        let entry = self.get(&id)?;
        let revision = match entry.activated().await {
            Activation::Ready(revision) => revision,
            Activation::Broken(error) => {
                return Err(anyhow!("Agent preset {id} is unavailable: {error}"));
            }
        };
        let lease = Lease::new(revision).ok_or_else(|| anyhow!("Agent preset {id} was removed"))?;
        let held = lease.clone();
        let result = async {
            if let Some(error) = lease.revision.mount.diagnostic().await {
                return Err(anyhow!("Agent preset {id} is unavailable: {error}"));
            }
            let _ = held; // the permanent binding ledger owns this lease
            lease.revision.mount.bind(agent)?;
            self.install_scope_binding(agent, lease.clone())?;
            Ok(())
        }
        .await;
        if result.is_err() {
            lease.close().await;
        }
        result.map(|()| id)
    }

    /// Install or replace the permanent exact-revision binding of one scope.
    /// Rebinding drops the old lease immediately; scope disposal drops only
    /// the binding current at that time.
    fn install_scope_binding(self: &Arc<Self>, scope: &Context, lease: Arc<Lease>) -> Result<()> {
        let scope_key = scope.scope_key();
        let generation_key = lease.revision.key;
        let had_binding = self.scope_bindings.lock().unwrap().contains_key(&scope_key);
        if !had_binding {
            let owner = Arc::downgrade(self);
            scope.effect(move || async move {
                let Some(registry) = owner.upgrade() else {
                    return;
                };
                let binding = registry.scope_bindings.lock().unwrap().remove(&scope_key);
                registry.scope_parents.lock().unwrap().remove(&scope_key);
                if let Some(binding) = binding {
                    // Scope teardown is async: awaiting the lease here makes
                    // revision disposal part of the owning effect rather than
                    // detached best-effort work.
                    binding._lease.close().await;
                }
            })?;
        }
        let replaced = self
            .scope_bindings
            .lock()
            .unwrap()
            .insert(scope_key, ScopeBinding { _lease: lease });
        self.scope_parents
            .lock()
            .unwrap()
            .insert(scope_key, generation_key);
        // Dropping the replaced lease releases its user count. If it was the
        // final consumer of a retired generation, Lease::drop spawns bounded
        // disposal work rather than copying or blocking the rebind path.
        drop(replaced);
        Ok(())
    }

    /// Exact generation key currently inherited by a scope.
    pub fn generation_key_of(&self, scope: &Context) -> Option<u64> {
        self.scope_parents
            .lock()
            .unwrap()
            .get(&scope.scope_key())
            .copied()
    }

    /// Preset identity currently inherited by a scope, including retired
    /// revisions retained for that scope.
    pub fn composed_preset(&self, scope: &Context) -> Option<String> {
        let key = self.generation_key_of(scope)?;
        self.revisions_by_key
            .lock()
            .unwrap()
            .get(&key)
            .map(|revision| revision.preset_id.clone())
    }

    fn revision_by_key(&self, key: u64) -> Result<Arc<Revision>> {
        self.revisions_by_key
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(|| anyhow!("The inherited agent-preset revision is unavailable"))
    }

    fn join_revision(self: &Arc<Self>, child: &Context, revision: Arc<Revision>) -> Result<()> {
        let lease = Lease::inherited(revision)
            .ok_or_else(|| anyhow!("The inherited agent-preset revision is unavailable"))?;
        let held = lease.clone();
        let result = (|| {
            let _ = held;
            lease.revision.mount.bind(child)?;
            self.install_scope_binding(child, lease.clone())?;
            Ok(())
        })();
        if result.is_err() {
            drop(lease);
        }
        result
    }

    /// Inherit the exact revision of a parent scope. Returns `None` when the
    /// parent itself is uncomposed, matching the oracle's quiet fallback.
    pub fn compose_from(
        self: &Arc<Self>,
        child: &Context,
        parent: &Context,
    ) -> Result<Option<String>> {
        if child.scope_key() == parent.scope_key() {
            return Err(anyhow!("A scope cannot inherit its own agent preset"));
        }
        if self
            .scope_parents
            .lock()
            .unwrap()
            .contains_key(&child.scope_key())
        {
            return Err(anyhow!("This scope has already joined an agent preset"));
        }
        let Some(key) = self.generation_key_of(parent) else {
            return Ok(None);
        };
        let revision = self.revision_by_key(key)?;
        let preset = revision.preset_id.clone();
        self.join_revision(child, revision)?;
        Ok(Some(preset))
    }

    /// Async production form of exact-revision inheritance.
    pub async fn compose_from_async(
        self: &Arc<Self>,
        child: &Context,
        parent: &Context,
    ) -> Result<Option<String>> {
        if child.scope_key() == parent.scope_key() {
            return Err(anyhow!("A scope cannot inherit its own agent preset"));
        }
        if self
            .scope_parents
            .lock()
            .unwrap()
            .contains_key(&child.scope_key())
        {
            return Err(anyhow!("This scope has already joined an agent preset"));
        }
        let Some(key) = self.generation_key_of(parent) else {
            return Ok(None);
        };
        let revision = self.revision_by_key(key)?;
        let preset = revision.preset_id.clone();
        self.join_revision(child, revision)?;
        Ok(Some(preset))
    }

    /// Replace the exact mounted revision for an already composed scope.
    pub async fn recompose(self: &Arc<Self>, scope: &Context, requested: &str) -> Result<String> {
        let id = self.bind(Some(requested), scope).await?;
        if let Some(plane) = self.event_plane.lock().unwrap().clone() {
            let event = plane.event::<ToolsChangeNotice>("tools/change");
            if let Err(error) = event.emit(&ToolsChangeNotice) {
                dsh_prelude::tracing::warn!(%error, "tools/change listener failed during preset recomposition");
            }
        }
        Ok(id)
    }

    /// Type-erased exact service lookup in the revision inherited by `scope`.
    pub fn service_for(
        &self,
        scope: &Context,
        key: &str,
    ) -> Result<Option<Arc<dyn Any + Send + Sync>>> {
        let Some(generation) = self.generation_key_of(scope) else {
            return Ok(None);
        };
        let revision = self.revision_by_key(generation)?;
        Ok(revision.mount.service(key))
    }

    /// Temporarily retain the resolved active revision for a cold read. The
    /// returned lease releases and collects it even when its declaration was
    /// removed while the read was in flight.
    pub async fn acquire_scope(&self, requested: Option<&str>) -> Result<PresetScopeLease> {
        let id = requested
            .map(str::to_owned)
            .unwrap_or_else(|| self.default_id());
        let entry = self.get(&id)?;
        let revision = match entry.activated().await {
            Activation::Ready(revision) => revision,
            Activation::Broken(error) => {
                return Err(anyhow!("Agent preset {id} is unavailable: {error}"));
            }
        };
        let lease = Lease::new(revision).ok_or_else(|| anyhow!("Agent preset {id} was removed"))?;
        Ok(PresetScopeLease { id, lease })
    }

    /// Remote `agentPresets/list` projection payload.
    pub async fn remote_export_list(&self) -> crate::units::u103b::types::AgentPresetRoster {
        use crate::units::u103b::types::{AgentPresetRoster, AgentPresetRow};
        AgentPresetRoster {
            presets: self
                .roster()
                .await
                .into_iter()
                .map(|row| AgentPresetRow {
                    id: row.id,
                    is_default: row.is_default,
                    name: row.name,
                    description: row.description,
                    broken: row.broken,
                })
                .collect(),
        }
    }

    pub fn available_ids(&self) -> Vec<String> {
        self.entries.lock().unwrap().keys().cloned().collect()
    }

    /// Remote `agentPresets/read` payload with the exact structured failure.
    pub fn remote_read_result(
        &self,
        id: &str,
    ) -> std::result::Result<
        crate::units::u103b::types::AgentPresetDocument,
        crate::units::u103b::types::AgentPresetRemoteError,
    > {
        use crate::units::u103b::types::{AgentPresetDocument, AgentPresetRemoteError};
        if !self.entries.lock().unwrap().contains_key(id) {
            return Err(AgentPresetRemoteError::not_found(id, &self.available_ids()));
        }
        let document = self
            .document(id)
            .map_err(|error| AgentPresetRemoteError::invalid(id, &error.to_string()))?;
        Ok(AgentPresetDocument {
            agent_preset: document.agent_preset,
            content: document.content,
            name: document.name,
            description: document.description,
        })
    }

    /// Remote `agentPresets/read` payload.
    pub fn remote_read(&self, id: &str) -> Result<crate::units::u103b::types::AgentPresetDocument> {
        self.remote_read_result(id)
            .map_err(|error| anyhow!(error.message))
    }

    /// Resolve the effective id and report declaration health, as the remote
    /// resolution path does before session creation.
    pub async fn resolve(&self, requested: Option<&str>) -> Result<RosterRow> {
        let id = requested
            .map(str::to_owned)
            .unwrap_or_else(|| self.default_id());
        let entry = self.get(&id)?;
        let definition = entry.definition.clone();
        Ok(RosterRow {
            id: definition.id,
            name: definition.name,
            description: definition.description,
            order: definition.order,
            broken: entry.diagnostic().await,
            is_default: id == self.default_id(),
        })
    }

    /// Serialized blank-session selection with exact generation comparison,
    /// durable append, and tool-schema invalidation on recomposition.
    pub async fn select(
        self: &Arc<Self>,
        agent: &dyn AgentPresetAgent,
        requested: &str,
    ) -> std::result::Result<String, crate::units::u103b::types::AgentPresetRemoteError> {
        let session_id = agent.session_id();
        let scope_key = agent.context().scope_key();
        self.select_external(
            &session_id,
            scope_key,
            agent.open_turn_start_seq(),
            agent.last_turn(),
            agent.recorded_agent_preset(),
            requested,
            |kind, data| async move { agent.append_event(kind, data).await },
        )
        .await
    }

    /// Create the lifetime owner for a non-Cordis agent execution scope.
    /// Dropping or closing it removes whichever exact revision is current at
    /// that time, matching the oracle's context disposal effect.
    pub fn external_scope(self: &Arc<Self>, scope_key: u64) -> ExternalPresetScope {
        ExternalPresetScope {
            registry: Arc::downgrade(self),
            scope_key,
            closed: AtomicBool::new(false),
        }
    }

    fn install_external_binding(&self, scope_key: u64, lease: Arc<Lease>) {
        let generation_key = lease.revision.key;
        let replaced = self
            .scope_bindings
            .lock()
            .unwrap()
            .insert(scope_key, ScopeBinding { _lease: lease });
        self.scope_parents
            .lock()
            .unwrap()
            .insert(scope_key, generation_key);
        drop(replaced);
    }

    /// Bind a revision to a process execution scope that is not represented by
    /// a Cordis `Context`. The caller must retain the matching
    /// [`ExternalPresetScope`] for the agent lifetime.
    pub async fn bind_external(
        self: &Arc<Self>,
        requested: Option<&str>,
        scope_key: u64,
    ) -> Result<String> {
        let id = requested
            .map(str::to_owned)
            .unwrap_or_else(|| self.default_id());
        let entry = self.get(&id)?;
        let revision = match entry.activated().await {
            Activation::Ready(revision) => revision,
            Activation::Broken(error) => {
                return Err(anyhow!("Agent preset {id} is unavailable: {error}"));
            }
        };
        let lease = Lease::new(revision).ok_or_else(|| anyhow!("Agent preset {id} was removed"))?;
        if let Some(error) = lease.revision.mount.diagnostic().await {
            lease.close().await;
            return Err(anyhow!("Agent preset {id} is unavailable: {error}"));
        }
        self.install_external_binding(scope_key, lease);
        Ok(id)
    }

    /// Recompose an external execution scope and publish the tool-schema
    /// invalidation notification after the binding succeeds.
    pub async fn recompose_external(
        self: &Arc<Self>,
        scope_key: u64,
        requested: &str,
    ) -> Result<String> {
        let id = self.bind_external(Some(requested), scope_key).await?;
        if let Some(plane) = self.event_plane.lock().unwrap().clone() {
            let event = plane.event::<ToolsChangeNotice>("tools/change");
            if let Err(error) = event.emit(&ToolsChangeNotice) {
                dsh_prelude::tracing::warn!(%error, "tools/change listener failed during preset recomposition");
            }
        }
        Ok(id)
    }

    /// Exact generation key of an external execution scope.
    pub fn generation_key_for_scope(&self, scope_key: u64) -> Option<u64> {
        self.scope_parents.lock().unwrap().get(&scope_key).copied()
    }

    /// Preset identity of an external execution scope.
    pub fn composed_preset_for_scope(&self, scope_key: u64) -> Option<String> {
        let key = self.generation_key_for_scope(scope_key)?;
        self.revisions_by_key
            .lock()
            .unwrap()
            .get(&key)
            .map(|revision| revision.preset_id.clone())
    }

    /// Type-erased exact service lookup for an external execution scope.
    pub fn service_for_scope(
        &self,
        scope_key: u64,
        key: &str,
    ) -> Result<Option<Arc<dyn Any + Send + Sync>>> {
        let Some(generation) = self.generation_key_for_scope(scope_key) else {
            return Ok(None);
        };
        let revision = self.revision_by_key(generation)?;
        Ok(revision.mount.service(key))
    }

    /// Inherit the exact parent revision into an external child scope. The
    /// returned id is present only when the parent is composed.
    pub fn compose_from_external(
        self: &Arc<Self>,
        child_scope_key: u64,
        parent_scope_key: u64,
    ) -> Result<Option<String>> {
        if child_scope_key == parent_scope_key {
            return Err(anyhow!("A scope cannot inherit its own agent preset"));
        }
        if self
            .scope_parents
            .lock()
            .unwrap()
            .contains_key(&child_scope_key)
        {
            return Err(anyhow!("This scope has already joined an agent preset"));
        }
        let Some(key) = self.generation_key_for_scope(parent_scope_key) else {
            return Ok(None);
        };
        let revision = self.revision_by_key(key)?;
        let lease = Lease::inherited(revision.clone())
            .ok_or_else(|| anyhow!("The inherited agent-preset revision is unavailable"))?;
        let preset = revision.preset_id.clone();
        self.install_external_binding(child_scope_key, lease);
        Ok(Some(preset))
    }

    async fn release_external_scope(&self, scope_key: u64) {
        let binding = self.scope_bindings.lock().unwrap().remove(&scope_key);
        self.scope_parents.lock().unwrap().remove(&scope_key);
        if let Some(binding) = binding {
            binding._lease.close().await;
        }
    }

    /// Serialized blank-session selection for an external execution scope.
    /// `append` commits the durable session event and is invoked only after
    /// recomposition succeeds.
    pub async fn select_external<Fut>(
        self: &Arc<Self>,
        session_id: &str,
        scope_key: u64,
        open_turn_start_seq: Option<u64>,
        last_turn: u64,
        recorded_agent_preset: Option<String>,
        requested: &str,
        append: impl FnOnce(&'static str, Value) -> Fut,
    ) -> std::result::Result<String, crate::units::u103b::types::AgentPresetRemoteError>
    where
        Fut: std::future::Future<Output = Result<()>>,
    {
        use crate::units::u103b::types::AgentPresetRemoteError;
        let lock = self
            .selection_locks
            .lock()
            .unwrap()
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(dsh_prelude::tokio::sync::Mutex::new(())))
            .clone();
        let _selection = lock.lock().await;
        let _lock_cleanup = SelectionLockCleanup {
            registry: Arc::downgrade(self),
            session_id: session_id.to_owned(),
            lock: lock.clone(),
        };
        if open_turn_start_seq.is_some() || last_turn > 0 {
            return Err(AgentPresetRemoteError::locked(session_id, requested));
        }
        let current_key = self.generation_key_for_scope(scope_key);
        let current = current_key.and_then(|key| {
            self.revisions_by_key
                .lock()
                .unwrap()
                .get(&key)
                .map(|revision| (revision.preset_id.clone(), revision.key))
        });
        let target_is_current = current.as_ref().is_some_and(|(id, _)| id == requested)
            && recorded_agent_preset.as_deref() == Some(requested);
        let target_key = match self.acquire_scope(Some(requested)).await {
            Ok(lease) => {
                let key = lease.lease.revision.key;
                lease.close().await;
                key
            }
            Err(error) => {
                let available = self
                    .entries
                    .lock()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>();
                if self.entries.lock().unwrap().contains_key(requested) {
                    return Err(AgentPresetRemoteError::invalid(
                        requested,
                        &error.to_string(),
                    ));
                }
                return Err(AgentPresetRemoteError::not_found(requested, &available));
            }
        };
        if target_is_current && current.is_some_and(|(_, key)| key == target_key) {
            return Ok(requested.to_owned());
        }
        self.recompose_external(scope_key, requested)
            .await
            .map_err(|error| AgentPresetRemoteError::invalid(requested, &error.to_string()))?;
        append(SELECTED_EVENT, json!({"agentPreset":requested}))
            .await
            .map_err(|error| AgentPresetRemoteError::invalid(requested, &error.to_string()))?;
        Ok(requested.to_owned())
    }

    pub fn attach_event_plane(&self, plane: Arc<EventPlane>) {
        *self.event_plane.lock().unwrap() = Some(plane);
    }
}

/// RAII owner of one external execution scope's preset participation. Keep
/// this value for exactly the agent/scope lifetime. Closing or dropping it is
/// the non-Cordis equivalent of the oracle's scoped context effect.
pub struct ExternalPresetScope {
    registry: std::sync::Weak<AgentPresetRegistry>,
    scope_key: u64,
    closed: AtomicBool,
}

impl ExternalPresetScope {
    pub fn scope_key(&self) -> u64 {
        self.scope_key
    }

    pub async fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(registry) = self.registry.upgrade() {
            registry.release_external_scope(self.scope_key).await;
        }
    }
}

impl Drop for ExternalPresetScope {
    fn drop(&mut self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let scope_key = self.scope_key;
        if let Ok(handle) = dsh_prelude::tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                registry.release_external_scope(scope_key).await;
            });
        } else {
            std::thread::spawn(move || {
                dsh_prelude::futures::executor::block_on(
                    registry.release_external_scope(scope_key),
                );
            });
        }
    }
}

struct SelectionLockCleanup {
    registry: std::sync::Weak<AgentPresetRegistry>,
    session_id: String,
    lock: Arc<dsh_prelude::tokio::sync::Mutex<()>>,
}

impl Drop for SelectionLockCleanup {
    fn drop(&mut self) {
        // While the lock is uncontended its only owners are the ledger, the
        // selection in progress, and this guard. Removing that idle entry keeps
        // the lock ledger bounded in live blank sessions; a contended entry is
        // retained because replacing it would split the serialization chain.
        if Arc::strong_count(&self.lock) != 3 {
            return;
        }
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let mut locks = registry.selection_locks.lock().unwrap();
        if locks
            .get(&self.session_id)
            .is_some_and(|current| Arc::ptr_eq(current, &self.lock))
        {
            locks.remove(&self.session_id);
        }
    }
}

/// Session facts needed by blank-session selection through an external
/// execution scope. This is the production remote boundary: unlike
/// [`AgentPresetAgent`], it does not require the core Agent to own a Cordis
/// `Context` object.
#[async_trait]
pub trait AgentPresetSelectionAgent: Send + Sync {
    fn session_id(&self) -> String;
    fn scope_key(&self) -> u64;
    fn open_turn_start_seq(&self) -> Option<u64>;
    fn last_turn(&self) -> u64;
    fn recorded_agent_preset(&self) -> Option<String>;
    async fn append_event(&self, kind: &str, data: Value) -> Result<()>;
}

/// Agent facts needed by blank-session preset selection. Production session
/// agents implement this narrow port; keeping it here avoids a dependency
/// cycle with the session-controller crate.
#[async_trait]
pub trait AgentPresetAgent: Send + Sync {
    fn session_id(&self) -> String;
    fn context(&self) -> Context;
    fn open_turn_start_seq(&self) -> Option<u64>;
    fn last_turn(&self) -> u64;
    fn recorded_agent_preset(&self) -> Option<String>;
    async fn append_event(&self, kind: &str, data: Value) -> Result<()>;
}

/// Recomposition notification payload. Rust's event plane is typed and no
/// shared tools payload type exists yet; this zero-sized domain payload keeps
/// the emission deterministic without retaining tool schema copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolsChangeNotice;

/// Retained preset-generation read lease. Holding it pins the revision's
/// loader activation; dropping it releases asynchronously if it is the final
/// consumer of a retired generation.
pub struct PresetScopeLease {
    id: String,
    lease: Arc<Lease>,
}

impl PresetScopeLease {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn generation_key(&self) -> u64 {
        self.lease.revision.key
    }

    pub async fn close(self) {
        self.lease.close().await;
    }
}

/// Canonical typed input for `session/event` on the Rust Cordis event plane.
/// The TypeScript event carries the Session object plus envelope. Rust already
/// has identity-keyed session facades rather than a single Session object type,
/// so the cross-plugin contract carries the session id and committed envelope
/// data required by forwarders.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventNotice {
    pub session_id: String,
    pub event_type: String,
    pub data: Value,
}

/// Forwarded preset-selection notification (`agent-preset/selected`).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentPresetSelectedNotice {
    pub session_id: String,
    pub agent_preset: String,
}

pub struct RegistryPlugin(pub Arc<AgentPresetRegistry>);

#[async_trait]
impl Plugin for RegistryPlugin {
    fn name(&self) -> &'static str {
        SERVICE
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide(SERVICE, self.0.clone())?;

        // Durable projection registration is an activation effect. Keeping the
        // handle inside the effect preserves the oracle's unregister-without-
        // invalidating-reader semantics while removing live participation.
        if let Some(projections) = ctx
            .get::<dsh_session_session_projection::units::u038a::ProjectionRegistry>(
            "sessionProjections",
        ) {
            let mut handle = projections
                .register(Arc::new(crate::units::u103b::types::AgentPresetProjection))?;
            ctx.effect(move || async move {
                handle.dispose();
            })?;
        }

        // The registry's own generated Settings page is hidden, while its
        // volatile selectedDefault field remains editable through the active
        // profile document.
        if let Some(settings) = ctx.get::<dsh_settings_settings::units::u041a::SettingsForms>(
            dsh_settings_settings::units::u041a::SETTINGS_SERVICE_KEY,
        ) {
            let disposer = settings.configure(
                dsh_settings_settings::units::u041a::SettingsPresentation::auto(false),
                dsh_settings_settings::units::u041a::PresentationOwner::new(
                    "agent-preset-registry",
                ),
            )?;
            ctx.effect(move || async move {
                disposer.dispose();
            })?;
        }

        if let Some(plane) = ctx.get::<EventPlane>(EVENT_PLANE_SERVICE_KEY) {
            self.0.attach_event_plane(plane.clone());
            let selected = plane.event::<AgentPresetSelectedNotice>("agent-preset/selected");
            let forward = plane.event::<SessionEventNotice>("session/event");
            forward.on(ctx, false, move |notice: &SessionEventNotice| {
                if notice.event_type != SELECTED_EVENT {
                    return Ok(());
                }
                let Some(agent_preset) = notice
                    .data
                    .get("agentPreset")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    return Ok(());
                };
                selected.emit(&AgentPresetSelectedNotice {
                    session_id: notice.session_id.clone(),
                    agent_preset,
                })
            })?;
        }
        Ok(())
    }
}

pub const SELECTED_EVENT: &str = "agent-preset/selected";

pub fn selection_event(preset: &str) -> Value {
    json!({ "type": SELECTED_EVENT, "data": { "agentPreset": preset } })
}

pub fn apply_selection(state: &mut Option<String>, event: &Value) {
    if event["type"] == SELECTED_EVENT
        && let Some(preset) = event["data"]["agentPreset"].as_str()
    {
        *state = Some(preset.to_owned());
    }
}

pub mod composition;
pub mod definition;
pub mod display;
pub mod remote;
pub mod types;

pub use composition::{
    ActiveCompositionModule, AgentPresetComposition, AgentPresetCompositionRow,
    AgentPresetInspection, CompositionRowEnablement, DefinitionComposition, FiberState,
    MountedEntry, RowAudit, active_composition_modules, definition_composition,
    inactive_definition_composition, mount_detail, mounted_composition_rows,
};
pub use definition::{PresetDefinition, entry_list_problem, validate_definition};
pub use display::{
    BuiltInPresetCopyKey, PresetDisplaySource, PresetDisplayText, is_built_in_preset,
    preset_display_text,
};
/// Compatibility alias for the single canonical state machine. The legacy
/// second implementation was removed; this alias does not introduce another
/// state owner or retention ledger.
pub type Registry = AgentPresetRegistry;

pub use dsh_cordis::js_bridge::stringify_entry_yaml;

/// Event payload appended when a blank session selects a preset.
pub fn selection_event_data(agent_preset: &str) -> Value {
    json!({"agentPreset": agent_preset})
}

pub use remote::{
    AgentPresetAgentLookup, AgentPresetAgentResolver, register_remote_methods,
    registered_remote_methods,
};
pub use types::{
    AgentPresetDocument, AgentPresetErrorCode, AgentPresetProjection, AgentPresetProjectionState,
    AgentPresetRemoteError, AgentPresetRoster, AgentPresetRow, PROJECTION_KEY,
    PROJECTION_STATE_VERSION, projection_apply, projection_init,
};

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::Runtime;
    use dsh_prelude::serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    struct CaptureContexts(Arc<Mutex<Vec<Context>>>);

    #[async_trait]
    impl Plugin for CaptureContexts {
        fn name(&self) -> &'static str {
            "capture-context"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            self.0.lock().unwrap().push(ctx.clone());
            Ok(())
        }
    }

    struct TestMounter {
        service: Arc<dyn Any + Send + Sync>,
        mounted: AtomicUsize,
        disposed: Arc<AtomicUsize>,
    }

    struct TestMount {
        service: Arc<dyn Any + Send + Sync>,
        disposed: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl PresetMounter for TestMounter {
        async fn mount(
            &self,
            _ctx: &Context,
            _definition: &Definition,
        ) -> Result<Arc<dyn MountedPreset>> {
            self.mounted.fetch_add(1, AtomicOrdering::Relaxed);
            Ok(Arc::new(TestMount {
                service: self.service.clone(),
                disposed: self.disposed.clone(),
            }))
        }
    }

    #[async_trait]
    impl MountedPreset for TestMount {
        async fn diagnostic(&self) -> Option<String> {
            None
        }

        fn bind(&self, _agent: &Context) -> Result<()> {
            Ok(())
        }

        async fn dispose(&self) {
            self.disposed.fetch_add(1, AtomicOrdering::Relaxed);
        }

        fn service(&self, key: &str) -> Option<Arc<dyn Any + Send + Sync>> {
            (key == "test/service").then(|| self.service.clone())
        }
    }

    struct TestAgent {
        session_id: String,
        context: Context,
        open_turn_start_seq: Option<u64>,
        last_turn: u64,
        recorded: Mutex<Option<String>>,
        appended: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl AgentPresetAgent for TestAgent {
        fn session_id(&self) -> String {
            self.session_id.clone()
        }

        fn context(&self) -> Context {
            self.context.clone()
        }

        fn open_turn_start_seq(&self) -> Option<u64> {
            self.open_turn_start_seq
        }

        fn last_turn(&self) -> u64 {
            self.last_turn
        }

        fn recorded_agent_preset(&self) -> Option<String> {
            self.recorded.lock().unwrap().clone()
        }

        async fn append_event(&self, kind: &str, data: Value) -> Result<()> {
            self.appended
                .lock()
                .unwrap()
                .push(json!({"type":kind,"data":data}));
            *self.recorded.lock().unwrap() = data
                .get("agentPreset")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Ok(())
        }
    }

    fn definition(id: &str, order: Option<f64>) -> Definition {
        Definition {
            id: id.into(),
            name: None,
            description: None,
            order,
            plugins: json!([{"name":"tool"}]),
        }
    }

    async fn runtime_contexts() -> (Runtime, Arc<Mutex<Vec<Context>>>) {
        let mut runtime = Runtime::new();
        let contexts = Arc::new(Mutex::new(Vec::new()));
        runtime
            .mount(&CaptureContexts(contexts.clone()))
            .await
            .unwrap();
        runtime
            .mount(&CaptureContexts(contexts.clone()))
            .await
            .unwrap();
        (runtime, contexts)
    }

    async fn registry() -> (
        Arc<AgentPresetRegistry>,
        Arc<Mutex<Vec<Context>>>,
        Runtime,
        Arc<AtomicUsize>,
    ) {
        let (runtime, contexts) = runtime_contexts().await;
        let host = contexts.lock().unwrap()[0].clone();
        let disposed = Arc::new(AtomicUsize::new(0));
        let registry = Arc::new(AgentPresetRegistry::new(
            Arc::new(TestMounter {
                service: Arc::new(String::from("service")),
                mounted: AtomicUsize::new(0),
                disposed: disposed.clone(),
            }),
            "standard".into(),
            None,
        ));
        registry
            .register(&host, definition("z", None))
            .await
            .unwrap();
        registry
            .register(&host, definition("standard", Some(1.0)))
            .await
            .unwrap();
        registry
            .register(&host, definition("a", Some(1.0)))
            .await
            .unwrap();
        (registry, contexts, runtime, disposed)
    }

    #[dsh_prelude::tokio::test]
    async fn roster_sorting_and_duplicate_rejection_match_the_oracle() {
        let (registry, _contexts, runtime, _disposed) = registry().await;
        let ids = registry
            .roster()
            .await
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "standard", "z"]);
        let host = _contexts.lock().unwrap()[0].clone();
        let error = registry
            .register(&host, definition("a", None))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("Duplicate agent preset: a"));
        runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn child_inherits_the_exact_parent_generation_and_services() {
        let (registry, contexts, runtime, disposed) = registry().await;
        let parent = contexts.lock().unwrap()[0].clone();
        let child = contexts.lock().unwrap()[1].clone();
        registry.bind(Some("standard"), &parent).await.unwrap();
        assert_eq!(
            registry.compose_from(&child, &parent).unwrap(),
            Some("standard".to_owned())
        );
        assert_eq!(
            registry.generation_key_of(&parent),
            registry.generation_key_of(&child)
        );
        let service = registry
            .service_for(&child, "test/service")
            .unwrap()
            .expect("inherited service");
        assert_eq!(service.downcast::<String>().unwrap().as_str(), "service");
        registry.recompose(&parent, "a").await.unwrap();
        assert_eq!(registry.composed_preset(&child), Some("standard".into()));
        assert!(
            registry
                .service_for(&child, "test/service")
                .unwrap()
                .is_some()
        );
        runtime.shutdown().await;
        assert!(disposed.load(AtomicOrdering::Relaxed) >= 1);
    }

    #[dsh_prelude::tokio::test]
    async fn blank_session_selection_recomposes_appends_and_fences_started_sessions() {
        let (registry, contexts, runtime, _disposed) = registry().await;
        let child = contexts.lock().unwrap()[1].clone();
        registry.bind(Some("standard"), &child).await.unwrap();
        let agent = TestAgent {
            session_id: "session-1".into(),
            context: child.clone(),
            open_turn_start_seq: None,
            last_turn: 0,
            recorded: Mutex::new(Some("standard".into())),
            appended: Mutex::new(Vec::new()),
        };
        assert_eq!(
            registry.select(&agent, "standard").await.unwrap(),
            "standard"
        );
        assert!(agent.appended.lock().unwrap().is_empty());
        assert_eq!(registry.select(&agent, "a").await.unwrap(), "a");
        assert_eq!(agent.appended.lock().unwrap().len(), 1);
        assert_eq!(registry.composed_preset(&child), Some("a".into()));
        let locked = TestAgent {
            session_id: "session-2".into(),
            context: child,
            open_turn_start_seq: Some(1),
            last_turn: 1,
            recorded: Mutex::new(None),
            appended: Mutex::new(Vec::new()),
        };
        let error = registry.select(&locked, "standard").await.unwrap_err();
        assert_eq!(error.code.as_str(), "agent-preset/locked");
        runtime.shutdown().await;
    }
}
