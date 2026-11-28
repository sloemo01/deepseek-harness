//! Command registration, normalized default bindings, and synchronous dispatch.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_ui_prelude::serde::{Deserialize, Serialize};

use super::binding::{
    PhysicalModifier, ShortcutCommandId, ShortcutPlatform, ShortcutRuntime, binding_key,
    is_web_binding_allowed, normalize_binding, present_binding,
};
use super::configuration::{
    ShortcutDefinition, binding_issue, effective_shortcuts, overlapping_bindings,
    resolve_shortcut_default,
};
use super::persistence::{ShortcutConfigSnapshot, ShortcutConfigStatus, initial_shortcut_config};
use super::types::{
    ShortcutCatalogEntry, ShortcutCommand, ShortcutContext, ShortcutDispatch,
    ShortcutFixedCatalogEntry, ShortcutFixedCommand, ShortcutGesture, ShortcutResolution,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RegistryState {
    catalog: Vec<ShortcutCatalogEntry>,
    config: ShortcutConfigSnapshot,
}

/// Application command registry; adapters own event listeners, feature plugins own actions.
pub struct ShortcutRegistry {
    pub runtime: ShortcutRuntime,
    pub platform: ShortcutPlatform,
    commands: Arc<Mutex<HashMap<ShortcutCommandId, ShortcutCommand>>>,
    fixed_commands: Arc<Mutex<HashMap<ShortcutCommandId, ShortcutFixedCommand>>>,
    conflicts: Mutex<HashMap<String, ShortcutCommand>>,
    bindings: Mutex<HashMap<String, ShortcutCommand>>,
    state: Arc<SnapshotStore<RegistryState>>,
    /// Fixed local operations whose owning plugins are mounted.
    pub fixed_catalog: Arc<SnapshotStore<Vec<ShortcutFixedCatalogEntry>>>,
}

impl ShortcutRegistry {
    pub fn new(
        runtime: ShortcutRuntime,
        platform: ShortcutPlatform,
        config: Option<ShortcutConfigSnapshot>,
    ) -> Self {
        let config = config.unwrap_or_else(|| {
            let mut config = initial_shortcut_config();
            config.status = ShortcutConfigStatus::Ready;
            config
        });
        Self {
            runtime,
            platform,
            commands: Arc::new(Mutex::new(HashMap::new())),
            fixed_commands: Arc::new(Mutex::new(HashMap::new())),
            conflicts: Mutex::new(HashMap::new()),
            bindings: Mutex::new(HashMap::new()),
            state: Arc::new(SnapshotStore::new(
                RegistryState {
                    catalog: Vec::new(),
                    config,
                },
                FlushMode::Sync,
                None,
            )),
            fixed_catalog: Arc::new(SnapshotStore::new(Vec::new(), FlushMode::Sync, None)),
        }
    }

    /// Effective localized rows derived from the accepted configuration.
    pub fn catalog(&self) -> Vec<ShortcutCatalogEntry> {
        self.state.get_snapshot().catalog
    }

    /// Accepted preferences and visible read diagnostics.
    pub fn config(&self) -> ShortcutConfigSnapshot {
        self.state.get_snapshot().config
    }

    /// Subscribe to catalog/config invalidation.
    pub fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        use dsh_client_store::units::u139b::ObservableSnapshot;
        self.state.subscribe(listener)
    }

    /// Return the serializable active catalog for storage validation.
    pub fn definitions(&self) -> Vec<ShortcutDefinition> {
        let commands = self.commands.lock().expect("shortcut commands poisoned");
        let fixed = self
            .fixed_commands
            .lock()
            .expect("fixed shortcut commands poisoned");
        commands
            .values()
            .map(|command| ShortcutDefinition {
                id: command.id.clone(),
                defaults: command.defaults.clone(),
                fixed: None,
            })
            .chain(fixed.values().map(|command| ShortcutDefinition {
                id: command.id.clone(),
                defaults: BTreeMap::new(),
                fixed: Some(command.bindings.clone()),
            }))
            .collect()
    }

    /// Register a read-only input action whose keys cannot be assigned to editable commands.
    pub fn register_fixed(
        self: &Arc<Self>,
        command: ShortcutFixedCommand,
    ) -> Result<impl FnOnce() + use<>, String> {
        {
            let mut fixed = self
                .fixed_commands
                .lock()
                .expect("fixed shortcut commands poisoned");
            if fixed.contains_key(&command.id)
                || self
                    .commands
                    .lock()
                    .expect("shortcut commands poisoned")
                    .contains_key(&command.id)
            {
                return Err(format!("Duplicate shortcut command: {}", command.id));
            }
            for binding in &command.bindings {
                normalize_binding(binding, self.platform)?;
            }
            fixed.insert(command.id.clone(), command.clone());
        }
        self.refresh_labels(None);
        let id = command.id.clone();
        let registry = Arc::downgrade(self);
        Ok(move || {
            if let Some(registry) = registry.upgrade() {
                registry
                    .fixed_commands
                    .lock()
                    .expect("fixed shortcut commands poisoned")
                    .remove(&id);
                registry.refresh_labels(None);
            }
        })
    }

    /// Publish accepted preferences and all derived labels atomically.
    pub fn configure(&self, config: ShortcutConfigSnapshot) {
        let current = self.config();
        if config.revision == current.revision
            && config.status == current.status
            && config.error == current.error
        {
            return;
        }
        self.refresh_labels(Some(config));
    }

    /// Register atomically after checking defaults for all supported platforms and shells.
    pub fn register(
        self: &Arc<Self>,
        command: ShortcutCommand,
    ) -> Result<impl FnOnce() + use<>, String> {
        {
            if self
                .commands
                .lock()
                .expect("shortcut commands poisoned")
                .contains_key(&command.id)
                || self
                    .fixed_commands
                    .lock()
                    .expect("fixed shortcut commands poisoned")
                    .contains_key(&command.id)
            {
                return Err(format!("Duplicate shortcut command: {}", command.id));
            }
            for runtime in [ShortcutRuntime::Desktop, ShortcutRuntime::Web] {
                for platform in [
                    ShortcutPlatform::Macos,
                    ShortcutPlatform::Windows,
                    ShortcutPlatform::Linux,
                ] {
                    let definition = ShortcutDefinition {
                        id: command.id.clone(),
                        defaults: command.defaults.clone(),
                        fixed: None,
                    };
                    let Some(candidate) = resolve_shortcut_default(&definition, runtime, platform)
                    else {
                        continue;
                    };
                    let binding = normalize_binding(candidate, platform)?;
                    if runtime == ShortcutRuntime::Web
                        && !is_web_binding_allowed(&binding, platform)
                    {
                        return Err(format!("Unsupported Web shortcut: {}", command.id));
                    }
                    if binding_issue(&binding, runtime, platform).is_some() {
                        return Err(format!("Reserved shortcut default: {}", command.id));
                    }
                    for existing in self
                        .commands
                        .lock()
                        .expect("shortcut commands poisoned")
                        .values()
                    {
                        let existing_definition = ShortcutDefinition {
                            id: existing.id.clone(),
                            defaults: existing.defaults.clone(),
                            fixed: None,
                        };
                        if let Some(other) =
                            resolve_shortcut_default(&existing_definition, runtime, platform)
                        {
                            if overlapping_bindings(&binding, &normalize_binding(other, platform)?)
                            {
                                return Err(format!(
                                    "Conflicting shortcut defaults: {} and {} ({}:{})",
                                    command.id,
                                    existing.id,
                                    runtime.as_str(),
                                    platform.as_str()
                                ));
                            }
                        }
                    }
                }
            }
            self.commands
                .lock()
                .expect("shortcut commands poisoned")
                .insert(command.id.clone(), command.clone());
        }
        self.refresh_labels(None);
        let id = command.id.clone();
        let registry = Arc::downgrade(self);
        Ok(move || {
            if let Some(registry) = registry.upgrade() {
                registry
                    .commands
                    .lock()
                    .expect("shortcut commands poisoned")
                    .remove(&id);
                registry.refresh_labels(None);
            }
        })
    }

    /// Recompute effective bindings when preferences, commands, or locale change.
    pub fn refresh_labels(&self, config: Option<ShortcutConfigSnapshot>) {
        let config = config.unwrap_or_else(|| self.config());
        self.bindings
            .lock()
            .expect("shortcut bindings poisoned")
            .clear();
        self.conflicts
            .lock()
            .expect("shortcut conflicts poisoned")
            .clear();
        let rows = effective_shortcuts(
            &self.definitions(),
            &config.document,
            self.runtime,
            self.platform,
        );
        let commands = self.commands.lock().expect("shortcut commands poisoned");
        let mut catalog = Vec::new();
        for row in rows {
            let Some(command) = commands.get(&row.id) else {
                continue;
            };
            let enabled = config.status != ShortcutConfigStatus::Loading
                && row.issue.is_none()
                && row.conflicts.is_empty();
            let presented = present_binding(row.binding.as_ref(), self.platform);
            if enabled {
                if let Some(binding) = &row.binding {
                    self.bindings
                        .lock()
                        .expect("shortcut bindings poisoned")
                        .insert(binding_key(binding), command.clone());
                }
            }
            if config.status != ShortcutConfigStatus::Loading
                && row.issue.is_none()
                && !row.conflicts.is_empty()
                && row.binding.is_some()
            {
                self.conflicts
                    .lock()
                    .expect("shortcut conflicts poisoned")
                    .insert(
                        binding_key(row.binding.as_ref().expect("checked")),
                        command.clone(),
                    );
            }
            catalog.push(ShortcutCatalogEntry {
                id: row.id,
                label: (command.label)(),
                aliases: command.aliases.clone(),
                keys: presented.keys,
                aria: if enabled { presented.aria } else { None },
                binding: row.binding,
                modified: row.modified,
                conflicts: row.conflicts,
                issue: row.issue,
            });
        }
        drop(commands);
        self.state.set(RegistryState { catalog, config });
        self.refresh_fixed_labels();
    }

    fn refresh_fixed_labels(&self) {
        let rows = self
            .fixed_commands
            .lock()
            .expect("fixed shortcut commands poisoned")
            .values()
            .map(|command| ShortcutFixedCatalogEntry {
                id: command.id.clone(),
                label: (command.label)(),
                keys: command.keys.clone(),
                group: command.group,
                bindings: command
                    .bindings
                    .iter()
                    .filter_map(|binding| normalize_binding(binding, self.platform).ok())
                    .collect(),
            })
            .collect();
        self.fixed_catalog.set(rows);
    }

    /// Invoke a native menu selection independently of its optional key binding.
    pub fn invoke(&self, id: &ShortcutCommandId, context: &ShortcutContext) {
        let command = self
            .commands
            .lock()
            .expect("shortcut commands poisoned")
            .get(id)
            .cloned();
        let Some(command) = command else { return };
        if context
            .modal
            .as_ref()
            .is_some_and(|modal| !command.modals.contains(modal))
        {
            return;
        }
        let mut context = context.clone();
        context.source = Some(super::types::ShortcutSource::Menu);
        if let ShortcutResolution::Handled(run) = (command.resolve)(&context) {
            run();
        }
    }

    /// Dispatch normalized native input facts. Windows/macOS Desktop bindings override
    /// local regions and modal controls independently of their configuration source.
    pub fn dispatch(
        &self,
        gesture: &ShortcutGesture,
        context: &ShortcutContext,
        mut consume: impl FnMut(),
    ) -> ShortcutDispatch {
        if gesture.default_prevented || gesture.composing {
            return ShortcutDispatch::Pass;
        }
        let mut modifiers = Vec::new();
        if gesture.control {
            modifiers.push(PhysicalModifier::Control);
        }
        if gesture.alt {
            modifiers.push(PhysicalModifier::Alt);
        }
        if gesture.shift {
            modifiers.push(PhysicalModifier::Shift);
        }
        if gesture.meta {
            modifiers.push(PhysicalModifier::Meta);
        }
        let pair = super::binding::NormalizedBinding {
            code: gesture.code.clone(),
            second_code: gesture.second_code.clone(),
            modifiers: modifiers.clone(),
        };
        let pair_key = binding_key(&pair);
        let single_key = binding_key(&super::binding::NormalizedBinding {
            code: gesture.code.clone(),
            second_code: None,
            modifiers,
        });
        let key = if self
            .bindings
            .lock()
            .expect("shortcut bindings poisoned")
            .contains_key(&pair_key)
            || self
                .conflicts
                .lock()
                .expect("shortcut conflicts poisoned")
                .contains_key(&pair_key)
        {
            pair_key
        } else {
            single_key
        };
        let command = self
            .bindings
            .lock()
            .expect("shortcut bindings poisoned")
            .get(&key)
            .cloned()
            .or_else(|| {
                self.conflicts
                    .lock()
                    .expect("shortcut conflicts poisoned")
                    .get(&key)
                    .cloned()
            });
        let priority = self.runtime == ShortcutRuntime::Desktop
            && matches!(
                self.platform,
                ShortcutPlatform::Windows | ShortcutPlatform::Macos
            );
        let Some(command) = command else {
            return ShortcutDispatch::Pass;
        };
        if !priority && !command.regions.contains(&context.region) {
            return ShortcutDispatch::Pass;
        }
        if !priority
            && context.region == super::types::ShortcutRegion::Terminal
            && gesture.control
            && !gesture.meta
            && !gesture.alt
            && !gesture.shift
            && (gesture.code == "KeyW" || gesture.code == "KeyR")
        {
            return ShortcutDispatch::Pass;
        }
        if !self
            .bindings
            .lock()
            .expect("shortcut bindings poisoned")
            .contains_key(&key)
        {
            consume();
            return ShortcutDispatch::Blocked {
                command_id: command.id.clone(),
                reason: "conflict".into(),
            };
        }
        if !priority
            && context
                .modal
                .as_ref()
                .is_some_and(|modal| !command.modals.contains(modal))
        {
            consume();
            return ShortcutDispatch::Blocked {
                command_id: command.id.clone(),
                reason: "modal".into(),
            };
        }
        match (command.resolve)(context) {
            ShortcutResolution::Pass => ShortcutDispatch::Pass,
            ShortcutResolution::Blocked { reason } => {
                consume();
                ShortcutDispatch::Blocked {
                    command_id: command.id.clone(),
                    reason,
                }
            }
            ShortcutResolution::Handled(run) => {
                consume();
                if !gesture.repeat {
                    run();
                }
                ShortcutDispatch::Handled {
                    command_id: command.id.clone(),
                }
            }
        }
    }
}

/// Detect the visiting device. In a native shell the runtime is Desktop unless
/// explicitly embedding the legacy browser-compatibility surface.
pub fn detect_environment(
    explicit_platform: Option<ShortcutPlatform>,
) -> (ShortcutRuntime, ShortcutPlatform) {
    (
        if explicit_platform.is_some() {
            ShortcutRuntime::Desktop
        } else {
            ShortcutRuntime::Web
        },
        explicit_platform.unwrap_or_else(ShortcutPlatform::current),
    )
}

/// Translate native input facts into a registry gesture. Composition, dead keys,
/// AltGraph, editable classification, and local consumption are resolved by the
/// platform adapter before this value is constructed.
pub fn gesture_from_native_input(
    code: impl Into<String>,
    second_code: Option<String>,
    control: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    repeat: bool,
) -> ShortcutGesture {
    ShortcutGesture {
        code: code.into(),
        second_code,
        control,
        alt,
        shift,
        meta,
        repeat,
        composing: false,
        default_prevented: false,
    }
}
