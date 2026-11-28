//! Browser-roster composition from bundle patch files, mirroring the launcher's
//! include/Loader semantics without copying bundle contents.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::{Map, Value as JsonValue, json};

use super::roster::{ClientRoster, ClientRosterRow};

/// The `web` profile's bundle layers, in the order `dsh --profile web` applies them.
pub const WEB_PROFILE_BUNDLES: &[&str] = &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"];

/// Evaluation scope for trusted `disabled` expressions.
pub trait DisabledContext {
    fn get(&self, name: &str) -> Option<JsonValue>;
}

impl DisabledContext for HashMap<String, JsonValue> {
    fn get(&self, name: &str) -> Option<JsonValue> {
        self.get(name).cloned()
    }
}

/// The profile scope used by the web profile: one `profileContext` object.
pub fn profile_context(name: &str) -> HashMap<String, JsonValue> {
    HashMap::from([("profileContext".to_owned(), json!({ "name": name }))])
}

#[derive(Debug)]
struct BundleLayer {
    manifest_path: PathBuf,
    patches: Vec<JsonValue>,
}

/// Compose the browser roster of `bundles`, applied in order.
pub fn bundle_roster(
    bundles: &[impl AsRef<str>],
    anchor: impl AsRef<Path>,
    disabled_context: Option<&dyn DisabledContext>,
) -> Result<ClientRoster, String> {
    let layers = bundles
        .iter()
        .map(|name| read_layer(name.as_ref(), anchor.as_ref()))
        .collect::<Result<Vec<_>, _>>()?;
    let patches: Vec<JsonValue> = layers
        .iter()
        .flat_map(|layer| layer.patches.iter().cloned())
        .collect();
    let entries = apply_entry_patches(Vec::new(), &patches)
        .map_err(|warning| format!("client-test-runtime: bundle patch {warning}"))?;
    let anchors: Vec<PathBuf> = layers
        .iter()
        .map(|layer| layer.manifest_path.clone())
        .collect();
    let mut rows = Vec::<ClientRosterRow>::new();
    let mut seen = HashSet::<String>::new();
    for flat in flatten_groups(&entries, Vec::new()) {
        let Some(name_value) = flat.entry.get("name").and_then(JsonValue::as_str) else {
            continue;
        };
        let Some(name) = exact_package_specifier(name_value).map(str::to_owned) else {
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
        if let Some(context) = disabled_context {
            let mut expression_disabled = false;
            for value in &flat.disabled {
                if let Some(expr) = super::yaml_dialect::is_js_expr(value) {
                    if evaluate_disabled_expression(expr, context)?.is_truthy() {
                        expression_disabled = true;
                        break;
                    }
                }
            }
            if expression_disabled {
                continue;
            }
        }
        seen.insert(name.clone());
        let Some(manifest_path) = locate_manifest(&anchors, &name) else {
            return Err(format!(
                "client-test-runtime: cannot resolve plugin package {} from {}",
                name,
                bundles
                    .iter()
                    .map(AsRef::as_ref)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        };
        let manifest = read_manifest(&manifest_path)?;
        if manifest.get("name").and_then(JsonValue::as_str) != Some(name.as_str()) {
            return Err(format!(
                "client-test-runtime: {} names {}, expected {}",
                manifest_path.display(),
                dsh_prelude::serde_json::to_string(
                    manifest.get("name").unwrap_or(&JsonValue::Null)
                )
                .unwrap_or_else(|_| "null".to_owned()),
                name
            ));
        }
        let declaration = parse_dsh_client(&name, manifest.pointer("/dsh/client"))?;
        let Some(declaration) = declaration else {
            continue;
        };
        if declaration.platform != "web" {
            continue;
        }
        if flat.disabled.iter().any(|value| {
            !value.is_null()
                && !value.is_boolean()
                && !(disabled_context.is_some() && super::yaml_dialect::is_js_expr(value).is_some())
        }) {
            return Err(format!(
                "client-test-runtime: browser row {} has a `disabled` value this reader cannot evaluate (a !!js expression)",
                name
            ));
        }
        rows.push(ClientRosterRow {
            name,
            inject: declaration.inject,
            immediately: declaration.immediately,
        });
    }
    ClientRoster::of(rows)
}

/// The `web` profile's browser roster, composed with its profile name and no
/// business Host services. Unlike the TypeScript module constant this is a
/// function because package resolution can fail loudly in a partial checkout.
pub fn web_app(anchor: impl AsRef<Path>) -> Result<ClientRoster, String> {
    let context = profile_context("web");
    bundle_roster(WEB_PROFILE_BUNDLES, anchor, Some(&context))
}

fn read_layer(bundle: &str, anchor: &Path) -> Result<BundleLayer, String> {
    let Some(manifest_path) = locate_manifest(&[anchor.to_path_buf()], bundle) else {
        return Err(format!(
            "client-test-runtime: cannot resolve bundle {} from {}",
            bundle,
            anchor.display()
        ));
    };
    let manifest = read_manifest(&manifest_path)?;
    let declared = manifest.pointer("/dsh/bundle/patch");
    let files: Vec<String> = match declared {
        Some(JsonValue::String(file)) => vec![file.clone()],
        Some(JsonValue::Array(files)) if files.iter().all(|file| file.is_string()) => files
            .iter()
            .map(|file| file.as_str().expect("checked").to_owned())
            .collect(),
        _ => {
            return Err(format!(
                "client-test-runtime: bundle {} declares no dsh.bundle.patch file list in {}",
                bundle,
                manifest_path.display()
            ));
        }
    };
    let directory = manifest_path.parent().ok_or_else(|| {
        format!(
            "client-test-runtime: bundle manifest {} has no parent",
            manifest_path.display()
        )
    })?;
    let mut patches = Vec::new();
    for patch in files {
        let file = directory.join(patch);
        let content = fs::read_to_string(&file).map_err(|error| {
            format!(
                "client-test-runtime: cannot read {}: {}",
                file.display(),
                error
            )
        })?;
        let parsed = super::yaml_dialect::parse_entry_yaml(&content).map_err(|error| {
            format!(
                "client-test-runtime: cannot parse {}: {}",
                file.display(),
                error
            )
        })?;
        let Some(JsonValue::Array(entries)) = parsed else {
            return Err(format!(
                "client-test-runtime: {} must be a top-level list of patches",
                file.display()
            ));
        };
        patches.extend(entries);
    }
    Ok(BundleLayer {
        manifest_path,
        patches,
    })
}

fn read_manifest(path: &Path) -> Result<JsonValue, String> {
    let content = fs::read_to_string(path).map_err(|error| {
        format!(
            "client-test-runtime: cannot read {}: {}",
            path.display(),
            error
        )
    })?;
    dsh_prelude::serde_json::from_str(&content).map_err(|error| {
        format!(
            "client-test-runtime: cannot parse {}: {}",
            path.display(),
            error
        )
    })
}

/// Prefer an anchor manifest with the requested package name, then search
/// dependencies by depth and anchor order, returning canonical paths so linked
/// bundles use their own dependency directories.
pub fn locate_manifest(anchors: &[PathBuf], name: &str) -> Option<PathBuf> {
    for anchor in anchors {
        if anchor
            .file_name()
            .is_some_and(|file| file == "package.json")
            && read_manifest(anchor)
                .ok()
                .and_then(|manifest| {
                    manifest
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .map(str::to_owned)
                })
                .as_deref()
                == Some(name)
        {
            return fs::canonicalize(anchor).ok();
        }
    }
    let searches: Vec<Vec<PathBuf>> = anchors
        .iter()
        .map(|anchor| node_resolution_dirs(anchor))
        .collect();
    let max_depth = searches.iter().map(Vec::len).max()?;
    for depth in 0..max_depth {
        for search in &searches {
            let Some(directory) = search.get(depth) else {
                continue;
            };
            let candidate = directory.join(name).join("package.json");
            if candidate.is_file() {
                return fs::canonicalize(candidate).ok();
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
            .unwrap_or_else(|| Path::new("/"))
            .to_path_buf()
    };
    let mut result = Vec::new();
    loop {
        result.push(directory.join("node_modules"));
        if !directory.pop() {
            break;
        }
    }
    result
}

/// The bare package-root specifier `specifier` names, or `None` for a subpath,
/// relative path, or scheme-qualified specifier.
pub fn exact_package_specifier(specifier: &str) -> Option<&str> {
    if specifier.starts_with('@') {
        let parts: Vec<&str> = specifier.split('/').collect();
        return (parts.len() == 2 && parts.iter().all(|part| !part.is_empty()))
            .then_some(specifier);
    }
    (!specifier.is_empty() && !specifier.contains('/') && !specifier.contains(':'))
        .then_some(specifier)
}

#[derive(Debug)]
struct DshClientDeclaration {
    platform: String,
    inject: Vec<String>,
    immediately: bool,
}

fn optional_string_array(
    subject: &str,
    field: &str,
    value: Option<&JsonValue>,
) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(format!(
            "client-modules: {subject} {field} must be a string array"
        ));
    };
    if !items.iter().all(JsonValue::is_string) {
        return Err(format!(
            "client-modules: {subject} {field} must be a string array"
        ));
    }
    Ok(items
        .iter()
        .map(|item| item.as_str().expect("checked").to_owned())
        .collect())
}

fn parse_dsh_client(
    package: &str,
    value: Option<&JsonValue>,
) -> Result<Option<DshClientDeclaration>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(object) = value.as_object() else {
        return Err(format!(
            "client-modules: {package} has a non-object dsh.client declaration"
        ));
    };
    let Some(platform) = object.get("platform").and_then(JsonValue::as_str) else {
        return Err(format!(
            "client-modules: {package} dsh.client.platform must be a string"
        ));
    };
    let inject = optional_string_array(package, "dsh.client.inject", object.get("inject"))?;
    let _external = optional_string_array(package, "dsh.client.external", object.get("external"))?;
    let immediately = match object.get("immediately") {
        None => false,
        Some(JsonValue::Bool(value)) => *value,
        Some(_) => {
            return Err(format!(
                "client-modules: {package} dsh.client.immediately must be a boolean"
            ));
        }
    };
    Ok(Some(DshClientDeclaration {
        platform: platform.to_owned(),
        inject,
        immediately,
    }))
}

#[derive(Debug)]
struct FlatEntry {
    entry: JsonValue,
    disabled: Vec<JsonValue>,
}

/// Rows in Loader order with groups descended: a group is never itself a
/// plugin, and its `disabled` condition applies to every row beneath it.
fn flatten_groups(entries: &[JsonValue], inherited: Vec<JsonValue>) -> Vec<FlatEntry> {
    let mut rows = Vec::new();
    for entry in entries {
        let mut disabled = inherited.clone();
        disabled.push(entry.get("disabled").cloned().unwrap_or(JsonValue::Null));
        if entry.get("group").and_then(JsonValue::as_bool) == Some(true)
            && entry.get("config").is_some_and(JsonValue::is_array)
        {
            rows.extend(flatten_groups(
                entry
                    .get("config")
                    .and_then(JsonValue::as_array)
                    .expect("checked"),
                disabled,
            ));
        } else {
            rows.push(FlatEntry {
                entry: entry.clone(),
                disabled,
            });
        }
    }
    rows
}

fn mount_entries(list: &[JsonValue], entries: &mut HashMap<String, JsonValue>) {
    for options in list {
        if let Some(id) = options.get("id").and_then(JsonValue::as_str) {
            entries.insert(id.to_owned(), options.clone());
        }
        if options.get("group").and_then(JsonValue::as_bool) == Some(true)
            && let Some(config) = options.get("config").and_then(JsonValue::as_array)
        {
            mount_entries(config, entries);
        }
    }
}

fn unmount_entries(list: &[JsonValue], entries: &mut HashMap<String, JsonValue>) {
    for options in list {
        if let Some(id) = options.get("id").and_then(JsonValue::as_str) {
            entries.remove(id);
        }
        if options.get("group").and_then(JsonValue::as_bool) == Some(true)
            && let Some(config) = options.get("config").and_then(JsonValue::as_array)
        {
            unmount_entries(config, entries);
        }
    }
}

fn find_in_tree<'a>(list: &'a mut [JsonValue], id: &str) -> Option<&'a mut JsonValue> {
    for entry in list.iter_mut() {
        if entry.get("id").and_then(JsonValue::as_str) == Some(id) {
            return Some(entry);
        }
        if entry.get("group").and_then(JsonValue::as_bool) == Some(true)
            && let Some(config) = entry.get_mut("config").and_then(JsonValue::as_array_mut)
            && let Some(found) = find_in_tree(config, id)
        {
            return Some(found);
        }
    }
    None
}

fn json_describe(value: &JsonValue) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

fn describe(message: &str, args: &[JsonValue]) -> String {
    let mut result = String::new();
    let mut index = 0;
    let mut rest = message;
    while let Some(position) = rest.find("%C") {
        result.push_str(&rest[..position]);
        if let Some(value) = args.get(index) {
            result.push_str(&json_describe(value));
        }
        index += 1;
        rest = &rest[position + 2..];
    }
    result.push_str(rest);
    result
}

fn patch_warning(message: &str, args: &[JsonValue]) -> String {
    describe(message, args)
}

/// Overlay patches onto a fresh entry tree using the include plugin's patch
/// algorithm. A patch matching nothing is an error here where the launcher warns.
pub fn apply_entry_patches(
    data: Vec<JsonValue>,
    patches: &[JsonValue],
) -> Result<Vec<JsonValue>, String> {
    let mut data = data;
    let mut entries = HashMap::<String, JsonValue>::new();
    mount_entries(&data, &mut entries);

    for patch in patches {
        let Some(object) = patch.as_object() else {
            return Err(patch_warning("patch: patch must be an object", &[]));
        };
        let id = object.get("id").and_then(JsonValue::as_str);
        let insert = object.get("insert").and_then(JsonValue::as_array);
        let name = object.get("name").and_then(JsonValue::as_str);
        let target_id = id.map(str::to_owned);
        let target_exists = target_id
            .as_ref()
            .is_some_and(|id| entries.contains_key(id));

        if let Some(insert) = insert {
            if target_id.is_some() && !target_exists {
                return Err(patch_warning(
                    "patch insert: entry %C not found",
                    &[JsonValue::String(target_id.unwrap_or_default())],
                ));
            }
            if target_exists {
                let id = target_id.expect("checked");
                let target = entries.get(&id).expect("checked");
                if target.get("group").and_then(JsonValue::as_bool) != Some(true) {
                    return Err(patch_warning(
                        "patch insert: entry %C is not a group",
                        &[JsonValue::String(id)],
                    ));
                }
                let Some(target_in_tree) = find_in_tree(&mut data, &id) else {
                    return Err(patch_warning(
                        "patch insert: entry %C not found",
                        &[JsonValue::String(id)],
                    ));
                };
                if !target_in_tree
                    .get("config")
                    .is_some_and(JsonValue::is_array)
                {
                    target_in_tree["config"] = JsonValue::Array(Vec::new());
                }
                target_in_tree["config"]
                    .as_array_mut()
                    .expect("just installed")
                    .extend(insert.iter().cloned());
            } else {
                data.extend(insert.iter().cloned());
            }
            mount_entries(insert, &mut entries);
            continue;
        }

        let Some(id) = target_id else {
            return Err(patch_warning(
                "patch: id is required for non-insert patches",
                &[],
            ));
        };
        if !target_exists {
            return Err(patch_warning(
                "patch: entry %C not found",
                &[JsonValue::String(id)],
            ));
        }
        let target_name = entries
            .get(&id)
            .and_then(|target| target.get("name"))
            .and_then(JsonValue::as_str);
        if let Some(expected) = name {
            if target_name != Some(expected) {
                return Err(patch_warning(
                    "patch: name mismatch for %C (expected %C, got %C), skipping",
                    &[
                        JsonValue::String(id),
                        JsonValue::String(target_name.unwrap_or("undefined").to_owned()),
                        JsonValue::String(expected.to_owned()),
                    ],
                ));
            }
        }

        let overrides: Vec<(String, JsonValue)> = object
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "id" | "insert" | "name"))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if overrides.iter().any(|(key, _)| key == "config")
            && entries.get(&id).is_some_and(|target| {
                target.get("group").and_then(JsonValue::as_bool) == Some(true)
            })
        {
            let config = entries
                .get(&id)
                .and_then(|target| target.get("config"))
                .and_then(JsonValue::as_array)
                .cloned();
            if let Some(config) = config {
                unmount_entries(&config, &mut entries);
            }
        }
        let Some(target_in_tree) = find_in_tree(&mut data, &id) else {
            return Err(patch_warning(
                "patch: entry %C not found",
                &[JsonValue::String(id)],
            ));
        };
        if !target_in_tree.is_object() {
            return Err(patch_warning(
                "patch: entry %C is not an object",
                &[JsonValue::String(id)],
            ));
        }
        for (key, value) in &overrides {
            target_in_tree[key] = value.clone();
        }
        entries.insert(id.clone(), target_in_tree.clone());
        if overrides.iter().any(|(key, _)| key == "config")
            && target_in_tree.get("group").and_then(JsonValue::as_bool) == Some(true)
            && let Some(config) = target_in_tree.get("config").and_then(JsonValue::as_array)
        {
            mount_entries(config, &mut entries);
        }
    }
    Ok(data)
}

#[derive(Clone, Debug, PartialEq)]
enum EvalValue {
    Undefined,
    Null,
    Bool(bool),
    String(String),
    Number(f64),
    Object(Map<String, JsonValue>),
    Array(Vec<EvalValue>),
}

impl EvalValue {
    fn is_truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => *value,
            Self::String(value) => !value.is_empty(),
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::Object(_) | Self::Array(_) => true,
        }
    }

    fn strict_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            _ => false,
        }
    }
}

fn evaluate_disabled_expression(
    expression: &str,
    context: &dyn DisabledContext,
) -> Result<EvalValue, String> {
    let mut parser = JsExpressionParser {
        input: expression,
        position: 0,
        context,
    };
    let value = parser.parse_or()?;
    parser.skip_space();
    if parser.position != parser.input.len() {
        return Err(format!(
            "client-test-runtime: cannot evaluate disabled expression {expression:?}: unexpected input at byte {}",
            parser.position
        ));
    }
    Ok(value)
}

struct JsExpressionParser<'a> {
    input: &'a str,
    position: usize,
    context: &'a dyn DisabledContext,
}

impl JsExpressionParser<'_> {
    fn skip_space(&mut self) {
        while self
            .input
            .as_bytes()
            .get(self.position)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.position += 1;
        }
    }

    fn consume(&mut self, token: &str) -> bool {
        self.skip_space();
        if self.input[self.position..].starts_with(token) {
            self.position += token.len();
            true
        } else {
            false
        }
    }

    fn parse_or(&mut self) -> Result<EvalValue, String> {
        let mut left = self.parse_and()?;
        loop {
            self.skip_space();
            if !self.consume("||") {
                return Ok(left);
            }
            if left.is_truthy() {
                let _ = self.parse_and()?;
                left = EvalValue::Bool(true);
            } else {
                left = self.parse_and()?;
            }
        }
    }

    fn parse_and(&mut self) -> Result<EvalValue, String> {
        let mut left = self.parse_equality()?;
        loop {
            self.skip_space();
            if !self.consume("&&") {
                return Ok(left);
            }
            if !left.is_truthy() {
                let _ = self.parse_equality()?;
                left = EvalValue::Bool(false);
            } else {
                left = self.parse_equality()?;
            }
        }
    }

    fn parse_equality(&mut self) -> Result<EvalValue, String> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_space();
            if self.consume("===") {
                let right = self.parse_unary()?;
                left = EvalValue::Bool(left.strict_eq(&right));
            } else if self.consume("!==") {
                let right = self.parse_unary()?;
                left = EvalValue::Bool(!left.strict_eq(&right));
            } else {
                return Ok(left);
            }
        }
    }

    fn parse_unary(&mut self) -> Result<EvalValue, String> {
        self.skip_space();
        if self.consume("!") {
            return Ok(EvalValue::Bool(!self.parse_unary()?.is_truthy()));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<EvalValue, String> {
        self.skip_space();
        if self.consume("(") {
            let value = self.parse_or()?;
            if !self.consume(")") {
                return Err(format!(
                    "client-test-runtime: unclosed parenthesis in {:?}",
                    self.input
                ));
            }
            return self.parse_postfix(value);
        }
        if self.consume("true") {
            return self.parse_postfix(EvalValue::Bool(true));
        }
        if self.consume("false") {
            return self.parse_postfix(EvalValue::Bool(false));
        }
        if self.consume("null") || self.consume("undefined") {
            return self.parse_postfix(EvalValue::Null);
        }
        if self.peek_quote() {
            let value = self.parse_string()?;
            return self.parse_postfix(EvalValue::String(value));
        }
        if self.peek_number() {
            let value = self.parse_number()?;
            return self.parse_postfix(EvalValue::Number(value));
        }
        if self.consume("[") {
            let mut values = Vec::new();
            self.skip_space();
            if !self.consume("]") {
                loop {
                    values.push(self.parse_or()?);
                    if self.consume("]") {
                        break;
                    }
                    if !self.consume(",") {
                        return Err(format!(
                            "client-test-runtime: unclosed array in {:?}",
                            self.input
                        ));
                    }
                }
            }
            return self.parse_postfix(EvalValue::Array(values));
        }
        if self.consume("process.platform") {
            return self.parse_postfix(EvalValue::String(process_platform().to_owned()));
        }
        if self.consume("process.env.") {
            let name = self.parse_identifier()?;
            let value = std::env::var(&name)
                .map(EvalValue::String)
                .unwrap_or(EvalValue::Undefined);
            return self.parse_postfix(value);
        }
        if self.consume("ctx.get") {
            self.skip_space();
            if !self.consume("(") {
                return Err(format!(
                    "client-test-runtime: malformed ctx.get in {:?}",
                    self.input
                ));
            }
            self.skip_space();
            let key = self.parse_string()?;
            self.skip_space();
            if !self.consume(")") {
                return Err(format!(
                    "client-test-runtime: unclosed ctx.get in {:?}",
                    self.input
                ));
            }
            let value = match self.context.get(&key) {
                Some(JsonValue::Object(object)) => EvalValue::Object(object.clone()),
                Some(JsonValue::String(value)) => EvalValue::String(value),
                Some(JsonValue::Bool(value)) => EvalValue::Bool(value),
                Some(JsonValue::Number(value)) => EvalValue::Number(value.as_f64().unwrap_or(0.0)),
                Some(JsonValue::Array(_)) => EvalValue::Object(Map::new()),
                Some(JsonValue::Null) | None => EvalValue::Undefined,
            };
            return self.parse_postfix(value);
        }
        Err(format!(
            "client-test-runtime: cannot evaluate disabled expression {:?}: unsupported input near {:?}",
            self.input,
            &self.input[self.position..]
        ))
    }

    fn parse_postfix(&mut self, mut value: EvalValue) -> Result<EvalValue, String> {
        loop {
            self.skip_space();
            let optional = self.consume("?.");
            if !optional && !self.consume(".") {
                return Ok(value);
            }
            let property = self.parse_identifier()?;
            if property == "includes" && self.consume("(") {
                let needle = self.parse_or()?;
                if !self.consume(")") {
                    return Err(format!(
                        "client-test-runtime: unclosed includes in {:?}",
                        self.input
                    ));
                }
                value = match value {
                    EvalValue::Array(values) => {
                        EvalValue::Bool(values.iter().any(|item| item.strict_eq(&needle)))
                    }
                    EvalValue::String(text) => match needle {
                        EvalValue::String(part) => EvalValue::Bool(text.contains(&part)),
                        _ => EvalValue::Bool(false),
                    },
                    _ => EvalValue::Bool(false),
                };
                continue;
            }
            value = match (&value, optional) {
                (EvalValue::Object(object), _) => object
                    .get(&property)
                    .map(json_to_eval)
                    .unwrap_or(EvalValue::Undefined),
                (EvalValue::Undefined, true) | (EvalValue::Null, true) => EvalValue::Undefined,
                (EvalValue::Undefined, false) | (EvalValue::Null, false) => {
                    return Err(format!(
                        "client-test-runtime: cannot read property {property} of null or undefined in {:?}",
                        self.input
                    ));
                }
                _ => EvalValue::Undefined,
            };
        }
    }

    fn peek_quote(&self) -> bool {
        matches!(self.input.as_bytes().get(self.position), Some(b'\'' | b'"'))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.skip_space();
        let Some(&quote) = self.input.as_bytes().get(self.position) else {
            return Err("client-test-runtime: expected string".to_owned());
        };
        if quote != b'\'' && quote != b'"' {
            return Err("client-test-runtime: expected string".to_owned());
        }
        self.position += 1;
        let mut result = String::new();
        while let Some(byte) = self.input.as_bytes().get(self.position).copied() {
            self.position += 1;
            if byte == quote {
                return Ok(result);
            }
            if byte == b'\\' {
                let Some(escaped) = self.input.as_bytes().get(self.position).copied() else {
                    break;
                };
                self.position += 1;
                result.push(match escaped {
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    other => other as char,
                });
            } else {
                result.push(byte as char);
            }
        }
        Err(format!(
            "client-test-runtime: unterminated string in {:?}",
            self.input
        ))
    }

    fn peek_number(&self) -> bool {
        self.input
            .as_bytes()
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.position;
        while self
            .input
            .as_bytes()
            .get(self.position)
            .is_some_and(|byte| {
                byte.is_ascii_digit() || matches!(*byte, b'-' | b'+' | b'.' | b'e' | b'E')
            })
        {
            self.position += 1;
        }
        self.input[start..self.position]
            .parse::<f64>()
            .map_err(|error| format!("client-test-runtime: invalid number: {error}"))
    }

    fn parse_identifier(&mut self) -> Result<String, String> {
        self.skip_space();
        let start = self.position;
        while self
            .input
            .as_bytes()
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'$'))
        {
            self.position += 1;
        }
        if start == self.position {
            return Err(format!(
                "client-test-runtime: expected identifier in {:?}",
                self.input
            ));
        }
        Ok(self.input[start..self.position].to_owned())
    }
}

fn json_to_eval(value: &JsonValue) -> EvalValue {
    match value {
        JsonValue::Null => EvalValue::Null,
        JsonValue::Bool(value) => EvalValue::Bool(*value),
        JsonValue::Number(value) => EvalValue::Number(value.as_f64().unwrap_or(0.0)),
        JsonValue::String(value) => EvalValue::String(value.clone()),
        JsonValue::Array(values) => EvalValue::Array(values.iter().map(json_to_eval).collect()),
        JsonValue::Object(object) => EvalValue::Object(object.clone()),
    }
}

fn process_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Scratch {
        root: PathBuf,
        anchor: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!("dsh-bundle-roster-{unique}"));
            let app = root.join("app");
            create_dir_all(&app).unwrap();
            let anchor = app.join("package.json");
            write(&anchor, r#"{"name":"app"}"#).unwrap();
            Self { root, anchor }
        }

        fn pkg(&self, name: &str, manifest: JsonValue, files: &[(&str, &str)]) {
            let directory = self.root.join("app/node_modules").join(name);
            create_dir_all(&directory).unwrap();
            write(
                directory.join("package.json"),
                dsh_prelude::serde_json::to_string(&manifest).unwrap(),
            )
            .unwrap();
            for (file, content) in files {
                write(directory.join(file), content).unwrap();
            }
        }

        fn bundle(&self, name: &str, patch: &str) {
            self.pkg(
                name,
                json!({"name": name, "dsh": {"bundle": {"patch": "./cordis.patch.yml"}}}),
                &[("cordis.patch.yml", patch)],
            );
        }

        fn web(&self, name: &str, client: JsonValue) {
            let mut object = Map::new();
            object.insert("platform".into(), json!("web"));
            if let JsonValue::Object(extra) = client {
                object.extend(extra);
            }
            self.pkg(name, json!({"name": name, "dsh": {"client": object}}), &[]);
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn layered_compose_groups_and_declarations() {
        let scratch = Scratch::new();
        scratch.web("@t/a", json!({"inject": ["@t/b"], "immediately": true}));
        scratch.web("@t/b", json!({}));
        scratch.web("@t/c", json!({}));
        scratch.web("@t/grouped", json!({}));
        scratch.bundle(
            "@t/base",
            "- insert:\n    - id: a\n      name: '@t/a'\n    - id: group\n      name: cordis:group\n      group: true\n      config:\n        - id: grouped\n          name: '@t/grouped'\n    - id: c\n      name: '@t/c'\n",
        );
        scratch.bundle(
            "@t/web",
            "- id: c\n  disabled: true\n- insert:\n    - id: b\n      name: '@t/b'\n    - id: b-again\n      name: '@t/b'\n",
        );
        let roster = bundle_roster(&["@t/base", "@t/web"], &scratch.anchor, None).unwrap();
        let rows: Vec<_> = roster
            .rows()
            .iter()
            .map(|row| (row.name.as_str(), row.inject.clone(), row.immediately))
            .collect();
        assert_eq!(
            rows,
            [
                ("@t/a", vec!["@t/b".to_owned()], true),
                ("@t/grouped", vec![], false),
                ("@t/b", vec![], false),
            ]
        );
    }

    #[test]
    fn boolean_expression_subset_matches_profile_and_platform_conditions() {
        let context = profile_context("web");
        assert!(
            evaluate_disabled_expression("ctx.get('profileContext')?.name !== 'desktop'", &context)
                .unwrap()
                .is_truthy()
        );
        assert!(
            !evaluate_disabled_expression("process.platform === 'win32'", &context)
                .unwrap()
                .is_truthy()
        );
        assert!(
            evaluate_disabled_expression("!ctx.get('missing')", &context)
                .unwrap()
                .is_truthy()
        );
    }
}
