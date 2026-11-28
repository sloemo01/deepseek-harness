//! Boot-free inspection of declared plugin Config schemas using profile module resolution.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/collect.ts`. The oracle
//! installs Node module-resolution interception, imports plugin modules, and
//! reads their live `Config` exports. The native port keeps every literal
//! inspection step in Rust — entry validation, include file loading, YAML/JSON
//! parsing, patch composition, cycle detection, and the target index — while
//! the JavaScript-facing step (importing a module and inspecting its exports)
//! sits behind the [`SchemaModuleImport`] boundary implemented by the bridge.
//! Plugin imports execute trusted code exactly as in the oracle; transform
//! callbacks and validators never run.

use super::document::build_config_schema_document;
use super::types::{
    CollectedConfigEntry, ConfigSchemaDiagnostic, ConfigSchemaEntryStatus, EntryTree,
    NativeConfigSchema,
};
use crate::units::u093a::patch::{apply_entry_patches, parse_patch_list};
use crate::units::u093a::profile::Profile;
use dsh_cordis::js_bridge::{JsBridgeError, is_js_expr, parse_entry_yaml};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What the module boundary learned about one imported plugin module.
#[derive(Debug, Clone, Default)]
pub struct PluginInspection {
    /// The serialized `Config` export, when the module carries one. A present
    /// value already passed the native Schemastery identity check in the
    /// importing runtime unless `native` is false.
    pub config: Option<Value>,
    /// Whether `config` passed the Schemastery marker check. A false value with
    /// a present config reproduces the oracle's `unsupported` status.
    pub native: bool,
    /// Loader tree carrier detection: group/include built-ins andEntryGroup
    /// implementors resolved against the tree's own native packages.
    pub carrier: PluginCarrier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginCarrier {
    /// Not a Loader tree carrier; child collection stops.
    #[default]
    None,
    Group,
    Include,
    /// The plugin carries the entry-group marker but matches neither native
    /// carrier; the oracle reports `unrecognized Loader tree carrier`.
    Unrecognized,
}

/// JavaScript-facing module import boundary. The bridge implementation imports
/// the plugin module through the same resolution the boot uses, unwraps its
/// exports, reads the `Config` export, and detects the group/include carriers —
/// without invoking validators, transforms, or lazy builders.
pub trait SchemaModuleImport: Send + Sync {
    /// Import `name` resolved from `base_url` and inspect its exports.
    fn import(&self, name: &str, base_url: &str) -> Result<PluginInspection, String>;
}

/// Include `path` resolution mirroring `include-filename.ts`: on Windows a
/// drive-letter path is a file path; every other path is a URL reference
/// resolved against the owning tree's base URL.
pub fn include_filename(path: &str, base_url: &str, windows: bool) -> Result<PathBuf, String> {
    let drive_letter = path.len() >= 3
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
        && (path.as_bytes()[2] == b'\\' || path.as_bytes()[2] == b'/');
    if windows && drive_letter {
        return Ok(PathBuf::from(path));
    }
    let base = url::Url::parse(base_url).map_err(|error| error.to_string())?;
    let resolved = base.join(path).map_err(|error| error.to_string())?;
    if resolved.scheme() != "file" {
        return Err(format!(
            "include path resolves to a non-file URL: {resolved}"
        ));
    }
    resolved
        .to_file_path()
        .map_err(|_| format!("include path is not a valid file URL: {resolved}"))
}

/// `pathToFileURL` for tree base URLs.
pub fn file_url(path: &Path) -> String {
    url::Url::from_file_path(path)
        .map(|url| url.to_string())
        .unwrap_or_else(|_| format!("file://{}", path.display()))
}

fn record(value: &Value) -> bool {
    value.is_object()
}

fn validate_metadata(row: &serde_json::Map<String, Value>) -> Result<(), String> {
    for key in ["id", "name"] {
        if let Some(value) = row.get(key) {
            if !value.is_string() {
                return Err(format!("{key} must be a literal string"));
            }
        }
    }
    if let Some(group) = row.get("group") {
        if !group.is_boolean() && !group.is_null() {
            return Err("group must be a literal boolean or null".to_owned());
        }
    }
    Ok(())
}

fn validate_entry(value: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    let Some(row) = value.as_object() else {
        return Err("each entry must be a mapping with a literal plugin name".to_owned());
    };
    if !row.get("name").is_some_and(Value::is_string) {
        return Err("each entry must be a mapping with a literal plugin name".to_owned());
    }
    validate_metadata(row)?;
    Ok(row)
}

fn entry_list(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(value) = value else {
        return Err("entry list config is missing".to_owned());
    };
    let Some(list) = value.as_array() else {
        return Err(
            "expected a literal entry list; config expressions are not evaluated".to_owned(),
        );
    };
    Ok(list.clone())
}

fn has_non_record_entry(rows: &[Value]) -> bool {
    rows.iter().any(|row| {
        !record(row)
            || (row.get("group").and_then(Value::as_bool) == Some(true)
                && row
                    .get("config")
                    .and_then(Value::as_array)
                    .is_some_and(|children| has_non_record_entry(children)))
    })
}

fn include_patches(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(list) = value.as_array() else {
        return Err(
            "include patches must be a literal patch list; config expressions are not evaluated"
                .to_owned(),
        );
    };
    for patch in list {
        if !record(patch) || is_js_expr(patch).is_some() {
            return Err(
                "include patches must be literal mappings; config expressions are not evaluated"
                    .to_owned(),
            );
        }
        validate_metadata(patch.as_object().expect("checked above"))?;
        if patch.get("insert").is_some() {
            entry_list(patch.get("insert"))?;
        }
    }
    Ok(list.clone())
}

/// A uniform `Error`-shaped walk failure; message strings mirror the oracle.
struct WalkError(String);

impl WalkError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

type WalkResult<T> = Result<T, WalkError>;

/// Generate JSON Schema from parsed entry rows and root-tree patches without
/// applying plugins or evaluating expressions.
///
/// * `profile` — prepared profile whose directory anchors root module and include resolution.
/// * `entries` — unvalidated rows from profile composition; malformed rows become
///   positioned diagnostics without losing siblings.
/// * `importer` — module import boundary backed by the profile's runtime resolution.
/// * `diagnostics` — existing composition diagnostics; copied into the returned catalog.
pub fn collect_config_schemas(
    profile: &Profile,
    entries: &[Value],
    importer: &dyn SchemaModuleImport,
    diagnostics: &[ConfigSchemaDiagnostic],
) -> Result<Value, String> {
    let mut result_entries: Vec<CollectedConfigEntry> = Vec::new();
    let mut result_diagnostics: Vec<ConfigSchemaDiagnostic> = diagnostics.to_vec();
    // Registered-row paths play the oracle's identity-keyed `byOptions` map.
    let mut registered: HashMap<String, usize> = HashMap::new();
    struct Walker<'a> {
        importer: &'a dyn SchemaModuleImport,
        entries: &'a mut Vec<CollectedConfigEntry>,
        diagnostics: &'a mut Vec<ConfigSchemaDiagnostic>,
        registered: &'a mut HashMap<String, usize>,
        ancestors: HashSet<PathBuf>,
    }

    impl Walker<'_> {
        fn report(&mut self, path: &str, error: impl Into<String>) {
            self.diagnostics.push(ConfigSchemaDiagnostic::error(
                Some(path.to_owned()),
                error.into(),
            ));
        }

        fn walk(&mut self, rows: &[Value], base_url: &str, prefix: &str) -> WalkResult<()> {
            for (index, value) in rows.iter().enumerate() {
                let path = format!("{prefix}/{index}");
                let identity = value.as_object();
                let id = identity
                    .and_then(|row| row.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let name = identity
                    .and_then(|row| row.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let entry = CollectedConfigEntry::new(path.clone(), id, name);
                self.entries.push(entry);
                let entry_index = self.entries.len() - 1;
                let row = match validate_entry(value) {
                    Ok(row) => row.clone(),
                    Err(failure) => {
                        self.entries[entry_index].entry.status = ConfigSchemaEntryStatus::Error;
                        self.report(&path, failure);
                        continue;
                    }
                };
                self.entries[entry_index].entry.status = ConfigSchemaEntryStatus::Absent;
                self.registered.insert(path.clone(), entry_index);

                let row_name = row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let mut inspection: Option<PluginInspection> = None;
                if row_name.starts_with("cordis:") {
                    let builtin = &row_name[7..];
                    match builtin {
                        "group" => {
                            inspection = Some(PluginInspection {
                                carrier: PluginCarrier::Group,
                                ..Default::default()
                            });
                        }
                        "include" => {
                            inspection = Some(PluginInspection {
                                carrier: PluginCarrier::Include,
                                ..Default::default()
                            });
                        }
                        _ => {
                            self.entries[entry_index].entry.status = ConfigSchemaEntryStatus::Error;
                            self.report(
                                &path,
                                format!(
                                    "unknown Cordis builtin {}",
                                    serde_json::to_string(&row_name).unwrap_or_default()
                                ),
                            );
                        }
                    }
                } else {
                    match self.importer.import(&row_name, base_url) {
                        Ok(found) => {
                            if let Some(config) = &found.config {
                                if !config.is_null() {
                                    if found.native {
                                        match serde_json::from_value::<NativeConfigSchema>(
                                            config.clone(),
                                        ) {
                                            Ok(native) => {
                                                self.entries[entry_index].entry.status =
                                                    ConfigSchemaEntryStatus::Schema;
                                                self.entries[entry_index].native = Some(native);
                                            }
                                            Err(_) => {
                                                self.entries[entry_index].entry.status =
                                                    ConfigSchemaEntryStatus::Unsupported;
                                                self.report(
                                                    &path,
                                                    "Config is not a native Schemastery schema",
                                                );
                                            }
                                        }
                                    } else {
                                        self.entries[entry_index].entry.status =
                                            ConfigSchemaEntryStatus::Unsupported;
                                        self.report(
                                            &path,
                                            "Config is not a native Schemastery schema",
                                        );
                                    }
                                }
                            }
                            inspection = Some(found);
                        }
                        Err(failure) => {
                            self.entries[entry_index].entry.status = ConfigSchemaEntryStatus::Error;
                            self.report(&path, failure);
                        }
                    }
                }
                // Carrier processing: failures are reported without losing siblings.
                let carrier_result: WalkResult<()> = (|| {
                    let Some(found) = inspection.as_ref() else {
                        return Ok(());
                    };
                    let kind = match found.carrier {
                        PluginCarrier::None => return Ok(()),
                        PluginCarrier::Group => EntryTree::Group,
                        PluginCarrier::Include => EntryTree::Include,
                        PluginCarrier::Unrecognized => {
                            return Err(WalkError::new(
                                "unrecognized Loader tree carrier; use cordis:group or cordis:include for native child collection",
                            ));
                        }
                    };
                    self.entries[entry_index].entry.tree = Some(kind);
                    // The Loader never initializes a disabled carrier unless
                    // group: true forces it, so a missing config declares no children.
                    let config = row.get("config");
                    let forced = row.get("group").and_then(Value::as_bool) == Some(true);
                    let disabled = row.get("disabled").and_then(Value::as_bool) == Some(true)
                        || row.get("disabled").and_then(is_js_expr).is_some();
                    if config.is_none() && !forced && disabled {
                        return Ok(());
                    }
                    if kind == EntryTree::Group {
                        let children = entry_list(config).map_err(WalkError::new)?;
                        self.walk(&children, base_url, &format!("{path}/config"))?;
                    } else {
                        self.walk_include(config, base_url, &path)?;
                    }
                    Ok(())
                })();
                if let Err(failure) = carrier_result {
                    self.report(&path, failure.0);
                }
            }
            Ok(())
        }

        fn walk_include(
            &mut self,
            config: Option<&Value>,
            base_url: &str,
            path: &str,
        ) -> WalkResult<()> {
            let Some(config) = config else {
                return Err(WalkError::new("include config is missing"));
            };
            if !record(config) || is_js_expr(config).is_some() {
                return Err(WalkError::new(
                    "include config must be literal; config expressions are not evaluated",
                ));
            }
            let Some(include_path) = config.get("path").and_then(Value::as_str) else {
                return Err(WalkError::new(
                    "include path must be literal; config expressions are not evaluated",
                ));
            };
            let windows = cfg!(windows);
            let filename =
                include_filename(include_path, base_url, windows).map_err(WalkError::new)?;
            let extension = filename
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| format!(".{ext}"))
                .unwrap_or_default();
            if ![".json", ".yaml", ".yml"].contains(&extension.as_str()) {
                return Err(WalkError::new(format!(
                    "include extension {} is not supported",
                    serde_json::to_string(&extension).unwrap_or_default()
                )));
            }
            let canonical = std::fs::canonicalize(&filename).unwrap_or_else(|_| filename.clone());
            if self.ancestors.contains(&canonical) {
                return Err(WalkError::new(format!(
                    "include cycle at {}",
                    filename.display()
                )));
            }
            let content = match std::fs::read_to_string(&filename) {
                Ok(content) => Some(content),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(WalkError::new(error.to_string())),
            };
            let source: Value = match content {
                Some(content) => {
                    let parsed = if extension == ".json" {
                        serde_json::from_str(&content).map_err(|_error| {
                            // Parser messages can quote configuration values;
                            // retain only the file, as the oracle does.
                            WalkError::new(format!("invalid JSON include {}", filename.display()))
                        })
                    } else {
                        parse_entry_yaml(&content)
                            .map_err(|error| WalkError::from_yaml(&error, &filename))
                            .and_then(|value| {
                                // An empty document parses to no value; entry-list
                                // validation reports it exactly like a missing list.
                                value.ok_or_else(|| WalkError::new("entry list config is missing"))
                            })
                    };
                    match parsed {
                        Ok(source) => source,
                        Err(failure) => return Err(failure),
                    }
                }
                None => {
                    // A present initial is the source even when null; only an
                    // absent key reports the missing file.
                    match config.get("initial") {
                        Some(initial) => initial.clone(),
                        None => {
                            return Err(WalkError::new(format!(
                                "include file not found: {}",
                                filename.display()
                            )));
                        }
                    }
                }
            };
            let patches = include_patches(config.get("patches")).map_err(WalkError::new)?;
            let rows = entry_list(Some(&source)).map_err(WalkError::new)?;
            // Include rejects the whole file when any entry, including a group
            // child, is not a mapping.
            if has_non_record_entry(&rows) {
                return Err(WalkError::new(format!(
                    "include {} has an entry that is not a mapping; child declarations are unavailable",
                    filename.display()
                )));
            }
            // Literal patches over literal rows cannot fail composition in the
            // native port; the oracle's catch covers structuredClone failures
            // that JSON-only inputs cannot produce.
            let (application, warnings) = apply_entry_patches(&rows, &patches);
            for warning in warnings {
                self.diagnostics.push(ConfigSchemaDiagnostic::warning(
                    Some(path.to_owned()),
                    warning,
                ));
            }
            let children = application.data;
            self.ancestors.insert(canonical.clone());
            // `new URL('.', pathToFileURL(filename))`: the include file's
            // directory becomes the child tree's base URL.
            let child_base = url::Url::parse(&file_url(&filename))
                .and_then(|base| base.join("."))
                .map(|url| url.to_string())
                .unwrap_or_else(|_| file_url(&filename));
            let result = self.walk(&children, &child_base, &format!("{path}/include"));
            self.ancestors.remove(&canonical);
            result?;
            Ok(())
        }
    }

    impl WalkError {
        fn from_yaml(error: &JsBridgeError, filename: &Path) -> Self {
            let at = match error {
                JsBridgeError::YamlParse {
                    location: Some(location),
                    ..
                } => format!(" at line {}, column {}", location.line, location.column),
                _ => String::new(),
            };
            WalkError::new(format!("invalid YAML include {}{at}", filename.display()))
        }
    }

    let base_url = file_url(&profile.dir.join("cordis.yml"));
    {
        let mut walker = Walker {
            importer,
            entries: &mut result_entries,
            diagnostics: &mut result_diagnostics,
            registered: &mut registered,
            ancestors: HashSet::new(),
        };
        // Walk failures at the root are composition errors; the oracle only
        // throws for resolution-installation failures, so root walking always
        // completes through per-row diagnostics.
        let _ = walker.walk(entries, &base_url, "");
    }

    // Last-id-wins patch targets from the root tree's patch index, excluding
    // include descendants. Rows are tracked by tree position.
    let mut targets: BTreeMap<String, String> = BTreeMap::new();
    fn index_targets(
        rows: &[Value],
        prefix: &str,
        registered: &HashMap<String, usize>,
        entries: &[CollectedConfigEntry],
        targets: &mut BTreeMap<String, String>,
    ) {
        for (index, row) in rows.iter().enumerate() {
            let path = format!("{prefix}/{index}");
            let Some(object) = row.as_object() else {
                continue;
            };
            if let Some(id) = object.get("id").and_then(Value::as_str) {
                if !id.is_empty() {
                    if registered.contains_key(&path) {
                        targets.insert(id.to_owned(), path.clone());
                    } else {
                        targets.remove(id);
                    }
                }
            }
            if object.get("group").and_then(Value::as_bool) == Some(true) {
                if let Some(children) = object.get("config").and_then(Value::as_array) {
                    index_targets(
                        children,
                        &format!("{path}/config"),
                        registered,
                        entries,
                        targets,
                    );
                }
            }
        }
    }
    index_targets(entries, "", &registered, &result_entries, &mut targets);

    Ok(build_config_schema_document(
        &profile.name,
        &result_entries,
        &targets,
        &result_diagnostics,
    ))
}

/// Re-export the patch-list parser for include-adjacent consumers.
pub fn parse_include_patch_list(
    bin_name: &str,
    path: &Path,
    content: &str,
) -> Result<Vec<Value>, String> {
    parse_patch_list(bin_name, path, content, "patches")
}
