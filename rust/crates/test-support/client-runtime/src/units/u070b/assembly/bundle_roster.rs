//! Browser roster composition from bundle patch files.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::yaml_rust2::{Yaml, YamlLoader};
use serde_json::{Map, Value, json};

use super::roster::{ClientRoster, ClientRosterRow};

/// The `web` profile's bundle layers, in application order.
pub const WEB_PROFILE_BUNDLES: &[&str] = &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"];

const JS_PREFIX: &str = "\u{1}dsh-js-expr\u{1}";

#[derive(Clone, Debug)]
struct BundleLayer {
    manifest_path: PathBuf,
    patches: Vec<Value>,
}

/// Compose the browser roster of `bundles`, applied in order.
///
/// `anchor` is a manifest path or a file/directory used for Node-style package
/// resolution. `profile_name` supplies the profile-context part of the Loader's
/// trusted disabled-expression environment (`Some("web")`, `Some("desktop")`,
/// or `None` for no profile context).
pub fn bundle_roster(
    bundles: &[&str],
    anchor: impl AsRef<Path>,
    profile_name: Option<&str>,
) -> Result<ClientRoster, String> {
    let layers = bundles
        .iter()
        .map(|name| read_layer(name, anchor.as_ref()))
        .collect::<Result<Vec<_>, _>>()?;
    let entries = apply_entry_patches(
        Vec::new(),
        &layers
            .iter()
            .flat_map(|layer| layer.patches.clone())
            .collect::<Vec<_>>(),
    )?;
    let anchors = layers
        .iter()
        .map(|layer| layer.manifest_path.clone())
        .collect::<Vec<_>>();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for flat in flatten_groups(&entries, Vec::new()) {
        let Some(name) = exact_package_specifier(flat.entry.get("name")) else {
            continue;
        };
        if flat
            .disabled
            .iter()
            .any(|value| value.as_bool() == Some(true))
            || seen.contains(&name)
        {
            continue;
        }
        if flat
            .disabled
            .iter()
            .filter_map(js_expr)
            .any(|expression| evaluate_disabled_expression(expression, profile_name))
        {
            continue;
        }
        seen.insert(name.clone());
        let Some(manifest_path) = locate_manifest(&anchors, &name) else {
            return Err(format!(
                "client-test-runtime: cannot resolve plugin package {name} from {}",
                bundles.join(", ")
            ));
        };
        let manifest = read_manifest(&manifest_path)?;
        if manifest.get("name").and_then(Value::as_str) != Some(name.as_str()) {
            return Err(format!(
                "client-test-runtime: {} names {}, expected {name}",
                manifest_path.display(),
                serde_json::to_string(&manifest.get("name").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default()
            ));
        }
        let Some(declaration) = manifest.get("dsh").and_then(|dsh| dsh.get("client")) else {
            continue;
        };
        if declaration.get("platform").and_then(Value::as_str) != Some("web") {
            continue;
        }
        if flat
            .disabled
            .iter()
            .any(|value| !value.is_null() && !value.is_boolean() && js_expr(value).is_none())
        {
            return Err(format!(
                "client-test-runtime: browser row {name} has a `disabled` value this reader cannot evaluate (a !!js expression)"
            ));
        }
        rows.push(ClientRosterRow {
            name,
            inject: declaration
                .get("inject")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            immediately: declaration.get("immediately").and_then(Value::as_bool) == Some(true),
        });
    }
    ClientRoster::of(rows)
}

fn read_layer(bundle: &str, anchor: &Path) -> Result<BundleLayer, String> {
    let manifest_path = locate_manifest(&[anchor.to_path_buf()], bundle).ok_or_else(|| {
        format!(
            "client-test-runtime: cannot resolve bundle {bundle} from {}",
            anchor.display()
        )
    })?;
    let manifest = read_manifest(&manifest_path)?;
    let declared = manifest
        .get("dsh")
        .and_then(|dsh| dsh.get("bundle"))
        .and_then(|bundle| bundle.get("patch"))
        .cloned();
    let files = match declared {
        Some(Value::String(file)) => vec![file],
        Some(Value::Array(files)) if files.iter().all(Value::is_string) => files
            .into_iter()
            .filter_map(|file| file.as_str().map(str::to_string))
            .collect(),
        _ => {
            return Err(format!(
                "client-test-runtime: bundle {bundle} declares no dsh.bundle.patch file list in {}",
                manifest_path.display()
            ));
        }
    };
    let mut patches = Vec::new();
    for patch in files {
        let file = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(patch);
        let content = fs::read_to_string(&file).map_err(|error| {
            format!(
                "client-test-runtime: cannot read {}: {error}",
                file.display()
            )
        })?;
        let parsed = parse_entry_yaml(&content).map_err(|error| {
            format!(
                "client-test-runtime: cannot parse {}: {error}",
                file.display()
            )
        })?;
        let Value::Array(list) = parsed else {
            return Err(format!(
                "client-test-runtime: {} must be a top-level list of patches",
                file.display()
            ));
        };
        patches.extend(list);
    }
    Ok(BundleLayer {
        manifest_path,
        patches,
    })
}

fn read_manifest(path: &Path) -> Result<Value, String> {
    let content = fs::read_to_string(path).map_err(|error| {
        format!(
            "client-test-runtime: cannot read {}: {error}",
            path.display()
        )
    })?;
    serde_json::from_str(&content).map_err(|error| {
        format!(
            "client-test-runtime: cannot parse {}: {error}",
            path.display()
        )
    })
}

/// Rows in Loader order with groups descended and inherited disable conditions.
#[derive(Clone, Debug)]
struct FlatEntry {
    entry: Value,
    disabled: Vec<Value>,
}

fn flatten_groups(entries: &[Value], inherited: Vec<Value>) -> Vec<FlatEntry> {
    let mut rows = Vec::new();
    for entry in entries {
        let mut disabled = inherited.clone();
        disabled.push(entry.get("disabled").cloned().unwrap_or(Value::Null));
        if entry.get("group").and_then(Value::as_bool) == Some(true)
            && let Some(children) = entry.get("config").and_then(Value::as_array)
        {
            rows.extend(flatten_groups(children, disabled));
            continue;
        }
        rows.push(FlatEntry {
            entry: entry.clone(),
            disabled,
        });
    }
    rows
}

/// Include-plugin patch composition, ported for the entry shapes used by
/// bundles: inserts append whole rows, and non-insert patches replace complete
/// top-level keys on their target row.
fn apply_entry_patches(data: Vec<Value>, patches: &[Value]) -> Result<Vec<Value>, String> {
    let mut data = data;
    for patch in patches {
        let id = patch.get("id").and_then(Value::as_str).map(str::to_string);
        if let Some(insert) = patch.get("insert").and_then(Value::as_array) {
            if let Some(id) = &id {
                let Some(target) = data
                    .iter_mut()
                    .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
                else {
                    return Err(format!(
                        "client-test-runtime: bundle patch patch insert: entry {}",
                        json!(id)
                    ));
                };
                if target.get("group").and_then(Value::as_bool) != Some(true) {
                    return Err(format!(
                        "client-test-runtime: bundle patch patch insert: entry {} is not a group",
                        json!(id)
                    ));
                }
                if !target.get("config").is_some_and(Value::is_array) {
                    target["config"] = json!([]);
                }
                target["config"]
                    .as_array_mut()
                    .expect("config array")
                    .extend(insert.clone());
            } else {
                data.extend(insert.clone());
            }
            continue;
        }
        let Some(id) = id else {
            return Err(
                "client-test-runtime: bundle patch patch: id is required for non-insert patches"
                    .into(),
            );
        };
        let Some(target) = data
            .iter_mut()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id.as_str()))
        else {
            return Err(format!(
                "client-test-runtime: bundle patch patch: entry {} not found",
                json!(id)
            ));
        };
        if let Some(expected) = patch.get("name").and_then(Value::as_str)
            && target.get("name").and_then(Value::as_str) != Some(expected)
        {
            return Err(format!(
                "client-test-runtime: bundle patch patch: name mismatch for {} (expected {}, got {}), skipping",
                json!(id),
                json!(target.get("name").cloned().unwrap_or(Value::Null)),
                json!(expected)
            ));
        }
        if let Some(object) = patch.as_object() {
            for (key, value) in object {
                if !matches!(key.as_str(), "id" | "insert" | "name") {
                    target[key.clone()] = value.clone();
                }
            }
        }
    }
    Ok(data)
}

fn exact_package_specifier(value: Option<&Value>) -> Option<String> {
    let name = value?.as_str()?;
    if name.starts_with('@') {
        let mut parts = name.split('/');
        let scope = parts.next()?;
        let package = parts.next()?;
        if parts.next().is_none() && !scope.is_empty() && !package.is_empty() {
            return Some(name.to_string());
        }
        return None;
    }
    if !name.contains('/') && !name.is_empty() {
        Some(name.to_string())
    } else {
        None
    }
}

/// Prefer an anchor manifest with the requested package name, then search
/// dependencies by depth and anchor order. Real paths preserve linked bundle dependency roots.
fn locate_manifest(anchors: &[PathBuf], name: &str) -> Option<PathBuf> {
    for anchor in anchors {
        if anchor.file_name().and_then(|name| name.to_str()) == Some("package.json")
            && read_manifest(anchor)
                .ok()?
                .get("name")
                .and_then(Value::as_str)
                == Some(name)
        {
            return fs::canonicalize(anchor).ok();
        }
    }
    let searches = anchors
        .iter()
        .map(|anchor| node_resolution_dirs(anchor))
        .collect::<Vec<_>>();
    let depth = searches.iter().map(Vec::len).max().unwrap_or(0);
    for depth in 0..depth {
        for search in &searches {
            let Some(directory) = search.get(depth) else {
                continue;
            };
            let candidate = directory.join(name).join("package.json");
            if candidate.exists() {
                return fs::canonicalize(&candidate).ok().or(Some(candidate));
            }
        }
    }
    None
}

fn node_resolution_dirs(anchor: &Path) -> Vec<PathBuf> {
    let mut directory = if anchor.is_dir() {
        anchor.to_path_buf()
    } else {
        anchor
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    };
    let mut output = Vec::new();
    loop {
        output.push(directory.join("node_modules"));
        if !directory.pop() {
            break;
        }
    }
    output
}

/// Parse Include-dialect YAML into JSON-compatible values. `!!js` scalars are
/// preserved as `{ "__jsExpr": source }` objects, matching the Loader parser.
pub fn parse_entry_yaml(content: &str) -> Result<Value, String> {
    let encoded = encode_js_scalars(content);
    let documents = YamlLoader::load_from_str(&encoded).map_err(|error| error.to_string())?;
    let Some(document) = documents.first() else {
        return Ok(Value::Null);
    };
    Ok(yaml_to_json(document))
}

fn encode_js_scalars(content: &str) -> String {
    let mut output = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(position) = rest.find("!!js") {
        output.push_str(&rest[..position]);
        rest = &rest[position + 4..];
        let whitespace = rest.len() - rest.trim_start().len();
        output.push_str(&rest[..whitespace]);
        rest = &rest[whitespace..];
        let (expression, consumed) = read_yaml_scalar(rest);
        rest = &rest[consumed..];
        let encoded = format!("{JS_PREFIX}{expression}");
        output.push_str(&serde_json::to_string(&encoded).expect("string serialization"));
    }
    output.push_str(rest);
    output
}

fn read_yaml_scalar(input: &str) -> (String, usize) {
    if let Some(input) = input.strip_prefix('"') {
        let mut expression = String::new();
        let mut escaped = false;
        for (index, ch) in input.char_indices() {
            if escaped {
                expression.push(match ch {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return (expression, index + 2);
            } else {
                expression.push(ch);
            }
        }
        return (expression, input.len() + 1);
    }
    if let Some(input) = input.strip_prefix('\'') {
        let end = input.find('\'').unwrap_or(input.len());
        return (input[..end].replace("''", "'"), end + 2);
    }
    let end = input
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace() || *ch == '#')
        .map(|(index, _)| index)
        .unwrap_or(input.len());
    (input[..end].to_string(), end)
}

fn yaml_to_json(yaml: &Yaml) -> Value {
    match yaml {
        Yaml::Real(value) => value
            .parse::<f64>()
            .map_or(Value::Null, |number| json!(number)),
        Yaml::Integer(value) => json!(*value),
        Yaml::String(value) => {
            if let Some(expression) = value.strip_prefix(JS_PREFIX) {
                json!({ "__jsExpr": expression })
            } else {
                json!(value)
            }
        }
        Yaml::Boolean(value) => json!(*value),
        Yaml::Array(values) => Value::Array(values.iter().map(yaml_to_json).collect()),
        Yaml::Hash(values) => {
            let mut object = Map::new();
            for (key, value) in values {
                let key = match key {
                    Yaml::String(key) => key.clone(),
                    other => return yaml_to_json(other),
                };
                object.insert(key, yaml_to_json(value));
            }
            Value::Object(object)
        }
        Yaml::Alias(_) | Yaml::Null | Yaml::BadValue => Value::Null,
    }
}

fn js_expr(value: &Value) -> Option<&str> {
    value.get("__jsExpr").and_then(Value::as_str)
}

/// Evaluate the trusted disabled expressions used by shipped web/desktop
/// bundles. Unsupported expressions conservatively evaluate false here; the
/// unevaluated-expression check still rejects them for browser rows.
fn evaluate_disabled_expression(expression: &str, profile_name: Option<&str>) -> bool {
    let normalized = expression.split_whitespace().collect::<String>();
    if normalized == "!ctx.get('profileContext')" {
        return profile_name.is_none();
    }
    if normalized == "ctx.get('profileContext')?.name!=='desktop'" {
        return profile_name != Some("desktop");
    }
    if normalized == "ctx.get('profileContext')?.name!=='desktop'||!process.env.DSH_PRIMARY_RUNTIME"
    {
        return profile_name != Some("desktop")
            || std::env::var_os("DSH_PRIMARY_RUNTIME").is_none();
    }
    if normalized == "process.platform==='win32'" {
        return cfg!(windows);
    }
    if normalized == "process.platform!=='win32'" {
        return !cfg!(windows);
    }
    false
}

/// Fill the include plugin's `%C` placeholders with JSON values.
pub fn describe(message: &str, args: &[Value]) -> String {
    let mut index = 0;
    let mut output = String::new();
    let mut rest = message;
    while let Some(position) = rest.find("%C") {
        output.push_str(&rest[..position]);
        output.push_str(
            &serde_json::to_string(args.get(index).unwrap_or(&Value::Null)).unwrap_or_default(),
        );
        index += 1;
        rest = &rest[position + 2..];
    }
    output.push_str(rest);
    output
}

/// Compute the real web-profile roster beneath a checkout/package installation root.
pub fn web_app(root: impl AsRef<Path>) -> Result<ClientRoster, String> {
    bundle_roster(WEB_PROFILE_BUNDLES, root.as_ref(), Some("web"))
}
