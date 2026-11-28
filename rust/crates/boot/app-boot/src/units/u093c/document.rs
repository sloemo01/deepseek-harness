//! Compose Loader entry/patch structure and discovered plugin input schemas
//! into one JSON Schema document.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/document.ts`. The oracle
//! keys patch targets and deduplicated projections by JavaScript object
//! identity; the native implementation keys them by the collected entry's tree
//! position, which is the serialized graph's identity.

use super::projector::{AcceptsMissing, ConfigProjector, loader_expression_schema};
use super::types::{
    CollectedConfigEntry, ConfigSchemaDiagnostic, ConfigSchemaEntry, ConfigSchemaEntryStatus,
    DiagnosticLevel, EntryTree,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn ref_schema(name: &str) -> Value {
    json!({ "$ref": format!("#/$defs/{name}") })
}

fn metadata() -> Value {
    json!({
        "id": { "type": "string", "description": "Entry id. Loader generates an id when an entry omits it; patches use the configured id." },
        "name": { "type": "string", "description": "Plugin module specifier. Inserted relative plugin paths are anchored beside their patch file." },
        "config": {},
        "group": { "type": ["boolean", "null"], "description": "Allows patch indexing and insertion into an entry-list config, which a group: true entry requires; does not select the plugin implementation." },
        "disabled": { "anyOf": [{ "type": ["boolean", "null"] }, { "$ref": "#/$defs/loaderExpression" }], "description": "Boolean or !!js expression. The Loader coerces other truthy values as disabled; this schema rejects them." },
        "inject": { "anyOf": [{ "type": "array", "items": { "type": "string" } }, { "type": "object" }, { "type": "null" }] },
        "intercept": { "type": ["object", "null"] },
        "isolate": { "type": ["object", "null"], "additionalProperties": { "anyOf": [{ "const": true }, { "type": "string" }] } },
    })
}

fn patch_structure() -> Value {
    json!({
        "type": "object",
        "allOf": [{ "$ref": "#/$defs/entryMetadata" }],
        "properties": { "insert": { "$ref": "#/$defs/entryList" } },
        "description": "An insert appends entries, optionally inside the group identified by id. Other patches replace supplied fields; config is replaced wholesale, not deep-merged. A truthy name asserts the existing plugin name rather than renaming it. Unknown targets and non-insert patches without a nonempty id are warned and skipped.",
    })
}

/// Build a schema for the composed entry list and a separately addressable
/// root-tree patch list. Unknown plugin names remain open; only collected
/// schemas supply plugin-specific constraints.
///
/// * `profile` — selected profile name.
/// * `collected` — declarations discovered without mounting plugins, including include descendants.
/// * `targets` — last-id-wins patch targets from the root tree's patch index,
///   keyed by id to the collected entry's position path, excluding include descendants.
/// * `initial_diagnostics` — composition and import diagnostics already collected.
pub fn build_config_schema_document(
    profile: &str,
    collected: &[CollectedConfigEntry],
    targets: &BTreeMap<String, String>,
    initial_diagnostics: &[ConfigSchemaDiagnostic],
) -> Value {
    let projector = ConfigProjector::new();
    let mut diagnostics: Vec<ConfigSchemaDiagnostic> = initial_diagnostics.to_vec();
    let mut definitions: BTreeMap<String, Value> = BTreeMap::new();
    definitions.insert("loaderExpression".into(), loader_expression_schema());
    definitions.insert(
        "entryMetadata".into(),
        json!({ "type": "object", "properties": metadata() }),
    );
    definitions.insert(
        "entryList".into(),
        json!({ "type": "array", "items": { "$ref": "#/$defs/entry" } }),
    );
    definitions.insert(
        "patchList".into(),
        json!({ "type": "array", "items": { "$ref": "#/$defs/patch" } }),
    );
    definitions.insert(
        "unknownConfig".into(),
        json!({ "$comment": "No projected Config schema is available; this is unknown configuration, not a prohibition on fields." }),
    );
    definitions.insert("includeConfig".to_string(), json!({
        "type": "object", "required": ["path"],
        "properties": {
            "path": { "type": "string", "description": "YAML/JSON filename resolved relative to the owning Loader tree. This field is literal, not a !!js expression." },
            "initial": { "$ref": "#/$defs/entryList" },
            "patches": { "type": "array", "items": { "$ref": "#/$defs/includePatch" } },
            "enableLogs": { "type": "boolean" },
        },
        "description": "Native Include configuration stays literal. initial is used only when the file is absent. Included files have their own module-resolution base and patch target index.",
    }));
    definitions.insert("includePatch".into(), patch_structure());

    let mut entries: Vec<ConfigSchemaEntry> = Vec::new();
    // Position path → output index, playing the oracle's identity-keyed map.
    let mut output_by_path: HashMap<String, usize> = HashMap::new();
    // Serialized native graphs cannot share subtrees, so the oracle's
    // identity-deduplicated projection cache degenerates to one projection per
    // entry; the size-ordered naming scheme is preserved.
    let mut projection_count = 0usize;
    let trees: BTreeSet<String> = BTreeSet::from([
        "#/$defs/entryList".to_owned(),
        "#/$defs/includeConfig".to_owned(),
    ]);
    let mut required_configs: BTreeSet<String> = trees.clone();
    let mut names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    names.insert(
        "cordis:group".into(),
        BTreeSet::from(["#/$defs/entryList".to_owned()]),
    );
    names.insert(
        "cordis:include".into(),
        BTreeSet::from(["#/$defs/includeConfig".to_owned()]),
    );

    for entry in collected {
        let mut output = entry.entry.clone();
        if entry.entry.tree.is_some() {
            output.config_ref = Some(
                if entry.entry.tree == Some(EntryTree::Group) {
                    "#/$defs/entryList"
                } else {
                    "#/$defs/includeConfig"
                }
                .to_owned(),
            );
        } else if let Some(native) = &entry.native {
            // The oracle names projections by the dedup map size; failed
            // projections do not consume a name.
            let name = format!("config{projection_count}");
            match projector.project(native, &name) {
                Ok(result) => {
                    projection_count += 1;
                    definitions.insert(name.clone(), result.schema.clone());
                    for (key, value) in &result.definitions {
                        definitions.insert(key.clone(), value.clone());
                    }
                    let reference = format!("#/$defs/{name}");
                    output.config_ref = Some(reference.clone());
                    output.status = if result.limitations.is_empty() {
                        ConfigSchemaEntryStatus::Schema
                    } else {
                        ConfigSchemaEntryStatus::Partial
                    };
                    if result.accepts_missing == AcceptsMissing::No {
                        required_configs.insert(reference);
                    }
                    for message in &result.limitations {
                        diagnostics.push(ConfigSchemaDiagnostic::warning(
                            Some(entry.entry.path.clone()),
                            message.clone(),
                        ));
                    }
                }
                Err(failure) => {
                    output.status = ConfigSchemaEntryStatus::Error;
                    diagnostics.push(ConfigSchemaDiagnostic::error(
                        Some(entry.entry.path.clone()),
                        failure.to_string(),
                    ));
                }
            }
        }
        if output.config_ref.is_none() {
            output.config_ref = Some("#/$defs/unknownConfig".to_owned());
        }
        output_by_path.insert(output.path.clone(), entries.len());
        if let Some(name) = &output.name {
            names.entry(name.clone()).or_default().insert(
                output
                    .config_ref
                    .clone()
                    .expect("config_ref assigned above"),
            );
        }
        entries.push(output);
    }

    // The Loader never initializes a disabled row unless group: true forces it,
    // so its required config may be omitted.
    let dormant = json!({
        "properties": {
            "disabled": { "anyOf": [{ "const": true }, { "$ref": "#/$defs/loaderExpression" }] },
            "group": { "not": { "const": true } },
        },
        "required": ["disabled"],
    });
    let mut entry_rules: Vec<Value> = Vec::new();
    for (name, choices) in &names {
        let any_of: Vec<Value> = choices
            .iter()
            .map(|reference| json!({ "$ref": reference }))
            .collect();
        let validated = json!({
            "properties": {
                "config": { "anyOf": any_of },
            },
        });
        let mut then = validated.clone();
        if choices
            .iter()
            .all(|reference| required_configs.contains(reference))
        {
            then = json!({
                "if": dormant,
                "else": {
                    "properties": validated["properties"].clone(),
                    "required": ["config"],
                },
            });
            // A dormant carrier never creates its children, so their declarations are not validated either.
            if !choices.iter().all(|reference| trees.contains(reference)) {
                then["then"] = validated.clone();
            }
        }
        entry_rules.push(json!({
            "if": { "properties": { "name": { "const": name } }, "required": ["name"] },
            "then": then,
        }));
        if choices.len() > 1 {
            diagnostics.push(ConfigSchemaDiagnostic::warning(
                None,
                format!(
                    "Plugin {} has multiple collected schemas; entry validation accepts their union because module resolution depends on the owning tree.",
                    serde_json::to_string(name).unwrap_or_default()
                ),
            ));
        }
    }
    // The Loader rejects a group entry without an entry-list config, disabled or not.
    let group_rule = json!({
        "if": { "properties": { "group": { "const": true } }, "required": ["group"] },
        "then": { "properties": { "config": { "$ref": "#/$defs/entryList" } }, "required": ["config"] },
    });
    let mut entry_all_of = vec![json!({ "$ref": "#/$defs/entryMetadata" }), group_rule];
    entry_all_of.extend(entry_rules);
    definitions.insert("entry".into(), json!({
        "type": "object", "required": ["name"],
        "allOf": entry_all_of,
        "description": "Loader entry. Unknown metadata and plugin names are accepted; plugin-specific validation is available only for the names collected in this profile. Distinct resolutions of one name use a union of their schemas.",
    }));

    let mut patch_rules: Vec<Value> = Vec::new();
    for (id, target_path) in targets {
        let Some(index) = output_by_path.get(target_path) else {
            continue;
        };
        let target = &entries[*index];
        let Some(target_name) = &target.name else {
            continue;
        };
        let config_ref = target
            .config_ref
            .clone()
            .unwrap_or_else(|| "#/$defs/unknownConfig".to_owned());
        patch_rules.push(json!({
            "if": {
                "required": ["id"],
                "properties": { "id": { "const": id } },
                "allOf": [
                    { "not": { "required": ["insert"] } },
                    { "anyOf": [
                        { "not": { "required": ["name"] } },
                        { "properties": { "name": { "enum": ["", target_name] } } },
                    ] },
                ],
            },
            "then": { "properties": { "config": { "$ref": config_ref } } },
        }));
    }
    let mut patch = patch_structure();
    {
        let mut all_of = vec![json!({ "$ref": "#/$defs/entryMetadata" })];
        all_of.extend(patch_rules);
        patch["allOf"] = Value::Array(all_of);
    }
    definitions.insert("patch".into(), patch);

    let positions: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.path.clone(), index))
        .collect();
    diagnostics.sort_by_key(|item| {
        positions
            .get(item.path.as_deref().unwrap_or(""))
            .copied()
            .map(|index| index as i64)
            .unwrap_or(-1)
    });

    let complete = !diagnostics
        .iter()
        .any(|item| item.level == DiagnosticLevel::Error)
        && !entries.iter().any(|entry| {
            matches!(
                entry.status,
                ConfigSchemaEntryStatus::Partial
                    | ConfigSchemaEntryStatus::Unsupported
                    | ConfigSchemaEntryStatus::Error
            )
        })
        && !names.values().any(|choices| choices.len() > 1);

    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": format!("Cordis configuration for profile {profile}"),
        "description": "Describes the parsed entry-list YAML printed by --dump-config. Use $defs.patchList for a profile/home/CLI overlay. Parse !!js with the Cordis entry-list YAML dialect. Expression results, service dependencies, plugin startup checks, and sequence-dependent patch targets still require runtime validation.",
        "$comment": "Bundle, profile, home, and CLI layers apply in that order. A patch config replaces the whole config. JSON Schema defaults are annotations; Schemastery validates a fallback on null/omission unless required rejects it first. Schemastery unions select the first successful branch. Root patch id constraints describe the current index, not ids introduced or changed by earlier patches. Include-local patches have a separate index. Relative plugin insertions require their source patch directory; this document does not infer future overlay locations.",
        "type": "array",
        "items": { "$ref": "#/$defs/entry" },
        "$defs": Value::Object(definitions.into_iter().collect()),
        "x-cordis": {
            "profile": profile,
            "complete": complete,
            "entries": entries,
            "diagnostics": diagnostics,
            "patchSchema": "#/$defs/patchList",
        },
    })
}

/// Helper mirroring the oracle's `$ref` shorthand for tests and consumers.
pub fn definition_reference(name: &str) -> Value {
    ref_schema(name)
}
