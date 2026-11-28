//! Rust port of Cordis module-loader entry/configuration tree behavior.
//!
//! JavaScript module loading is deliberately behind the narrow `JsPluginSpec` /
//! `JsBridge` facade exported by the canonical `dsh-cordis` crate. This unit owns
//! entry validation, identifiers, nested group reconciliation, configuration
//! merge/diff semantics, isolate realms, and module-load cache bookkeeping.

use dsh_prelude::{
    anyhow,
    serde_json::{Map, Value, json},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub const ENTRY_SEPARATOR: &str = ":";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntryOptions {
    pub id: Option<String>,
    pub name: Option<String>,
    pub config: Option<Value>,
    pub group: Option<bool>,
    pub disabled: Option<Value>,
    pub inject: Option<Value>,
    pub intercept: Option<Value>,
    pub isolate: Option<Value>,
}

impl EntryOptions {
    pub fn from_json(value: &Value) -> Result<Self, EntryOptionsError> {
        let Some(object) = value.as_object() else {
            return Err(EntryOptionsError::invalid_type("object"));
        };
        let mut result = Self::default();
        for (key, value) in object {
            match key.as_str() {
                "id" => result.id = Some(expect_string(key, value)?),
                "name" => result.name = Some(expect_string(key, value)?),
                "config" => {
                    if !matches!(value, Value::Null | Value::Object(_)) {
                        return Err(EntryOptionsError::invalid_property(key, "object"));
                    }
                    result.config = Some(value.clone());
                }
                "group" => result.group = Some(expect_bool(key, value)?),
                "disabled" => result.disabled = Some(value.clone()),
                "inject" | "intercept" | "isolate" => {
                    if !matches!(value, Value::Null | Value::Object(_)) {
                        return Err(EntryOptionsError::invalid_property(key, "object"));
                    }
                    if key == "inject" {
                        result.inject = Some(value.clone())
                    } else if key == "intercept" {
                        result.intercept = Some(value.clone())
                    } else {
                        result.isolate = Some(value.clone())
                    }
                }
                _ => {}
            }
        }
        validate_options(&result)?;
        Ok(result)
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        if let Some(value) = &self.id {
            object.insert("id".into(), json!(value));
        }
        if let Some(value) = &self.name {
            object.insert("name".into(), json!(value));
        }
        if let Some(value) = &self.config {
            object.insert("config".into(), value.clone());
        }
        if let Some(value) = self.group {
            object.insert("group".into(), json!(value));
        }
        if let Some(value) = &self.disabled {
            object.insert("disabled".into(), value.clone());
        }
        if let Some(value) = &self.inject {
            object.insert("inject".into(), value.clone());
        }
        if let Some(value) = &self.intercept {
            object.insert("intercept".into(), value.clone());
        }
        if let Some(value) = &self.isolate {
            object.insert("isolate".into(), value.clone());
        }
        Value::Object(object)
    }
}

fn expect_string(key: &str, value: &Value) -> Result<String, EntryOptionsError> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| EntryOptionsError::invalid_property(key, "string"))
}

fn expect_bool(key: &str, value: &Value) -> Result<bool, EntryOptionsError> {
    value
        .as_bool()
        .ok_or_else(|| EntryOptionsError::invalid_property(key, "boolean"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryOptionsError(pub Vec<String>);

impl EntryOptionsError {
    fn invalid_type(expected: &str) -> Self {
        Self(vec![format!("invalid options, expect {expected}")])
    }
    fn invalid_property(key: &str, expected: &str) -> Self {
        Self(vec![format!(
            "invalid property \"{key}\", expect {expected}"
        )])
    }
}

impl fmt::Display for EntryOptionsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "invalid entry options:")?;
        for issue in &self.0 {
            writeln!(f, "  - {issue}")?;
        }
        Ok(())
    }
}
impl std::error::Error for EntryOptionsError {}

/// One rejected entry option with a path relative to the entry object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryIssue {
    pub message: String,
    pub path: Vec<String>,
}

fn is_js_expr(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.get("__jsExpr").is_some_and(Value::is_string))
}
fn is_plain_entry_object(value: &Value) -> bool {
    value.as_object().is_some() && !is_js_expr(value)
}

/// Format one validation issue as upstream `formatIssue`.
pub fn format_issue(message: &str, location: Option<&str>, path: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(path) = path {
        parts.push(path.to_owned())
    }
    if let Some(location) = location {
        parts.push(location.to_owned())
    }
    if parts.is_empty() {
        format!("  - {message}")
    } else {
        format!("  - {message} (at {})", parts.join(", "))
    }
}

/// Validate serialized entry options using upstream messages and deep group checks.
pub fn validate_options_json(options: &Value, deep: bool) -> Vec<EntryIssue> {
    let Some(object) = options
        .as_object()
        .filter(|_| is_plain_entry_object(options))
    else {
        return vec![EntryIssue {
            message: "entry must be an object".into(),
            path: vec![],
        }];
    };
    let mut issues = Vec::new();
    let check = |key: &str,
                 expected: &str,
                 valid: &dyn Fn(&Value) -> bool,
                 required: bool,
                 issues: &mut Vec<EntryIssue>| {
        match object.get(key) {
            None | Some(Value::Null) if required => issues.push(EntryIssue {
                message: format!("{key} is required"),
                path: vec![key.into()],
            }),
            None | Some(Value::Null) => {}
            Some(value) if !valid(value) => issues.push(EntryIssue {
                message: format!("{key} must be {expected}"),
                path: vec![key.into()],
            }),
            _ => {}
        }
    };
    check("id", "a string", &|v| v.is_string(), false, &mut issues);
    check("name", "a string", &|v| v.is_string(), true, &mut issues);
    check(
        "group",
        "a boolean",
        &|v| v.is_boolean(),
        false,
        &mut issues,
    );
    check(
        "disabled",
        "a boolean",
        &|v| v.is_boolean() || is_js_expr(v),
        false,
        &mut issues,
    );
    if object.get("group") == Some(&Value::Bool(true)) {
        check("config", "an array", &|v| v.is_array(), true, &mut issues);
    }
    check(
        "inject",
        "an array or an object",
        &|v| v.is_array() || is_plain_entry_object(v),
        false,
        &mut issues,
    );
    if let Some(values) = object.get("inject").and_then(Value::as_array) {
        for (index, name) in values.iter().enumerate() {
            if !name.is_string() {
                issues.push(EntryIssue {
                    message: format!("inject.{index} must be a string"),
                    path: vec!["inject".into(), index.to_string()],
                });
            }
        }
    }
    check(
        "intercept",
        "an object",
        &|v| is_plain_entry_object(v),
        false,
        &mut issues,
    );
    check(
        "isolate",
        "an object",
        &|v| is_plain_entry_object(v),
        false,
        &mut issues,
    );
    if let Some(isolate) = object.get("isolate").and_then(Value::as_object) {
        for (name, label) in isolate {
            if !(label == &Value::Bool(true) || label.is_string()) {
                issues.push(EntryIssue {
                    message: format!("isolate.{name} must be true or a string"),
                    path: vec!["isolate".into(), name.clone()],
                });
            }
        }
    }
    if deep
        && object.get("group") == Some(&Value::Bool(true))
        && let Some(children) = object.get("config").and_then(Value::as_array)
    {
        for (index, child) in children.iter().enumerate() {
            for mut issue in validate_options_json(child, true) {
                let mut path = vec!["config".to_string(), index.to_string()];
                path.append(&mut issue.path);
                issues.push(EntryIssue {
                    message: issue.message,
                    path,
                });
            }
        }
    }
    issues
}

pub fn validate_options(options: &EntryOptions) -> Result<(), EntryOptionsError> {
    let issues = validate_options_json(&options.to_json(), false);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(EntryOptionsError(
            issues
                .into_iter()
                .map(|issue| {
                    if issue.path.is_empty() {
                        issue.message
                    } else {
                        format!("{} at {}", issue.message, issue.path.join("."))
                    }
                })
                .collect(),
        ))
    }
}

static ANONYMOUS: AtomicU64 = AtomicU64::new(0);

pub fn generate_anonymous_id() -> String {
    // JS uses eight hexadecimal digits from Math.random; a process-wide atomic
    // preserves the same externally relevant shape and collision avoidance.
    format!(
        "{:08x}",
        (ANONYMOUS.fetch_add(1, Ordering::Relaxed) as u32).wrapping_mul(0x9e3779b1)
    )
}

/// Immutable-ish entry node. Runtime operations go through `ConfigTree`.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: String,
    pub parent: Option<String>,
    pub options: EntryOptions,
    pub children: Vec<String>,
}

impl Entry {
    pub fn new(parent: Option<&Entry>, options: EntryOptions) -> Result<Self, EntryOptionsError> {
        validate_options(&options)?;
        let id = match &options.id {
            Some(id) if !id.is_empty() => id.clone(),
            _ => generate_anonymous_id(),
        };
        let full = if let Some(parent) = parent {
            format!("{}{}{}", parent.id, ENTRY_SEPARATOR, id)
        } else {
            id
        };
        Ok(Self {
            id: full,
            parent: parent.map(|p| p.id.clone()),
            options,
            children: Vec::new(),
        })
    }

    pub fn name(&self) -> Option<&str> {
        self.options.name.as_deref()
    }
    pub fn is_group(&self) -> bool {
        self.options.group.unwrap_or(false)
    }
    pub fn disabled(&self) -> bool {
        match self.options.disabled.as_ref() {
            Some(Value::Bool(value)) => *value,
            Some(Value::Null) | None => false,
            // `!!js` expressions are preserved as `{__jsExpr}` until bridge evaluation.
            _ => false,
        }
    }
}

/// Shallow merge of loader options. Null removes a key, matching upstream.
pub fn merge_options(base: &EntryOptions, patch: &EntryOptions) -> EntryOptions {
    fn merge_json(base: Option<Value>, patch: Option<Value>) -> Option<Value> {
        match (base, patch) {
            (_, Some(Value::Null)) => None,
            (Some(Value::Object(mut a)), Some(Value::Object(b))) => {
                for (key, value) in b {
                    if value.is_null() {
                        a.remove(&key);
                    } else {
                        a.insert(key, value);
                    }
                }
                Some(Value::Object(a))
            }
            (_, Some(value)) => Some(value),
            (value, None) => value,
        }
    }
    EntryOptions {
        id: patch.id.clone().or(base.id.clone()),
        name: patch.name.clone().or(base.name.clone()),
        config: merge_json(base.config.clone(), patch.config.clone()),
        group: patch.group.or(base.group),
        disabled: merge_json(base.disabled.clone(), patch.disabled.clone()),
        inject: merge_json(base.inject.clone(), patch.inject.clone()),
        intercept: merge_json(base.intercept.clone(), patch.intercept.clone()),
        isolate: merge_json(base.isolate.clone(), patch.isolate.clone()),
    }
}

/// A single edit in a configuration journal.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigEdit {
    Create {
        id: String,
        parent: Option<String>,
        options: EntryOptions,
    },
    Update {
        id: String,
        options: EntryOptions,
    },
    Remove {
        id: String,
    },
}

/// Owned configuration tree, preserving parent-child ordering and id paths.
#[derive(Debug, Clone, Default)]
pub struct ConfigTree {
    entries: BTreeMap<String, Entry>,
    roots: Vec<String>,
}

impl ConfigTree {
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.get(id)
    }
    pub fn root_ids(&self) -> &[String] {
        &self.roots
    }

    pub fn create(
        &mut self,
        parent: Option<&str>,
        options: EntryOptions,
    ) -> Result<String, EntryOptionsError> {
        let parent_entry = parent.map(|id| {
            self.entries
                .get(id)
                .cloned()
                .expect("parent id must exist in tree")
        });
        let entry = Entry::new(parent_entry.as_ref(), options)?;
        let id = entry.id.clone();
        if let Some(parent) = &entry.parent {
            self.entries
                .get_mut(parent)
                .expect("parent")
                .children
                .push(id.clone());
        } else {
            self.roots.push(id.clone());
        }
        self.entries.insert(id.clone(), entry);
        Ok(id)
    }

    pub fn update(&mut self, id: &str, patch: EntryOptions) -> Result<(), EntryOptionsError> {
        let entry = self
            .entries
            .get_mut(id)
            .ok_or_else(|| EntryOptionsError(vec![format!("entry \"{id}\" not found")]))?;
        entry.options = merge_options(&entry.options.clone(), &patch);
        validate_options(&entry.options)
    }

    /// Detach an entry and all descendants.
    pub fn remove(&mut self, id: &str) -> Option<Entry> {
        let entry = self.entries.get(id)?.clone();
        for child in entry.children.clone() {
            self.remove(&child);
        }
        if let Some(parent) = &entry.parent {
            if let Some(parent) = self.entries.get_mut(parent) {
                parent.children.retain(|child| child != id);
            }
        } else {
            self.roots.retain(|root| root != id);
        }
        self.entries.remove(id)
    }

    /// Reconcile desired direct children below a parent: create missing, update
    /// changed, remove absent entries. Matching is by explicit id when present,
    /// otherwise by name.
    pub fn reconcile_children(
        &mut self,
        parent: Option<&str>,
        desired: Vec<EntryOptions>,
    ) -> Result<Vec<ConfigEdit>, EntryOptionsError> {
        let parent_id = parent.map(str::to_owned);
        let existing_ids: Vec<String> = if let Some(parent) = parent {
            self.entries.get(parent).expect("parent").children.clone()
        } else {
            self.roots.clone()
        };
        let mut used = HashSet::new();
        let mut edits = Vec::new();
        for desired_options in desired {
            let key = desired_options.id.clone().or(desired_options.name.clone());
            let found = existing_ids
                .iter()
                .find(|id| {
                    if used.contains(*id) {
                        return false;
                    }
                    let entry = &self.entries[*id];
                    key.as_ref().is_some_and(|key| {
                        entry.options.id.as_ref() == Some(key)
                            || entry.options.name.as_ref() == Some(key)
                    }) || (desired_options.group == Some(true)
                        && entry.is_group()
                        && entry.options.name == desired_options.name)
                })
                .cloned();
            if let Some(id) = found {
                used.insert(id.clone());
                let current = self.entries.get(&id).expect("entry").options.clone();
                if current != desired_options {
                    self.update(&id, desired_options.clone())?;
                    edits.push(ConfigEdit::Update {
                        id,
                        options: desired_options,
                    });
                }
            } else {
                let id = self.create(parent_id.as_deref(), desired_options.clone())?;
                edits.push(ConfigEdit::Create {
                    id,
                    parent: parent_id.clone(),
                    options: desired_options,
                });
            }
        }
        for id in existing_ids {
            if !used.contains(&id) && self.entries.contains_key(&id) {
                self.remove(&id);
                edits.push(ConfigEdit::Remove { id });
            }
        }
        Ok(edits)
    }

    pub fn subtree_ids(&self, id: &str) -> Vec<String> {
        let mut output = Vec::new();
        fn walk(tree: &ConfigTree, id: &str, output: &mut Vec<String>) {
            output.push(id.to_owned());
            if let Some(entry) = tree.entries.get(id) {
                for child in &entry.children {
                    walk(tree, child, output);
                }
            }
        }
        walk(self, id, &mut output);
        output
    }
}

/// Symbol-like isolation realm used by loader service isolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolateRealm {
    pub service: String,
    pub suffix: String,
}

/// Compute realm suffixes exactly as upstream isolate realms: `true` creates an
/// entry-local `#id` realm, while a string label creates a shared `@label` realm.
pub fn resolve_isolate_realms(entry_local_id: &str, isolate: Option<&Value>) -> Vec<IsolateRealm> {
    let Some(Value::Object(map)) = isolate else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(service, value)| {
            let suffix = if value == &Value::Bool(true) {
                format!("#{entry_local_id}")
            } else {
                format!("@{}", value.as_str()?)
            };
            Some(IsolateRealm {
                service: service.clone(),
                suffix,
            })
        })
        .collect()
}

/// Return true when a value is a serialized loader JavaScript expression.
pub fn is_loader_js_expr(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.get("__jsExpr").is_some_and(Value::is_string))
}

fn interpolate_boxed<'a>(
    bridge: &'a dyn dsh_cordis::js_bridge::JsBridge,
    scope: &'a dsh_cordis::js_bridge::EvalScope,
    value: Value,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<Value, dsh_cordis::js_bridge::JsBridgeError>>
            + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        if let Some(expr) = value
            .as_object()
            .and_then(|object| object.get("__jsExpr"))
            .and_then(Value::as_str)
        {
            return Ok(bridge.eval_expression(expr, scope).await?.into_json());
        }
        match value {
            Value::Array(items) => {
                let mut output = Vec::with_capacity(items.len());
                for item in items {
                    output.push(interpolate_boxed(bridge, scope, item).await?);
                }
                Ok(Value::Array(output))
            }
            Value::Object(map) => {
                let mut output = Map::new();
                for (key, item) in map {
                    output.insert(key, interpolate_boxed(bridge, scope, item).await?);
                }
                Ok(Value::Object(output))
            }
            value => Ok(value),
        }
    })
}

/// Recursively replace YAML `!!js` expression nodes through the narrow JS
/// compatibility bridge. Literal data is returned unchanged.
pub async fn interpolate_js(
    bridge: &dyn dsh_cordis::js_bridge::JsBridge,
    scope: &dsh_cordis::js_bridge::EvalScope,
    value: Value,
) -> Result<Value, dsh_cordis::js_bridge::JsBridgeError> {
    interpolate_boxed(bridge, scope, value).await
}

/// Resolve an entry `disabled` value, evaluating only the expression form and
/// preserving ordinary boolean/null semantics.
pub async fn resolve_disabled(
    bridge: &dyn dsh_cordis::js_bridge::JsBridge,
    scope: &dsh_cordis::js_bridge::EvalScope,
    disabled: Option<&Value>,
) -> Result<bool, dsh_cordis::js_bridge::JsBridgeError> {
    match disabled {
        Some(value) if is_loader_js_expr(value) => {
            let expr = value
                .get("__jsExpr")
                .and_then(Value::as_str)
                .expect("checked js expr");
            Ok(bridge.eval_expression(expr, scope).await?.is_truthy())
        }
        Some(Value::Bool(value)) => Ok(*value),
        Some(Value::Null) | None => Ok(false),
        Some(_) => Ok(false),
    }
}

fn json_deep_equal_strict(a: Option<&Value>, b: Option<&Value>) -> bool {
    a == b
}

fn is_plain_config_record(value: &Value) -> bool {
    value.is_object() && !is_loader_js_expr(value)
}

fn equal_except_volatile_inner(
    previous: Option<&Value>,
    next: Option<&Value>,
    schema: Option<&dsh_vendor_schemastery::units::u102b::Schema>,
    ancestors: &mut HashSet<u64>,
) -> bool {
    use dsh_vendor_schemastery::units::u102b::SchemaKind;
    let Some(schema) = schema else {
        return json_deep_equal_strict(previous, next);
    };
    if schema.meta.volatile {
        return true;
    }
    let SchemaKind::Object(dict) = &schema.kind else {
        return json_deep_equal_strict(previous, next);
    };
    if !ancestors.insert(schema.uid) {
        return json_deep_equal_strict(previous, next);
    }
    let default = schema
        .meta
        .default
        .as_ref()
        .map(|value| value.snapshot_json());
    let left = previous.or(default.as_ref());
    let right = next.or(default.as_ref());
    let result = match (left, right) {
        (Some(left), Some(right))
            if is_plain_config_record(left) && is_plain_config_record(right) =>
        {
            let keys: HashSet<&String> = left
                .as_object()
                .unwrap()
                .keys()
                .chain(right.as_object().unwrap().keys())
                .collect();
            keys.into_iter().all(|key| {
                equal_except_volatile_inner(left.get(key), right.get(key), dict.get(key), ancestors)
            })
        }
        _ => json_deep_equal_strict(left, right),
    };
    ancestors.remove(&schema.uid);
    result
}

/// Compare raw configs while treating schema-declared volatile fields at fixed
/// object paths as equal. Unknown fields, expressions, schema back-edges, and
/// opaque values retain strict raw equality.
pub fn equal_except_volatile(
    previous: &Value,
    next: &Value,
    schema: &dsh_vendor_schemastery::units::u102b::Schema,
) -> bool {
    equal_except_volatile_inner(
        Some(previous),
        Some(next),
        Some(schema),
        &mut HashSet::new(),
    )
}

fn schema_value_at<'a>(
    mut value: &'a dsh_vendor_schemastery::units::u102b::SchemaValue,
    path: &[String],
) -> Option<&'a dsh_vendor_schemastery::units::u102b::SchemaValue> {
    use dsh_vendor_schemastery::units::u102b::SchemaValue;
    for segment in path {
        value = match value {
            SchemaValue::Object(map) => map.get(segment)?,
            SchemaValue::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

/// Commit volatile values from an already validated candidate into the running
/// effective config references. Returns changed fixed paths. Non-volatile changes
/// are the caller's cue to use the ordinary restart lifecycle instead.
pub fn commit_volatile_refs(
    effective: &dsh_vendor_schemastery::units::u102b::SchemaValue,
    candidate: &dsh_vendor_schemastery::units::u102b::SchemaValue,
) -> Vec<Vec<String>> {
    use dsh_vendor_schemastery::units::u102b::{
        SchemaValue, schema_deep_equal, update_schema_volatile, volatile_entries,
    };
    let mut changed = Vec::new();
    for entry in volatile_entries(effective) {
        let Some(SchemaValue::Volatile(source)) = schema_value_at(candidate, &entry.path) else {
            continue;
        };
        if schema_deep_equal(&entry.reference.get(), &source.get(), true) {
            continue;
        }
        update_schema_volatile(&entry.reference, source);
        changed.push(entry.path);
    }
    changed
}

/// Dependency keys used by HMR and deterministic disposal ordering.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleKey(pub String);

/// A native or compatibility-bridge module record.
#[derive(Debug, Clone)]
pub struct ModuleRecord {
    pub key: ModuleKey,
    pub filename: Option<PathBuf>,
    pub plugin_names: Vec<String>,
    pub dependencies: Vec<ModuleKey>,
    pub side_effect: bool,
}

/// Node-style load cache. `children` is reverse-indexed for O(1)-ish dependency queries.
#[derive(Default)]
pub struct ModuleLoadCache {
    modules: HashMap<ModuleKey, ModuleRecord>,
    dependents: HashMap<ModuleKey, HashSet<ModuleKey>>,
}

impl ModuleLoadCache {
    pub fn insert(&mut self, record: ModuleRecord) {
        self.remove(&record.key);
        for dependency in &record.dependencies {
            self.dependents
                .entry(dependency.clone())
                .or_default()
                .insert(record.key.clone());
        }
        self.modules.insert(record.key.clone(), record);
    }

    pub fn remove(&mut self, key: &ModuleKey) -> Option<ModuleRecord> {
        let record = self.modules.remove(key)?;
        for dependency in &record.dependencies {
            if let Some(children) = self.dependents.get_mut(dependency) {
                children.remove(key);
                if children.is_empty() {
                    self.dependents.remove(dependency);
                }
            }
        }
        Some(record)
    }

    pub fn get(&self, key: &ModuleKey) -> Option<&ModuleRecord> {
        self.modules.get(key)
    }
    pub fn contains(&self, key: &ModuleKey) -> bool {
        self.modules.contains_key(key)
    }
    pub fn len(&self) -> usize {
        self.modules.len()
    }
    pub fn keys(&self) -> Vec<ModuleKey> {
        self.modules.keys().cloned().collect()
    }
    pub fn dependents(&self, key: &ModuleKey) -> HashSet<ModuleKey> {
        self.dependents.get(key).cloned().unwrap_or_default()
    }

    /// Transitive dependents, excluding the starting module.
    pub fn dependent_tree(&self, key: &ModuleKey) -> HashSet<ModuleKey> {
        let mut output = HashSet::new();
        let mut stack = vec![key.clone()];
        while let Some(current) = stack.pop() {
            for dependent in self.dependents(&current) {
                if output.insert(dependent.clone()) {
                    stack.push(dependent);
                }
            }
        }
        output
    }

    /// Transitive dependencies, including the starting module when present.
    pub fn dependency_tree(&self, key: &ModuleKey) -> HashSet<ModuleKey> {
        let mut output = HashSet::new();
        let mut stack = vec![key.clone()];
        while let Some(current) = stack.pop() {
            if !output.insert(current.clone()) {
                continue;
            }
            if let Some(record) = self.modules.get(&current) {
                stack.extend(record.dependencies.iter().cloned());
            }
        }
        output
    }
}

/// Runtime loader facade. In this vendor unit it owns cache/config state while
/// host integration supplies plugin activation through callbacks.
pub struct ModuleLoader {
    pub cache: Arc<RwLock<ModuleLoadCache>>,
    pub config: Arc<RwLock<ConfigTree>>,
    pub root: PathBuf,
}

impl ModuleLoader {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            cache: Arc::new(RwLock::new(ModuleLoadCache::default())),
            config: Arc::new(RwLock::new(ConfigTree::default())),
            root: root.into(),
        }
    }

    pub fn create_entry(
        &self,
        parent: Option<&str>,
        options: EntryOptions,
    ) -> anyhow::Result<String> {
        Ok(self
            .config
            .write()
            .expect("config poisoned")
            .create(parent, options)?)
    }

    pub fn remove_entry(&self, id: &str) -> bool {
        self.config
            .write()
            .expect("config poisoned")
            .remove(id)
            .is_some()
    }

    /// Create `.cordis/.gitignore` exactly as the Node resolver does.
    pub fn ensure_resolver_directory(&self) -> std::io::Result<PathBuf> {
        let dir = self.root.join(".cordis");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(".gitignore"), "*\n")?;
        Ok(dir)
    }

    /// Atomically write resolver text using a sibling temporary file and rename.
    pub fn atomic_write(&self, path: impl AsRef<Path>, content: &[u8]) -> std::io::Result<()> {
        let path = path.as_ref();
        let temp = path.with_extension(format!(
            "{}.tmp",
            path.extension().and_then(|s| s.to_str()).unwrap_or("tmp")
        ));
        std::fs::write(&temp, content)?;
        std::fs::rename(&temp, path)
    }
}

/// Compare two entry lists as configuration files do: ignore id and compare all
/// public option fields deeply.
pub fn entry_options_equal_ignore_id(a: &EntryOptions, b: &EntryOptions) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.id = None;
    b.id = None;
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> EntryOptions {
        EntryOptions {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    #[test]
    fn tree_reconciles_create_update_remove() {
        let mut tree = ConfigTree::default();
        let id = tree.create(None, named("a")).unwrap();
        assert_eq!(tree.root_ids(), &[id.clone()]);
        let edits = tree
            .reconcile_children(
                None,
                vec![EntryOptions {
                    name: Some("a".into()),
                    config: Some(json!({"x":1})),
                    ..Default::default()
                }],
            )
            .unwrap();
        assert!(matches!(edits[0], ConfigEdit::Update { .. }));
        let edits = tree.reconcile_children(None, vec![]).unwrap();
        assert!(matches!(edits[0], ConfigEdit::Remove { .. }));
        assert!(tree.get(&id).is_none());
    }

    #[test]
    fn nullish_merge_removes_keys() {
        let base = EntryOptions {
            config: Some(json!({"a":1,"b":2})),
            ..named("x")
        };
        let patch = EntryOptions {
            config: Some(json!({"b":null,"c":3})),
            ..Default::default()
        };
        let merged = merge_options(&base, &patch);
        assert_eq!(merged.config, Some(json!({"a":1,"c":3})));
    }

    #[test]
    fn module_cache_indexes_dependents() {
        let mut cache = ModuleLoadCache::default();
        cache.insert(ModuleRecord {
            key: ModuleKey("a".into()),
            filename: None,
            plugin_names: vec![],
            dependencies: vec![],
            side_effect: false,
        });
        cache.insert(ModuleRecord {
            key: ModuleKey("b".into()),
            filename: None,
            plugin_names: vec![],
            dependencies: vec![ModuleKey("a".into())],
            side_effect: false,
        });
        assert!(
            cache
                .dependent_tree(&ModuleKey("a".into()))
                .contains(&ModuleKey("b".into()))
        );
    }
}

pub mod activation;

pub use activation::*;
