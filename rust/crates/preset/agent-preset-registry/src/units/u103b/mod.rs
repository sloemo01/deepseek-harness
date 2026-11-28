//! Declarative agent preset definitions and retained activation revisions.

use dsh_cordis::{Context, Plugin, js_bridge::stringify_entry_yaml};
use dsh_prelude::{
    anyhow::{Result, anyhow, ensure},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    tokio::sync::watch,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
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
    async fn bind(&self, agent: &Context) -> Result<()>;
    async fn dispose(&self);
}

#[derive(Default)]
struct Usage {
    retired: bool,
    consumers: usize,
}

struct Revision {
    mount: Arc<dyn MountedPreset>,
    usage: Mutex<Usage>,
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

    fn release(&self) -> bool {
        let mut usage = self.usage.lock().unwrap();
        usage.consumers -= 1;
        usage.retired && usage.consumers == 0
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
        }
    }
}

struct Lease {
    revision: Arc<Revision>,
    released: AtomicBool,
}

impl Lease {
    fn new(revision: Arc<Revision>) -> Option<Arc<Self>> {
        if !revision.retain() {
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
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.can_collect() {
            let revision = self.revision.clone();
            dsh_prelude::tokio::spawn(async move {
                revision.mount.dispose().await;
            });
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

pub struct Registry {
    mounter: Arc<dyn PresetMounter>,
    entries: Mutex<BTreeMap<String, Arc<Entry>>>,
    deployment_default: String,
    selected_default: Mutex<Option<String>>,
}

impl Registry {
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
        }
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
            Ok(mount) => Activation::Ready(Arc::new(Revision {
                mount,
                usage: Mutex::default(),
            })),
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
    pub async fn bind(&self, requested: Option<&str>, agent: &Context) -> Result<String> {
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
            agent.effect(move || async move { held.close().await })?;
            lease.revision.mount.bind(agent).await
        }
        .await;
        if result.is_err() {
            lease.close().await;
        }
        result.map(|()| id)
    }
}

pub struct RegistryPlugin(pub Arc<Registry>);

#[async_trait]
impl Plugin for RegistryPlugin {
    fn name(&self) -> &'static str {
        SERVICE
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide(SERVICE, self.0.clone())?;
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
pub mod registry;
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
pub use registry::{
    AgentPreset, AgentPresetRegistry, AgentPresetRegistryConfig, MountedRevision, PresetGeneration,
    PresetMountDriver, RegistrationHandle, duplicate_definition_ids, selection_event_data,
    stringify_entry_yaml,
};
pub use types::{
    AgentPresetDocument, AgentPresetErrorCode, AgentPresetProjectionState, AgentPresetRemoteError,
    AgentPresetRoster, AgentPresetRow, PROJECTION_KEY, PROJECTION_STATE_VERSION, projection_apply,
    projection_init,
};
