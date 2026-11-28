//! Native registry state machine for declarative agent presets.
//!
//! This module owns roster ordering, default resolution, activation diagnostics,
//! revision retention, blank-session selection fencing, and document rendering.
//! Loader/fiber effects are represented by the narrow `MountedRevision` facade
//! supplied by the integrating Cordis owner.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::Value;

use crate::units::u103b::composition::{
    AgentPresetComposition, AgentPresetInspection, MountedEntry, active_composition_modules,
    inactive_definition_composition, mounted_composition_rows,
};
use crate::units::u103b::definition::{PresetDefinition, entry_list_problem};
use crate::units::u103b::types::{
    AgentPresetDocument, AgentPresetRemoteError, AgentPresetRoster, AgentPresetRow,
};

/// Registry selection configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPresetRegistryConfig {
    /// Deployment default when the caller omits a preset.
    pub default: String,
    /// User-selected default edited through Settings.
    pub selected_default: Option<String>,
}

impl AgentPresetRegistryConfig {
    pub fn default_id(&self) -> &str {
        self.selected_default.as_deref().unwrap_or(&self.default)
    }
}

/// Public preset metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPreset {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub order: Option<f64>,
    pub broken: Option<String>,
}

/// A mounted revision as observed through the narrow Loader integration facade.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MountedRevision {
    pub preset_id: String,
    pub entries: Vec<MountedEntry>,
    pub leaked_services: Vec<String>,
    pub failed_rows: Vec<String>,
    pub pending_rows: Vec<String>,
}

impl MountedRevision {
    fn diagnostic(&self) -> Option<String> {
        let lines = self
            .failed_rows
            .iter()
            .chain(self.pending_rows.iter())
            .cloned()
            .collect::<Vec<_>>();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// Revision retained by agents or cold scoped reads.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetGeneration {
    pub key: u64,
    pub mount: MountedRevision,
    pub users: usize,
    pub retired: bool,
}

struct DefinitionRecord {
    config: PresetDefinition,
    generation: Option<PresetGeneration>,
    broken: Option<String>,
}

/// Driver seam owned by the Cordis Loader integration. It must mount entries,
/// audit rows, and report isolation leaks before returning. The registry uses
/// the result only after the complete mount attempt commits.
pub trait PresetMountDriver {
    fn mount(&mut self, definition: &PresetDefinition) -> Result<MountedRevision, String>;
    fn dispose(&mut self, _generation_key: u64) {}
}

/// Registry of YAML-declared presets and the revisions live Agents retain.
pub struct AgentPresetRegistry {
    config: AgentPresetRegistryConfig,
    definitions: HashMap<String, DefinitionRecord>,
    declaration_order: Vec<String>,
    generations: HashMap<u64, PresetGeneration>,
    next_generation_key: u64,
    mount_driver: Option<Box<dyn PresetMountDriver>>,
}

impl AgentPresetRegistry {
    pub fn new(config: AgentPresetRegistryConfig) -> Self {
        Self {
            config,
            definitions: HashMap::new(),
            declaration_order: Vec::new(),
            generations: HashMap::new(),
            next_generation_key: 1,
            mount_driver: None,
        }
    }

    /// Attach the integrating Loader driver. This is constructor-time wiring,
    /// not a runtime mutation surface.
    pub fn with_mount_driver(mut self, driver: Box<dyn PresetMountDriver>) -> Self {
        self.mount_driver = Some(driver);
        self
    }

    /// Default preset for subsequently created sessions.
    pub fn default_id(&self) -> &str {
        self.config.default_id()
    }

    /// Register and eagerly activate one definition. Activation failure stays
    /// visible in the roster instead of rejecting the declaration after it was
    /// published, matching the TypeScript registry's hot-update behavior.
    pub fn register(&mut self, definition: PresetDefinition) -> Result<RegistrationHandle, String> {
        if definition.id.trim().is_empty() {
            return Err("Preset id must not be empty".to_owned());
        }
        if self.definitions.contains_key(&definition.id) {
            return Err(format!("Duplicate agent preset: {}", definition.id));
        }
        let id = definition.id.clone();
        self.declaration_order.push(id.clone());

        let (generation, broken) = self.activate(&definition);
        if let Some(generation) = &generation {
            self.generations.insert(generation.key, generation.clone());
        }
        self.definitions.insert(
            id.clone(),
            DefinitionRecord {
                config: definition,
                generation,
                broken,
            },
        );
        Ok(RegistrationHandle { id })
    }

    fn activate(
        &mut self,
        definition: &PresetDefinition,
    ) -> (Option<PresetGeneration>, Option<String>) {
        let plugins = Value::Array(definition.plugins.clone());
        if let Some(problem) = entry_list_problem(&plugins, "") {
            return (None, Some(problem));
        }
        let key = self.next_generation_key;
        self.next_generation_key += 1;
        let mount = match &mut self.mount_driver {
            Some(driver) => match driver.mount(definition) {
                Ok(mount) => mount,
                Err(error) => return (None, Some(error)),
            },
            None => {
                // Until the Cordis owner attaches its driver there is no real
                // mounted tree. Preserve declaration rows structurally but mark
                // activation as pending rather than pretending plugins loaded.
                return (
                    None,
                    Some("agent-preset: Cordis Loader mount driver is unavailable".to_owned()),
                );
            }
        };
        if !mount.leaked_services.is_empty() {
            return (
                None,
                Some(format!(
                    "Preset services require isolate realms: {}",
                    mount.leaked_services.join(", ")
                )),
            );
        }
        if let Some(diagnostic) = mount.diagnostic() {
            return (None, Some(diagnostic));
        }
        (
            Some(PresetGeneration {
                key,
                mount,
                users: 0,
                retired: false,
            }),
            None,
        )
    }

    /// Unregister by id, retiring its generation. Live users keep the exact
    /// revision alive until the final binding drops.
    pub fn unregister(&mut self, id: &str) -> bool {
        let Some(record) = self.definitions.remove(id) else {
            return false;
        };
        self.declaration_order.retain(|candidate| candidate != id);
        if let Some(mut generation) = record.generation {
            generation.retired = true;
            self.generations.insert(generation.key, generation.clone());
            self.collect_generation(generation.key);
        }
        true
    }

    fn collect_generation(&mut self, key: u64) {
        let should_dispose = self
            .generations
            .get(&key)
            .is_some_and(|generation| generation.retired && generation.users == 0);
        if should_dispose {
            self.generations.remove(&key);
            if let Some(driver) = &mut self.mount_driver {
                driver.dispose(key);
            }
        }
    }

    fn diagnostic(record: &DefinitionRecord) -> Option<String> {
        if let Some(generation) = &record.generation {
            generation.mount.diagnostic().or(record.broken.clone())
        } else {
            record.broken.clone()
        }
    }

    /// Read every declared preset, including activation failures, sorted by
    /// `order ?? Infinity` then locale-independent id byte order.
    pub fn list(&self) -> Vec<AgentPreset> {
        let mut rows = self
            .definitions
            .values()
            .map(|record| AgentPreset {
                id: record.config.id.clone(),
                name: record.config.name.clone(),
                description: record.config.description.clone(),
                order: record.config.order,
                broken: Self::diagnostic(record),
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| {
            left.order
                .unwrap_or(f64::INFINITY)
                .total_cmp(&right.order.unwrap_or(f64::INFINITY))
                .then_with(|| left.id.cmp(&right.id))
        });
        rows
    }

    /// Remote `list` roster payload.
    pub fn remote_list(&self) -> AgentPresetRoster {
        let default_id = self.default_id().to_owned();
        AgentPresetRoster {
            presets: self
                .list()
                .into_iter()
                .map(|row| AgentPresetRow {
                    is_default: row.id == default_id,
                    id: row.id,
                    name: row.name,
                    description: row.description,
                    broken: row.broken,
                })
                .collect(),
        }
    }

    fn available_ids(&self) -> Vec<String> {
        self.declaration_order.clone()
    }

    /// Resolve one identity without starting an Agent.
    pub fn resolve(&self, id: Option<&str>) -> Result<AgentPreset, AgentPresetRemoteError> {
        let wanted = id.unwrap_or_else(|| self.default_id()).to_owned();
        let Some(record) = self.definitions.get(&wanted) else {
            return Err(AgentPresetRemoteError::not_found(
                &wanted,
                &self.available_ids(),
            ));
        };
        Ok(AgentPreset {
            id: wanted,
            name: record.config.name.clone(),
            description: record.config.description.clone(),
            order: record.config.order,
            broken: Self::diagnostic(record),
        })
    }

    /// Retain a usable generation. Callers must invoke `release` exactly once.
    pub fn retain(&mut self, id: Option<&str>) -> Result<u64, AgentPresetRemoteError> {
        let wanted = id.unwrap_or_else(|| self.default_id()).to_owned();
        let Some(record) = self.definitions.get(&wanted) else {
            return Err(AgentPresetRemoteError::not_found(
                &wanted,
                &self.available_ids(),
            ));
        };
        if let Some(broken) = Self::diagnostic(record) {
            return Err(AgentPresetRemoteError::invalid(&wanted, &broken));
        }
        let Some(generation) = &record.generation else {
            return Err(AgentPresetRemoteError::invalid(
                &wanted,
                record
                    .broken
                    .as_deref()
                    .unwrap_or("agent preset is not active"),
            ));
        };
        let key = generation.key;
        if let Some(stored) = self.generations.get_mut(&key) {
            stored.users += 1;
        }
        Ok(key)
    }

    /// Release a retained revision and collect it when retired and unused.
    pub fn release(&mut self, key: u64) {
        if let Some(generation) = self.generations.get_mut(&key) {
            generation.users = generation.users.saturating_sub(1);
        }
        self.collect_generation(key);
    }

    /// Inspect retained revisions, or one exact revision key when supplied.
    pub fn inspect_compositions(&self, key: Option<u64>) -> Vec<AgentPresetInspection> {
        self.generations
            .values()
            .filter(|generation| key.is_none_or(|wanted| wanted == generation.key))
            .map(|generation| AgentPresetInspection {
                id: generation.mount.preset_id.clone(),
                modules: active_composition_modules(&generation.mount.entries),
                leaked_services: {
                    let mut leaked = generation.mount.leaked_services.clone();
                    leaked.sort();
                    leaked
                },
            })
            .collect()
    }

    /// Read composition rows without creating an Agent.
    pub fn composition_inventory(&self) -> Vec<AgentPresetComposition> {
        let default_id = self.default_id().to_owned();
        self.declaration_order
            .iter()
            .filter_map(|id| self.definitions.get(id))
            .map(|record| {
                let rows = match &record.generation {
                    Some(generation) => mounted_composition_rows(&generation.mount.entries),
                    None => match inactive_definition_composition(&Value::Array(
                        record.config.plugins.clone(),
                    )) {
                        crate::units::u103b::composition::DefinitionComposition::Rows(rows) => rows,
                        crate::units::u103b::composition::DefinitionComposition::Broken(_) => {
                            Vec::new()
                        }
                    },
                };
                AgentPresetComposition {
                    id: record.config.id.clone(),
                    name: record.config.name.clone(),
                    is_default: record.config.id == default_id,
                    broken: Self::diagnostic(record),
                    rows,
                }
            })
            .collect()
    }

    /// Read one declaration's child plugin list as entry-list YAML.
    pub fn read_document(
        &self,
        agent_preset: &str,
    ) -> Result<AgentPresetDocument, AgentPresetRemoteError> {
        let Some(record) = self.definitions.get(agent_preset) else {
            return Err(AgentPresetRemoteError::not_found(
                agent_preset,
                &self.available_ids(),
            ));
        };
        Ok(AgentPresetDocument {
            agent_preset: record.config.id.clone(),
            content: stringify_entry_yaml(&Value::Array(record.config.plugins.clone())),
            name: record.config.name.clone(),
            description: record.config.description.clone(),
        })
    }

    /// Decide whether a session may switch presets. `open_turn_start_seq` and
    /// `last_turn` are the Agent turn-boundary facts supplied by the core owner.
    pub fn assert_selection_unlocked(
        session_id: &str,
        agent_preset: &str,
        open_turn_start_seq: Option<u64>,
        last_turn: u64,
    ) -> Result<(), AgentPresetRemoteError> {
        if open_turn_start_seq.is_some() || last_turn > 0 {
            Err(AgentPresetRemoteError::locked(session_id, agent_preset))
        } else {
            Ok(())
        }
    }

    /// Whether a generation is still tracked.
    pub fn contains_generation(&self, key: u64) -> bool {
        self.generations.contains_key(&key)
    }

    /// Number of declarations, including broken ones.
    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }
}

/// Opaque registration identity returned to the declaring plugin.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RegistrationHandle {
    pub id: String,
}

fn yaml_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn yaml_scalar(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(text) => yaml_quote(text),
        _ => unreachable!("yaml_scalar called for a collection"),
    }
}

fn write_yaml_value(value: &Value, indent: usize, output: &mut String) {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                output.push_str("[]");
                return;
            }
            for item in items {
                output.push('\n');
                output.push_str(&" ".repeat(indent));
                output.push_str("- ");
                match item {
                    Value::Object(object) if !object.is_empty() => {
                        let mut first = true;
                        for (key, child) in object {
                            if !first {
                                output.push('\n');
                                output.push_str(&" ".repeat(indent + 2));
                            }
                            output.push_str(key);
                            output.push(':');
                            match child {
                                Value::Object(_) | Value::Array(_) => {
                                    write_yaml_value(child, indent + 4, output);
                                }
                                scalar if is_js_expr_value(scalar) => {
                                    output.push_str(" !!js ");
                                    output.push_str(&yaml_quote(js_expr_text(scalar)));
                                }
                                scalar => {
                                    output.push(' ');
                                    output.push_str(&yaml_scalar(scalar));
                                }
                            }
                            first = false;
                        }
                    }
                    Value::Array(_) | Value::Object(_) => {
                        write_yaml_value(item, indent + 2, output)
                    }
                    scalar if is_js_expr_value(scalar) => {
                        output.push_str("!!js ");
                        output.push_str(&yaml_quote(js_expr_text(scalar)));
                    }
                    scalar => output.push_str(&yaml_scalar(scalar)),
                }
            }
        }
        Value::Object(object) => {
            if object.is_empty() {
                output.push_str("{}");
                return;
            }
            for (key, child) in object {
                output.push('\n');
                output.push_str(&" ".repeat(indent));
                output.push_str(key);
                output.push(':');
                match child {
                    Value::Array(_) | Value::Object(_) => {
                        write_yaml_value(child, indent + 2, output)
                    }
                    scalar if is_js_expr_value(scalar) => {
                        output.push_str(" !!js ");
                        output.push_str(&yaml_quote(js_expr_text(scalar)));
                    }
                    scalar => {
                        output.push(' ');
                        output.push_str(&yaml_scalar(scalar));
                    }
                }
            }
        }
        scalar => output.push_str(&yaml_scalar(scalar)),
    }
}

fn is_js_expr_value(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == 1 && object.get("__jsExpr").and_then(Value::as_str).is_some()
    })
}

fn js_expr_text(value: &Value) -> &str {
    value
        .as_object()
        .and_then(|object| object.get("__jsExpr"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Serialize an entry list in Include's YAML dialect. JavaScript expression
/// nodes remain `!!js` scalars and output always ends in a newline. The writer
/// is deliberately non-aliasing because entry documents repeat object data.
pub fn stringify_entry_yaml(value: &Value) -> String {
    // Fast path for the dominant top-level list shape.
    let mut output = String::new();
    if let Value::Array(items) = value {
        for item in items {
            output.push_str("- ");
            if let Value::Object(object) = item {
                let mut first = true;
                for (key, child) in object {
                    if !first {
                        output.push_str("\n  ");
                    }
                    output.push_str(key);
                    output.push(':');
                    match child {
                        Value::Array(_) | Value::Object(_) if !is_js_expr_value(child) => {
                            write_yaml_value(child, 4, &mut output);
                        }
                        scalar if is_js_expr_value(scalar) => {
                            output.push_str(" !!js ");
                            output.push_str(&yaml_quote(js_expr_text(scalar)));
                        }
                        scalar => {
                            output.push(' ');
                            output.push_str(&yaml_scalar(scalar));
                        }
                    }
                    first = false;
                }
                if object.is_empty() {
                    output.push_str(" {}");
                }
            } else {
                output.push_str(&yaml_scalar(item));
            }
            output.push('\n');
        }
        return output;
    }
    write_yaml_value(value, 0, &mut output);
    output.trim_start_matches('\n').to_owned() + "\n"
}

/// Event payload appended when a blank session selects a preset.
pub fn selection_event_data(agent_preset: &str) -> Value {
    dsh_prelude::serde_json::json!({"agentPreset": agent_preset})
}

/// Validate that there are no duplicate ids in a batch before any registration
/// is visible. Used by profile composition to fail loud atomically.
pub fn duplicate_definition_ids(definitions: &[PresetDefinition]) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    for definition in definitions {
        if !seen.insert(definition.id.clone()) {
            duplicates.insert(definition.id.clone());
        }
    }
    duplicates
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    struct StaticDriver;
    impl PresetMountDriver for StaticDriver {
        fn mount(&mut self, definition: &PresetDefinition) -> Result<MountedRevision, String> {
            Ok(MountedRevision {
                preset_id: definition.id.clone(),
                ..MountedRevision::default()
            })
        }
    }

    fn definition(id: &str, order: Option<f64>) -> PresetDefinition {
        PresetDefinition {
            id: id.into(),
            name: None,
            description: None,
            order,
            plugins: vec![json!({"name":"tool"})],
        }
    }

    #[test]
    fn duplicate_registration_fails_loud() {
        let mut registry = AgentPresetRegistry::new(AgentPresetRegistryConfig {
            default: "a".into(),
            selected_default: None,
        });
        registry.register(definition("a", None)).unwrap();
        assert!(
            registry
                .register(definition("a", None))
                .unwrap_err()
                .contains("Duplicate")
        );
    }

    #[test]
    fn sorting_uses_order_then_id() {
        let mut registry = AgentPresetRegistry::new(AgentPresetRegistryConfig {
            default: "a".into(),
            selected_default: None,
        });
        registry.register(definition("z", None)).unwrap();
        registry.register(definition("b", Some(1.0))).unwrap();
        registry.register(definition("a", Some(1.0))).unwrap();
        let ids = registry
            .list()
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "b", "z"]);
    }

    #[test]
    fn successful_driver_mount_can_be_retained() {
        let mut registry = AgentPresetRegistry::new(AgentPresetRegistryConfig {
            default: "a".into(),
            selected_default: None,
        })
        .with_mount_driver(Box::new(StaticDriver));
        registry.register(definition("a", None)).unwrap();
        let key = registry.retain(None).unwrap();
        registry.release(key);
    }

    #[test]
    fn js_expression_serializes_as_tagged_scalar() {
        let yaml = stringify_entry_yaml(&json!([{"name":"x","disabled":{"__jsExpr":"ctx.x"}}]));
        assert!(yaml.contains("disabled: !!js 'ctx.x'"));
        assert!(yaml.ends_with('\n'));
    }
}
