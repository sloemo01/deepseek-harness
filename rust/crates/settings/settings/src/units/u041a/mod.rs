//! Settings form/schema machinery ported from `packages/settings/settings`.
//!
//! The TypeScript service is bound to Cordis loader internals. This Rust unit
//! preserves the externally important behavior — volatile-form projection,
//! structural secret redaction, JSON-shaped sparse writes, path mutation,
//! non-volatile preservation, and optimistic revision conflicts — in a
//! composition-independent model that the native settings service can wire to
//! its profile document backend.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Serializable structural view of the schemastery nodes the settings walker uses.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaNode {
    #[serde(rename = "type", default)]
    pub node_type: String,
    #[serde(default)]
    pub meta: SchemaMeta,
    #[serde(default)]
    pub dict: BTreeMap<String, SchemaNode>,
    #[serde(default)]
    pub inner: Option<Box<SchemaNode>>,
    #[serde(default)]
    pub list: Vec<SchemaNode>,
}

/// Schema metadata load-bearing for forms and redaction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaMeta {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub volatile: bool,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub required: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl SchemaNode {
    pub fn object(dict: BTreeMap<String, SchemaNode>) -> Self {
        Self {
            node_type: "object".into(),
            dict,
            ..Default::default()
        }
    }

    pub fn scalar(node_type: &str) -> Self {
        Self {
            node_type: node_type.into(),
            ..Default::default()
        }
    }

    pub fn secret(node_type: &str) -> Self {
        let mut node = Self::scalar(node_type);
        node.meta.role = Some("secret".into());
        node
    }

    pub fn volatile(mut self) -> Self {
        self.meta.volatile = true;
        self
    }
}

/// One schema-declared secret position inside a redacted value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedSecret {
    pub path: Vec<String>,
    pub set: bool,
}

/// A value with every secret field removed plus the removal record.
#[derive(Debug, Clone, PartialEq)]
pub struct RedactedValue {
    pub value: Option<Value>,
    pub secrets: Vec<RedactedSecret>,
}

fn walk_redaction(
    node: &SchemaNode,
    value: Option<&Value>,
    path: &mut Vec<String>,
    secrets: &mut Vec<RedactedSecret>,
) -> Option<Value> {
    if node.meta.role.as_deref() == Some("secret") {
        secrets.push(RedactedSecret {
            path: path.clone(),
            set: value.is_some(),
        });
        return None;
    }
    match node.node_type.as_str() {
        "object" => {
            let source = value.and_then(Value::as_object);
            let mut rebuilt = Map::new();
            if let Some(source) = source {
                for (key, entry) in source {
                    if !node.dict.contains_key(key) {
                        rebuilt.insert(key.clone(), entry.clone());
                    }
                }
            }
            for (key, child) in &node.dict {
                path.push(key.clone());
                let stripped =
                    walk_redaction(child, source.and_then(|s| s.get(key)), path, secrets);
                path.pop();
                if let Some(stripped) = stripped {
                    rebuilt.insert(key.clone(), stripped);
                }
            }
            if source.is_none() && rebuilt.is_empty() {
                value.cloned()
            } else {
                Some(Value::Object(rebuilt))
            }
        }
        "dict" => {
            let source = value.and_then(Value::as_object)?;
            let mut rebuilt = Map::new();
            for (key, entry) in source {
                path.push(key.clone());
                let stripped = walk_redaction(node.inner.as_deref()?, Some(entry), path, secrets);
                path.pop();
                if let Some(stripped) = stripped {
                    rebuilt.insert(key.clone(), stripped);
                }
            }
            Some(Value::Object(rebuilt))
        }
        "array" => {
            let source = value.and_then(Value::as_array)?;
            let mut rebuilt = Vec::new();
            for (index, entry) in source.iter().enumerate() {
                path.push(index.to_string());
                let stripped = walk_redaction(node.inner.as_deref()?, Some(entry), path, secrets);
                path.pop();
                rebuilt.push(stripped.unwrap_or(Value::Null));
            }
            Some(Value::Array(rebuilt))
        }
        "union" | "intersect" => {
            let mut current = value.cloned();
            for child in &node.list {
                current = walk_redaction(child, current.as_ref(), path, secrets);
            }
            current
        }
        "transform" => match &node.inner {
            Some(inner) => walk_redaction(inner, value, path, secrets),
            None => value.cloned(),
        },
        _ => value.cloned(),
    }
}

/// Remove every `role('secret')` field declared by the schema. Union branches
/// are all visited, so a field secret in any reachable branch is removed.
pub fn redact_secrets(schema: &SchemaNode, value: Option<&Value>) -> RedactedValue {
    let mut secrets = Vec::new();
    let stripped = walk_redaction(schema, value, &mut Vec::new(), &mut secrets);
    let mut positions: HashMap<String, RedactedSecret> = HashMap::new();
    let mut order = Vec::new();
    for secret in secrets {
        let key = serde_json::to_string(&secret.path).expect("paths are strings");
        if let Some(previous) = positions.get_mut(&key) {
            previous.set |= secret.set;
        } else {
            order.push(key.clone());
            positions.insert(key, secret);
        }
    }
    RedactedValue {
        value: stripped,
        secrets: order
            .into_iter()
            .map(|key| positions.remove(&key).expect("inserted above"))
            .collect(),
    }
}

/// Detach ordinary JSON configuration. Rust's `Value` is already plain JSON;
/// volatile runtime references are resolved by the caller before conversion.
pub fn plain_config(value: &Value) -> Value {
    value.clone()
}

fn plain_schema(schema: &SchemaNode) -> SchemaNode {
    let mut result = schema.clone();
    fn walk(node: &mut SchemaNode) {
        node.meta.volatile = false;
        if node.meta.role.as_deref() == Some("secret") {
            node.meta.default = None;
            node.meta.required = None;
        } else if let Some(default) = node.meta.default.clone() {
            node.meta.default = redact_secrets(node, Some(&default)).value;
        }
        for child in node.dict.values_mut() {
            walk(child);
        }
        if let Some(inner) = &mut node.inner {
            walk(inner);
        }
        for child in &mut node.list {
            walk(child);
        }
    }
    walk(&mut result);
    result
}

/// Select fields whose nearest volatile ancestor makes them editable without remounting.
pub fn volatile_form(schema: &SchemaNode) -> Option<SchemaNode> {
    if schema.meta.volatile {
        return Some(plain_schema(schema));
    }
    if schema.node_type != "object" {
        return None;
    }
    let mut dict = BTreeMap::new();
    for (key, child) in &schema.dict {
        if let Some(field) = volatile_form(child) {
            dict.insert(key.clone(), field);
        }
    }
    if dict.is_empty() {
        None
    } else {
        Some(SchemaNode::object(dict))
    }
}

fn is_expression(value: &Map<String, Value>) -> bool {
    value.len() == 1 && value.get("__jsExpr").is_some_and(Value::is_string)
}

/// Project only schema-declared fields, excluding ordinary configuration.
pub fn project_form(schema: &SchemaNode, value: &Value) -> Value {
    if schema.node_type == "object" {
        if let Some(object) = value.as_object().filter(|object| !is_expression(object)) {
            let mut projected = Map::new();
            for (key, child) in &schema.dict {
                if let Some(field) = object.get(key) {
                    projected.insert(key.clone(), project_form(child, field));
                }
            }
            return Value::Object(projected);
        }
    }
    value.clone()
}

/// Whether a field path lies beneath a declared volatile node.
pub fn is_volatile_path(schema: &SchemaNode, path: &[String]) -> bool {
    if schema.meta.volatile {
        return true;
    }
    let Some(key) = path.first() else {
        return false;
    };
    schema
        .dict
        .get(key)
        .is_some_and(|child| is_volatile_path(child, &path[1..]))
}

/// One path-addressed edit. The empty path addresses the section root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum SettingsPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

fn valid_index(head: &str) -> Option<usize> {
    if head == "0" || (!head.starts_with('0') && head.chars().all(|ch| ch.is_ascii_digit())) {
        head.parse().ok()
    } else {
        None
    }
}

fn apply_path_op_value(
    input: Option<&Value>,
    op: &SettingsPathOp,
    path: &[String],
    node: Option<&SchemaNode>,
) -> Result<Option<Value>, String> {
    let Some(head) = path.first() else {
        return Ok(match op {
            SettingsPathOp::Set { value, .. } => Some(value.clone()),
            SettingsPathOp::Unset { .. } => None,
        });
    };
    let default = node.and_then(|node| node.meta.default.clone());
    let owned;
    let value = match input {
        Some(value) => value,
        None => {
            owned = default;
            owned.as_ref().unwrap_or(&Value::Null)
        }
    };
    if let Some(array) = value.as_array() {
        let index = valid_index(head)
            .ok_or_else(|| format!("Config array index \"{head}\" is out of range"))?;
        if index > array.len()
            || (index == array.len()
                && (path.len() > 1 || matches!(op, SettingsPathOp::Unset { .. })))
        {
            return Err(format!("Config array index \"{head}\" is out of range"));
        }
        let mut result = array.clone();
        if path.len() == 1 && matches!(op, SettingsPathOp::Unset { .. }) {
            result.remove(index);
        } else {
            let child_node = node.and_then(|node| node.inner.as_deref());
            let child = apply_path_op_value(result.get(index), op, &path[1..], child_node)?;
            if index == result.len() {
                result.push(child.unwrap_or(Value::Null));
            } else if let Some(child) = child {
                result[index] = child;
            } else {
                result[index] = Value::Null;
            }
        }
        return Ok(Some(Value::Array(result)));
    }
    let mut result = value.as_object().cloned().unwrap_or_default();
    let child_node = node
        .and_then(|node| node.dict.get(head))
        .or_else(|| node.and_then(|node| node.inner.as_deref()));
    let child = apply_path_op_value(result.get(head), op, &path[1..], child_node)?;
    if let Some(child) = child {
        result.insert(head.clone(), child);
    } else {
        result.remove(head);
    }
    Ok(Some(Value::Object(result)))
}

/// Apply one path op to a detached object section, returning the next section.
pub fn apply_path_op(
    section: &Value,
    op: &SettingsPathOp,
    schema: &SchemaNode,
) -> Result<Map<String, Value>, String> {
    let path = match op {
        SettingsPathOp::Set { path, .. } | SettingsPathOp::Unset { path } => path,
    };
    let result = apply_path_op_value(Some(section), op, path, Some(schema))?;
    match result {
        Some(Value::Object(object)) => Ok(object),
        _ => Err("Config root must be a plain object".into()),
    }
}

/// Validate that a write input is lossless JSON data. Rust's `Value` excludes
/// dates, maps, bigints and cycles structurally; non-finite numbers are rejected.
pub fn clone_json_shaped(root: &Value) -> Result<Map<String, Value>, String> {
    fn walk(value: &Value, path: &str) -> Result<(), String> {
        match value {
            Value::Number(number) => {
                if number.as_f64().is_some_and(f64::is_finite) || number.as_f64().is_none() {
                    Ok(())
                } else {
                    Err(format!("Config {path} contains a non-finite number"))
                }
            }
            Value::Array(entries) => {
                for (index, entry) in entries.iter().enumerate() {
                    walk(entry, &format!("{path}[{index}]"))?;
                }
                Ok(())
            }
            Value::Object(object) => {
                for (key, entry) in object {
                    walk(entry, &format!("{path}.{key}"))?;
                }
                Ok(())
            }
            Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        }
    }
    let Some(object) = root.as_object() else {
        return Err("Config $ contains a non-plain root".into());
    };
    walk(root, "$")?;
    Ok(object.clone())
}

/// Layer `over` onto `under`: objects merge recursively, every other value
/// (arrays included) replaces the lower layer wholesale.
pub fn merge_layers(under: &Value, over: &Value) -> Value {
    let (Some(under), Some(over)) = (under.as_object(), over.as_object()) else {
        return over.clone();
    };
    let mut merged = under.clone();
    for (key, value) in over {
        let next = if let Some(current) = merged.get(key) {
            merge_layers(current, value)
        } else {
            value.clone()
        };
        merged.insert(key.clone(), next);
    }
    Value::Object(merged)
}

fn member<'a>(node: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    match node? {
        Value::Object(object) => object.get(key),
        Value::Array(array) => valid_index(key).and_then(|index| array.get(index)),
        _ => None,
    }
}

/// Optimistic concurrency conflict for one namespace write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsConflictError {
    pub ns: String,
    pub expected: u64,
    pub actual: u64,
}

impl Display for SettingsConflictError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "settings namespace '{}' changed concurrently (expected revision {}, actual {})",
            self.ns, self.expected, self.actual
        )
    }
}
impl Error for SettingsConflictError {}

/// In-memory representation of one editable settings namespace. It captures
/// the same write semantics as the Cordis-backed service while keeping the
/// persistence boundary explicit for the native shell.
pub struct SettingsDocument {
    pub ns: String,
    pub schema: SchemaNode,
    pub raw: Value,
    pub inherited: Value,
    revision: u64,
}

impl SettingsDocument {
    pub fn new(ns: impl Into<String>, schema: SchemaNode, raw: Value, inherited: Value) -> Self {
        Self {
            ns: ns.into(),
            schema,
            raw,
            inherited,
            revision: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn check_revision(&self, expected: Option<u64>) -> Result<(), String> {
        if let Some(expected) = expected {
            if expected != self.revision {
                return Err(SettingsConflictError {
                    ns: self.ns.clone(),
                    expected,
                    actual: self.revision,
                }
                .to_string());
            }
        }
        Ok(())
    }

    fn volatile_form(&self) -> Result<SchemaNode, String> {
        volatile_form(&self.schema)
            .ok_or_else(|| format!("Plugin entry \"{}\" has no volatile fields", self.ns))
    }

    fn validate_paths(
        &self,
        value: &Value,
        form: &SchemaNode,
        path: &mut Vec<String>,
    ) -> Result<(), String> {
        let Some(object) = value.as_object() else {
            return Ok(());
        };
        for (key, child) in object {
            path.push(key.clone());
            if is_volatile_path(&self.schema, path) {
                path.pop();
                continue;
            }
            let field = form.dict.get(key);
            if child.is_object() && field.is_some() {
                self.validate_paths(child, field.expect("checked"), path)?;
            } else {
                return Err(format!(
                    "Config field \"{}\" is not volatile",
                    path.join(".")
                ));
            }
            path.pop();
        }
        Ok(())
    }

    fn strip_nonvolatile_preserving_ordinary(
        raw: &Value,
        schema: &SchemaNode,
        form: &SchemaNode,
        path: &mut Vec<String>,
    ) -> Value {
        if is_volatile_path(schema, path) {
            return Value::Object(Map::new());
        }
        let Some(object) = raw.as_object() else {
            return raw.clone();
        };
        let mut result = object.clone();
        for (key, field) in &form.dict {
            path.push(key.clone());
            if is_volatile_path(schema, path) {
                result.remove(key);
            } else if let Some(child) = result.get(key).cloned().filter(|v| v.is_object()) {
                result.insert(
                    key.clone(),
                    Self::strip_nonvolatile_preserving_ordinary(&child, schema, field, path),
                );
            }
            path.pop();
        }
        Value::Object(result)
    }

    fn write_with<F>(
        &mut self,
        expected_revision: Option<u64>,
        paths: &[Vec<String>],
        change: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Value, Value, &SchemaNode) -> Result<Value, String>,
    {
        self.check_revision(expected_revision)?;
        let form = self.volatile_form()?;
        for path in paths {
            if !path.is_empty() && !is_volatile_path(&self.schema, path) {
                return Err(format!(
                    "Config field \"{}\" is not volatile",
                    path.join(".")
                ));
            }
        }
        let current = project_form(&form, &self.raw);
        let base = project_form(&form, &self.inherited);
        let next = change(current, base, &self.schema)?;
        clone_json_shaped(&next)?;
        self.validate_paths(&next, &form, &mut Vec::new())?;
        let preserved = Self::strip_nonvolatile_preserving_ordinary(
            &self.raw,
            &self.schema,
            &form,
            &mut Vec::new(),
        );
        self.raw = merge_layers(&preserved, &next);
        self.revision += 1;
        Ok(())
    }

    /// Merge editable fields into the namespace config.
    pub fn update(&mut self, patch: &Value, expected_revision: Option<u64>) -> Result<(), String> {
        clone_json_shaped(patch)?;
        let input = patch.clone();
        self.write_with(expected_revision, &[], move |current, _, _| {
            Ok(merge_layers(&current, &input))
        })
    }

    /// Reset all live fields, then set the supplied fields; ordinary config is preserved.
    pub fn replace(
        &mut self,
        section: &Value,
        expected_revision: Option<u64>,
    ) -> Result<(), String> {
        clone_json_shaped(section)?;
        let input = section.clone();
        self.write_with(expected_revision, &[], move |_, base, _| {
            Ok(merge_layers(&base, &input))
        })
    }

    /// Apply ordered path edits without restating redacted secrets.
    pub fn mutate(
        &mut self,
        ops: &[SettingsPathOp],
        expected_revision: Option<u64>,
    ) -> Result<(), String> {
        let ops = ops.to_vec();
        let paths: Vec<Vec<String>> = ops
            .iter()
            .map(|op| match op {
                SettingsPathOp::Set { path, .. } | SettingsPathOp::Unset { path } => path.clone(),
            })
            .collect();
        self.write_with(expected_revision, &paths, move |current, base, schema| {
            let mut value = current;
            for op in &ops {
                match op {
                    SettingsPathOp::Set { .. } => {
                        value = Value::Object(apply_path_op(&value, op, schema)?);
                    }
                    SettingsPathOp::Unset { path } => {
                        let parent = path[..path.len().saturating_sub(1)]
                            .iter()
                            .fold(Some(&value), |node, key| member(node, key));
                        if matches!(parent, Some(Value::Array(_))) {
                            value = Value::Object(apply_path_op(&value, op, schema)?);
                            continue;
                        }
                        let inherited = path
                            .iter()
                            .fold(Some(&base), |node, key| member(node, key))
                            .cloned();
                        if let Some(inherited) = inherited {
                            value = Value::Object(apply_path_op(
                                &value,
                                &SettingsPathOp::Set {
                                    path: path.clone(),
                                    value: inherited,
                                },
                                schema,
                            )?);
                        } else {
                            value = Value::Object(apply_path_op(&value, op, schema)?);
                        }
                    }
                }
            }
            Ok(value)
        })
    }
}

/// Client-safe namespace wire view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsNamespaceView {
    pub auto_generate: bool,
    pub ns: String,
    pub schema: Value,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<Value>,
    pub applies: String,
    pub secrets: Vec<RedactedSecret>,
    pub revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> SchemaNode {
        let mut dict = BTreeMap::new();
        dict.insert("apiKey".into(), SchemaNode::secret("string").volatile());
        dict.insert("model".into(), SchemaNode::scalar("string").volatile());
        dict.insert("staticField".into(), SchemaNode::scalar("string"));
        SchemaNode::object(dict)
    }

    #[test]
    fn volatile_form_selects_live_fields_and_secret_redacts() {
        let form = volatile_form(&schema()).unwrap();
        assert!(form.dict.contains_key("apiKey"));
        assert!(form.dict.contains_key("model"));
        assert!(!form.dict.contains_key("staticField"));
        let value = json!({"apiKey":"sk-secret","model":"deepseek"});
        let redacted = redact_secrets(&form, Some(&value));
        assert_eq!(redacted.value.unwrap(), json!({"model":"deepseek"}));
        assert_eq!(
            redacted.secrets,
            vec![RedactedSecret {
                path: vec!["apiKey".into()],
                set: true
            }]
        );
    }

    #[test]
    fn merge_layers_replaces_arrays_and_merges_objects() {
        let under = json!({"a":{"x":1},"arr":[1,2]});
        let over = json!({"a":{"y":2},"arr":[3]});
        assert_eq!(
            merge_layers(&under, &over),
            json!({"a":{"x":1,"y":2},"arr":[3]})
        );
    }

    #[test]
    fn unset_non_array_restores_inherited_value() {
        let mut document = SettingsDocument::new(
            "llm",
            schema(),
            json!({"model":"custom","staticField":"keep"}),
            json!({"model":"base"}),
        );
        document
            .mutate(
                &[SettingsPathOp::Unset {
                    path: vec!["model".into()],
                }],
                Some(0),
            )
            .unwrap();
        assert_eq!(document.raw["model"], "base");
        assert_eq!(document.raw["staticField"], "keep");
        assert_eq!(document.revision(), 1);
    }
}
