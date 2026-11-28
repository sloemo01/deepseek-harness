//! Validated preference documents and deterministic conflict resolution.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{self, Value};

use crate::shortcuts::binding::{
    NormalizedBinding, PhysicalModifier, ShortcutBinding, ShortcutCommandId, ShortcutPlatform,
    ShortcutRuntime, binding_key, is_web_binding_allowed, normalize_binding, shortcut_profile,
};

/// Overrides are platform-local; absent commands inherit defaults and null explicitly unbinds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutDocument {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u8,
    pub profiles: BTreeMap<String, BTreeMap<String, Option<ShortcutBinding>>>,
}

impl Default for ShortcutDocument {
    fn default() -> Self {
        Self {
            schema_version: 1,
            profiles: BTreeMap::new(),
        }
    }
}

/// Serializable command definitions accepted from the trusted product frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutDefinition {
    pub id: ShortcutCommandId,
    #[serde(default)]
    pub defaults: BTreeMap<String, ShortcutBinding>,
    /// Fixed actions reserve combinations instead of exposing an editable default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Vec<ShortcutBinding>>,
}

/// Validation failures select localized copy in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingIssue {
    Reserved,
    UnsupportedBrowser,
    ModifierRequired,
    UnsupportedKey,
}

/// A conflicting row keeps its requested binding visible but cannot execute it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectiveShortcut {
    pub id: ShortcutCommandId,
    pub binding: Option<NormalizedBinding>,
    pub modified: bool,
    pub conflicts: Vec<ShortcutCommandId>,
    pub issue: Option<BindingIssue>,
}

/// One revision-checked preference edit, limited to the current runtime and platform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ShortcutEdit {
    Set {
        id: ShortcutCommandId,
        binding: Option<ShortcutBinding>,
    },
    Reset {
        id: ShortcutCommandId,
    },
    ResetAll,
}

/// Whether a string obeys the stable command-id grammar.
pub fn valid_command_id(id: &str) -> bool {
    let mut segments = id.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    if first.is_empty()
        || !first.as_bytes()[0].is_ascii_lowercase()
        || !first
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return false;
    }
    let mut count = 1;
    for segment in segments {
        count += 1;
        if segment.is_empty()
            || !segment.as_bytes()[0].is_ascii_alphabetic()
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
    }
    count >= 2
}

fn valid_profile(profile: &str) -> bool {
    matches!(
        profile,
        "desktop:macos"
            | "desktop:windows"
            | "desktop:linux"
            | "web:macos"
            | "web:windows"
            | "web:linux"
    )
}

/// Validate JSON binding fields before normalization; unknown fields are rejected.
/// Returns `Ok(None)` for explicit removal.
pub fn parse_binding(value: &Value) -> Result<Option<ShortcutBinding>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let binding: ShortcutBinding =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid shortcut binding".to_owned())?;
    normalize_binding(&binding, ShortcutPlatform::Windows)
        .map_err(|_| "Invalid shortcut binding".to_owned())?;
    Ok(Some(binding))
}

/// Decode the complete document while preserving dormant command overrides.
pub fn parse_shortcut_document(raw: Option<&str>) -> Result<ShortcutDocument, DocumentReadError> {
    let Some(raw) = raw else {
        return Ok(ShortcutDocument::default());
    };
    let value: Value = serde_json::from_str(raw).map_err(|_| DocumentReadError::Invalid)?;
    let object = value.as_object().ok_or(DocumentReadError::Invalid)?;
    if object
        .keys()
        .any(|key| key != "schemaVersion" && key != "profiles")
    {
        return Err(DocumentReadError::Invalid);
    }
    let schema = value
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .ok_or(DocumentReadError::Invalid)?;
    if schema > 2 {
        return Err(DocumentReadError::Future);
    }
    if schema != 1 && schema != 2 {
        return Err(DocumentReadError::Invalid);
    }
    let profiles_value = value
        .get("profiles")
        .and_then(Value::as_object)
        .ok_or(DocumentReadError::Invalid)?;
    let mut profiles = BTreeMap::new();
    for (profile, overrides_value) in profiles_value {
        if !valid_profile(profile) {
            return Err(DocumentReadError::Invalid);
        }
        let overrides_object = overrides_value
            .as_object()
            .ok_or(DocumentReadError::Invalid)?;
        let mut overrides = BTreeMap::new();
        for (id, binding_value) in overrides_object {
            if !valid_command_id(id) {
                return Err(DocumentReadError::Invalid);
            }
            let parsed = parse_binding(binding_value).map_err(|_| DocumentReadError::Invalid)?;
            if schema == 1
                && parsed
                    .as_ref()
                    .is_some_and(|binding| binding.second_code.is_some())
            {
                return Err(DocumentReadError::Invalid);
            }
            overrides.insert(id.clone(), parsed);
        }
        profiles.insert(profile.clone(), overrides);
    }
    Ok(ShortcutDocument {
        schema_version: schema as u8,
        profiles,
    })
}

/// Classified preference document read failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentReadError {
    Invalid,
    Future,
}

/// Check system, editor, and browser reservations using expanded physical modifiers.
pub fn binding_issue(
    binding: &NormalizedBinding,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
) -> Option<BindingIssue> {
    let code = binding.code.as_str();
    let modifiers = &binding.modifiers;
    if runtime == ShortcutRuntime::Desktop
        && matches!(
            platform,
            ShortcutPlatform::Windows | ShortcutPlatform::Macos
        )
    {
        return None;
    }
    if binding.second_code.is_some() {
        return Some(BindingIssue::UnsupportedKey);
    }
    if modifiers.is_empty()
        || modifiers
            .iter()
            .all(|modifier| *modifier == PhysicalModifier::Shift)
    {
        return Some(BindingIssue::ModifierRequired);
    }
    if matches!(
        platform,
        ShortcutPlatform::Windows | ShortcutPlatform::Macos
    ) && modifiers.len() >= 3
    {
        return None;
    }
    if runtime == ShortcutRuntime::Web
        && matches!(
            platform,
            ShortcutPlatform::Windows | ShortcutPlatform::Macos
        )
        && is_web_binding_allowed(binding, platform)
    {
        return None;
    }
    let primary = modifiers.contains(&if platform == ShortcutPlatform::Macos {
        PhysicalModifier::Meta
    } else {
        PhysicalModifier::Control
    });
    let navigation = [
        "Escape",
        "Tab",
        "Space",
        "Backspace",
        "Delete",
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
    ]
    .contains(&code);
    let editing =
        primary && ["KeyC", "KeyV", "KeyX", "KeyZ", "KeyY", "KeyQ", "KeyH"].contains(&code);
    let select_all = primary && code == "KeyA" && !modifiers.contains(&PhysicalModifier::Shift);
    let non_mac_reserved = platform != ShortcutPlatform::Macos
        && (modifiers.contains(&PhysicalModifier::Meta)
            || (modifiers.contains(&PhysicalModifier::Alt) && ["F4", "F2"].contains(&code)));
    let mac_reserved = platform == ShortcutPlatform::Macos
        && ((modifiers.contains(&PhysicalModifier::Control)
            && modifiers.contains(&PhysicalModifier::Meta))
            || (modifiers.contains(&PhysicalModifier::Alt) && !primary));
    if navigation
        || (code == "Enter" && !modifiers.contains(&PhysicalModifier::Alt))
        || editing
        || select_all
        || non_mac_reserved
        || mac_reserved
    {
        return Some(BindingIssue::Reserved);
    }
    if runtime == ShortcutRuntime::Web && !is_web_binding_allowed(binding, platform) {
        return Some(BindingIssue::UnsupportedBrowser);
    }
    None
}

/// Select the command owner's explicit default for one device profile.
pub fn resolve_shortcut_default<'a>(
    definition: &'a ShortcutDefinition,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
) -> Option<&'a ShortcutBinding> {
    definition
        .defaults
        .get(&shortcut_profile(runtime, platform))
}

#[derive(Clone, Debug)]
struct EffectiveRowSeed {
    id: ShortcutCommandId,
    binding: Option<NormalizedBinding>,
    modified: bool,
    issue: Option<BindingIssue>,
}

/// Resolve overrides and conflicts independently of registration order.
/// Explicit overrides displace defaults.
pub fn effective_shortcuts(
    definitions: &[ShortcutDefinition],
    document: &ShortcutDocument,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
) -> Vec<EffectiveShortcut> {
    let profile = shortcut_profile(runtime, platform);
    let empty = BTreeMap::new();
    let overrides = document.profiles.get(&profile).unwrap_or(&empty);
    let fixed: Vec<(ShortcutCommandId, NormalizedBinding)> = definitions
        .iter()
        .flat_map(|row| {
            row.fixed
                .clone()
                .unwrap_or_default()
                .into_iter()
                .filter_map({
                    let id = row.id.clone();
                    move |binding| {
                        normalize_binding(&binding, platform)
                            .ok()
                            .map(|normalized| (id.clone(), normalized))
                    }
                })
        })
        .collect();
    let seeds: Vec<EffectiveRowSeed> = definitions
        .iter()
        .filter(|row| row.fixed.is_none())
        .map(|definition| {
            let modified = overrides.contains_key(&definition.id.0);
            let candidate = if modified {
                overrides
                    .get(&definition.id.0)
                    .and_then(|binding| binding.as_ref())
            } else {
                resolve_shortcut_default(definition, runtime, platform)
            };
            let binding = candidate.and_then(|binding| normalize_binding(binding, platform).ok());
            let issue = binding
                .as_ref()
                .and_then(|binding| binding_issue(binding, runtime, platform));
            EffectiveRowSeed {
                id: definition.id.clone(),
                binding,
                modified,
                issue,
            }
        })
        .collect();
    seeds
        .iter()
        .map(|row| {
            let mut conflicts = Vec::<ShortcutCommandId>::new();
            if let Some(binding) = &row.binding {
                for other in &seeds {
                    if other.id == row.id || other.issue.is_some() {
                        continue;
                    }
                    if let Some(other_binding) = &other.binding {
                        if overlapping_bindings(other_binding, binding)
                            && (!row.modified || other.modified)
                        {
                            conflicts.push(other.id.clone());
                        }
                    }
                }
                for (id, fixed_binding) in &fixed {
                    if overlapping_bindings(fixed_binding, binding) {
                        conflicts.push(id.clone());
                    }
                }
            }
            conflicts.sort();
            conflicts.dedup();
            EffectiveShortcut {
                id: row.id.clone(),
                binding: row.binding.clone(),
                modified: row.modified,
                conflicts,
                issue: row.issue,
            }
        })
        .collect()
}

/// Detect identical combinations or a single key contained in a two-key chord.
pub fn overlapping_bindings(left: &NormalizedBinding, right: &NormalizedBinding) -> bool {
    if left.modifiers != right.modifiers {
        return false;
    }
    if left.second_code.is_some() && right.second_code.is_some() {
        return binding_key(left) == binding_key(right);
    }
    [Some(&left.code), left.second_code.as_ref()]
        .into_iter()
        .flatten()
        .any(|code| {
            *code == right.code
                || right
                    .second_code
                    .as_ref()
                    .is_some_and(|second| code == second)
        })
}

/// Apply an edit without modifying other profiles or dormant overrides.
pub fn edit_shortcut_document(
    document: &ShortcutDocument,
    edit: &ShortcutEdit,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
) -> ShortcutDocument {
    let schema_version = if runtime == ShortcutRuntime::Desktop
        && matches!(
            platform,
            ShortcutPlatform::Macos | ShortcutPlatform::Windows
        ) {
        2
    } else {
        document.schema_version
    };
    let profile = shortcut_profile(runtime, platform);
    let mut profiles = document.profiles.clone();
    let mut overrides = profiles.remove(&profile).unwrap_or_default();
    match edit {
        ShortcutEdit::Set { id, binding } => {
            overrides.insert(id.0.clone(), binding.clone());
        }
        ShortcutEdit::Reset { id } => {
            overrides.remove(&id.0);
        }
        ShortcutEdit::ResetAll => overrides.clear(),
    }
    profiles.insert(profile, overrides);
    ShortcutDocument {
        schema_version,
        profiles,
    }
}

/// Validate a preference edit at the Desktop IPC boundary.
pub fn parse_shortcut_edit(value: &Value) -> Result<ShortcutEdit, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Invalid shortcut edit".to_owned())?;
    if value.get("type").and_then(Value::as_str) == Some("reset-all") && object.len() == 1 {
        return Ok(ShortcutEdit::ResetAll);
    }
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Invalid shortcut command".to_owned())?;
    if !valid_command_id(id) {
        return Err("Invalid shortcut command".to_owned());
    }
    match (value.get("type").and_then(Value::as_str), object.len()) {
        (Some("reset"), 2) => Ok(ShortcutEdit::Reset { id: id.into() }),
        (Some("set"), 3) => Ok(ShortcutEdit::Set {
            id: id.into(),
            binding: parse_binding(
                value
                    .get("binding")
                    .ok_or_else(|| "Invalid shortcut edit".to_owned())?,
            )?,
        }),
        _ => Err("Invalid shortcut edit".to_owned()),
    }
}

/// Validate the trusted product's serializable command catalog at IPC ingress.
pub fn parse_shortcut_definitions(value: &Value) -> Result<Vec<ShortcutDefinition>, String> {
    let entries = value
        .as_array()
        .ok_or_else(|| "Invalid shortcut catalog".to_owned())?;
    let mut ids = HashSet::new();
    let mut definitions = Vec::new();
    for entry in entries {
        let definition: ShortcutDefinition = serde_json::from_value(entry.clone())
            .map_err(|_| "Invalid shortcut definition".to_owned())?;
        if !valid_command_id(&definition.id.0) || !ids.insert(definition.id.0.clone()) {
            return Err("Invalid shortcut definition".to_owned());
        }
        if let Some(fixed) = &definition.fixed {
            if fixed.is_empty() || !definition.defaults.is_empty() {
                return Err("Invalid fixed shortcut definition".to_owned());
            }
            for binding in fixed {
                normalize_binding(binding, ShortcutPlatform::Windows)
                    .map_err(|_| "Invalid fixed shortcut binding".to_owned())?;
            }
        }
        for (profile, binding) in &definition.defaults {
            if !valid_profile(profile) {
                return Err("Invalid shortcut profile".to_owned());
            }
            normalize_binding(binding, ShortcutPlatform::Windows)
                .map_err(|_| "Invalid shortcut default".to_owned())?;
        }
        definitions.push(definition);
    }
    for runtime in [ShortcutRuntime::Desktop, ShortcutRuntime::Web] {
        for platform in [
            ShortcutPlatform::Macos,
            ShortcutPlatform::Windows,
            ShortcutPlatform::Linux,
        ] {
            let mut bindings: Vec<NormalizedBinding> = Vec::new();
            for entry in &definitions {
                let Some(binding) = resolve_shortcut_default(entry, runtime, platform) else {
                    continue;
                };
                let normalized = normalize_binding(binding, platform)
                    .map_err(|_| "Conflicting or reserved shortcut default".to_owned())?;
                if bindings
                    .iter()
                    .any(|other| overlapping_bindings(other, &normalized))
                    || binding_issue(&normalized, runtime, platform).is_some()
                {
                    return Err("Conflicting or reserved shortcut default".to_owned());
                }
                bindings.push(normalized);
            }
        }
    }
    Ok(definitions)
}

/// Convenience conversion used by the registry when publishing storage definitions.
pub fn definitions_from_parts(
    editable: impl IntoIterator<Item = (ShortcutCommandId, HashMap<String, ShortcutBinding>)>,
    fixed: impl IntoIterator<Item = (ShortcutCommandId, Vec<ShortcutBinding>)>,
) -> Vec<ShortcutDefinition> {
    editable
        .into_iter()
        .map(|(id, defaults)| ShortcutDefinition {
            id,
            defaults: defaults.into_iter().collect(),
            fixed: None,
        })
        .chain(
            fixed
                .into_iter()
                .map(|id| (id.0, id.1))
                .map(|(id, bindings)| ShortcutDefinition {
                    id,
                    defaults: BTreeMap::new(),
                    fixed: Some(bindings),
                }),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> ShortcutBinding {
        ShortcutBinding {
            code: "KeyK".into(),
            second_code: None,
            modifiers: vec![crate::shortcuts::binding::ShortcutModifier::Primary],
        }
    }

    fn definition(id: &str, binding: Option<ShortcutBinding>) -> ShortcutDefinition {
        let mut defaults = BTreeMap::new();
        if let Some(binding) = binding {
            defaults.insert(
                shortcut_profile(ShortcutRuntime::Desktop, ShortcutPlatform::Macos),
                binding,
            );
        }
        ShortcutDefinition {
            id: id.into(),
            defaults,
            fixed: None,
        }
    }

    #[test]
    fn conflicting_defaults_are_deterministic_and_symmetrical() {
        let rows = effective_shortcuts(
            &[
                definition("alpha.command", Some(binding())),
                definition("beta.command", Some(binding())),
            ],
            &ShortcutDocument::default(),
            ShortcutRuntime::Desktop,
            ShortcutPlatform::Macos,
        );
        assert_eq!(rows[0].conflicts, vec!["beta.command".into()]);
        assert_eq!(rows[1].conflicts, vec!["alpha.command".into()]);
    }

    #[test]
    fn modified_override_claims_a_binding_from_an_unmodified_default() {
        let document = edit_shortcut_document(
            &ShortcutDocument::default(),
            &ShortcutEdit::Set {
                id: "beta.command".into(),
                binding: Some(binding()),
            },
            ShortcutRuntime::Desktop,
            ShortcutPlatform::Macos,
        );
        let rows = effective_shortcuts(
            &[
                definition("alpha.command", Some(binding())),
                definition("beta.command", None),
            ],
            &document,
            ShortcutRuntime::Desktop,
            ShortcutPlatform::Macos,
        );
        assert_eq!(rows[0].conflicts, vec!["beta.command".into()]);
        assert!(rows[1].modified);
        assert!(rows[1].conflicts.is_empty());
    }
}
