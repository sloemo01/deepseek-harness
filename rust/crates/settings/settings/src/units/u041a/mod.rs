//! Settings form/schema machinery and the profile-backed `settings` service.
//!
//! Ports `packages/settings/settings`: volatile-form projection, structural
//! secret redaction, JSON-shaped sparse writes, path mutation, optimistic
//! revisions, presentation policy, loader-settled legacy import, and writes
//! serialized through the owning configuration editor. The runtime catalog and
//! configuration-editor traits below are the explicit native boundary for the
//! Loader facts that TypeScript reads from live fibers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use dsh_boot_config_editor::units::u099a::{Config, Configuration, Editor, Entry};
use dsh_cordis::events::{EVENT_PLANE_SERVICE_KEY, Event, EventError, EventPlane};
use dsh_cordis::js_bridge::parse_entry_yaml;
use dsh_cordis::{Cancellation, Context as CordisContext, ContextError, Plugin};
use dsh_prelude::async_trait;
use dsh_vendor_schemastery::units::u102b::{Schema, SchemaValue};
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

/// Cordis service key published by the oracle service class.
pub const SETTINGS_SERVICE_KEY: &str = "settings";
/// Boot notification that invalidates cached form state in the oracle.
pub const APP_BOOT_CONFIG_RELOAD_EVENT: &str = "app-boot/config-reload";
/// Notification emitted when a form appears, changes, disappears, or changes page policy.
pub const SETTINGS_DOCUMENT_UPDATED_EVENT: &str = "settings/document-updated";

fn is_false(value: &bool) -> bool {
    !*value
}

/// Insertion-ordered object-member relations. JavaScript object key order is
/// observable in schema envelopes, projected form order, and redaction order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaDict(Vec<(String, SchemaNode)>);

impl SchemaDict {
    pub fn insert(&mut self, key: String, node: SchemaNode) {
        if let Some((_, existing)) = self.0.iter_mut().find(|(name, _)| *name == key) {
            *existing = node;
        } else {
            self.0.push((key, node));
        }
    }

    pub fn get(&self, key: &str) -> Option<&SchemaNode> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, node)| node)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut SchemaNode> {
        self.0.iter_mut().map(|(_, node)| node)
    }
}

impl<'a> IntoIterator for &'a SchemaDict {
    type Item = &'a (String, SchemaNode);
    type IntoIter = std::slice::Iter<'a, (String, SchemaNode)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl std::ops::Index<&str> for SchemaDict {
    type Output = SchemaNode;

    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).expect("schema dict member exists")
    }
}

impl From<BTreeMap<String, SchemaNode>> for SchemaDict {
    fn from(value: BTreeMap<String, SchemaNode>) -> Self {
        Self(value.into_iter().collect())
    }
}

impl From<Vec<(String, SchemaNode)>> for SchemaDict {
    fn from(value: Vec<(String, SchemaNode)>) -> Self {
        Self(value)
    }
}

impl FromIterator<(String, SchemaNode)> for SchemaDict {
    fn from_iter<T: IntoIterator<Item = (String, SchemaNode)>>(iter: T) -> Self {
        let mut result = Self::default();
        for (key, node) in iter {
            result.insert(key, node);
        }
        result
    }
}

/// Serializable structural view of the schemastery nodes the settings walker uses.
///
/// Unknown schemastery envelope fields are preserved verbatim. `has_dict` and
/// `has_list` retain the oracle distinction between an absent member and an
/// explicitly empty one, which is observable in `schema.toJSON()` fingerprints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaNode {
    pub node_type: String,
    pub meta: SchemaMeta,
    pub dict: SchemaDict,
    pub inner: Option<Box<SchemaNode>>,
    pub list: Vec<SchemaNode>,
    pub extra: Map<String, Value>,
    pub has_dict: bool,
    pub has_list: bool,
}

/// Schema metadata load-bearing for forms and redaction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub volatile: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Serialize for SchemaNode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        encode_schema_envelope(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SchemaNode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let object = Map::<String, Value>::deserialize(deserializer)?;
        let mut object = if object.contains_key("refs") && object.contains_key("uid") {
            inline_schema_envelope(&object).map_err(serde::de::Error::custom)?
        } else {
            object
        };
        let node_type = object
            .remove("type")
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let meta = match object.remove("meta") {
            Some(value) => serde_json::from_value(value).map_err(serde::de::Error::custom)?,
            None => SchemaMeta::default(),
        };
        let has_dict = object.contains_key("dict");
        let dict = match object.remove("dict") {
            Some(Value::Object(entries)) => entries
                .into_iter()
                .map(|(key, value)| {
                    serde_json::from_value(value)
                        .map(|node| (key, node))
                        .map_err(serde::de::Error::custom)
                })
                .collect::<Result<Vec<_>, D::Error>>()?,
            Some(value) => {
                return Err(serde::de::Error::custom(format!(
                    "schema dict must be an object, got {value}"
                )));
            }
            None => Vec::new(),
        };
        let inner = match object.remove("inner") {
            Some(Value::Null) | None => None,
            Some(value) => Some(Box::new(
                serde_json::from_value(value).map_err(serde::de::Error::custom)?,
            )),
        };
        let has_list = object.contains_key("list");
        let list = match object.remove("list") {
            Some(Value::Array(entries)) => entries
                .into_iter()
                .map(serde_json::from_value)
                .collect::<Result<Vec<_>, _>>()
                .map_err(serde::de::Error::custom)?,
            Some(value) => {
                return Err(serde::de::Error::custom(format!(
                    "schema list must be an array, got {value}"
                )));
            }
            None => Vec::new(),
        };
        Ok(Self {
            node_type,
            meta,
            dict: dict.into_iter().collect(),
            inner,
            list,
            extra: object,
            has_dict,
            has_list,
        })
    }
}

fn schema_ref_key(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|uid| uid.to_string())
        .or_else(|| value.as_i64().map(|uid| uid.to_string()))
}

fn inline_schema_envelope(envelope: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let refs = envelope
        .get("refs")
        .and_then(Value::as_object)
        .ok_or_else(|| "schema refs must be an object".to_owned())?;
    let root = envelope
        .get("uid")
        .and_then(schema_ref_key)
        .ok_or_else(|| "schema envelope uid must be a reference".to_owned())?;

    fn inline_ref(
        refs: &Map<String, Value>,
        key: &str,
        visiting: &mut Vec<String>,
    ) -> Result<Value, String> {
        if visiting.iter().any(|item| item == key) {
            return Err(format!(
                "recursive schema reference {key} cannot be represented as a tree"
            ));
        }
        let object = refs
            .get(key)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("schema reference {key} is missing"))?
            .clone();
        visiting.push(key.to_owned());
        let mut out = object;
        if let Some(dict) = out.get("dict").and_then(Value::as_object).cloned() {
            let mut inlined = Map::new();
            for (name, reference) in dict {
                let reference = schema_ref_key(&reference)
                    .ok_or_else(|| format!("schema dict member {name} is not a reference"))?;
                inlined.insert(name, inline_ref(refs, &reference, visiting)?);
            }
            out.insert("dict".into(), Value::Object(inlined));
        }
        if let Some(inner) = out.get("inner").cloned() {
            let reference = schema_ref_key(&inner)
                .ok_or_else(|| "schema inner is not a reference".to_owned())?;
            out.insert("inner".into(), inline_ref(refs, &reference, visiting)?);
        }
        if let Some(list) = out.get("list").and_then(Value::as_array).cloned() {
            let mut inlined = Vec::with_capacity(list.len());
            for reference in list {
                let reference = schema_ref_key(&reference)
                    .ok_or_else(|| "schema list member is not a reference".to_owned())?;
                inlined.push(inline_ref(refs, &reference, visiting)?);
            }
            out.insert("list".into(), Value::Array(inlined));
        }
        if let Some(skey) = out.get("sKey").cloned()
            && let Some(reference) = schema_ref_key(&skey)
        {
            out.insert("sKey".into(), inline_ref(refs, &reference, visiting)?);
        }
        if let Ok(uid) = key.parse::<u64>() {
            out.insert("uid".into(), json!(uid));
        }
        visiting.pop();
        Ok(Value::Object(out))
    }

    let mut visiting = Vec::new();
    inline_ref(refs, &root, &mut visiting)?
        .as_object()
        .cloned()
        .ok_or_else(|| "schema root must be an object".to_owned())
}

fn encode_schema_envelope(root: &SchemaNode) -> Value {
    fn encode_node(
        node: &SchemaNode,
        refs: &mut Map<String, Value>,
        next_uid: &mut u64,
        used_uids: &mut HashSet<u64>,
    ) -> u64 {
        let uid = node
            .extra
            .get("uid")
            .and_then(Value::as_u64)
            .filter(|uid| !used_uids.contains(uid))
            .unwrap_or_else(|| {
                while used_uids.contains(next_uid) {
                    *next_uid += 1;
                }
                *next_uid
            });
        used_uids.insert(uid);
        let mut object = node.extra.clone();
        object.remove("uid");
        object.insert("type".into(), json!(node.node_type));
        object.insert(
            "meta".into(),
            serde_json::to_value(&node.meta).unwrap_or(Value::Object(Map::new())),
        );
        if node.has_dict {
            let mut dict = Map::new();
            for (key, child) in &node.dict {
                dict.insert(
                    key.clone(),
                    json!(encode_node(child, refs, next_uid, used_uids)),
                );
            }
            object.insert("dict".into(), Value::Object(dict));
        }
        if let Some(inner) = &node.inner {
            object.insert(
                "inner".into(),
                json!(encode_node(inner, refs, next_uid, used_uids)),
            );
        }
        if node.has_list {
            let list = node
                .list
                .iter()
                .map(|child| json!(encode_node(child, refs, next_uid, used_uids)))
                .collect();
            object.insert("list".into(), Value::Array(list));
        }
        if let Some(skey) = object.get("sKey").cloned()
            && skey.is_object()
            && let Ok(skey) = serde_json::from_value::<SchemaNode>(skey)
        {
            object.insert(
                "sKey".into(),
                json!(encode_node(&skey, refs, next_uid, used_uids)),
            );
        }
        refs.insert(uid.to_string(), Value::Object(object));
        uid
    }

    let mut refs = Map::new();
    let mut next_uid = 1;
    let mut used_uids = HashSet::new();
    let uid = encode_node(root, &mut refs, &mut next_uid, &mut used_uids);
    json!({ "uid": uid, "refs": refs })
}

impl SchemaNode {
    pub fn object(dict: impl Into<SchemaDict>) -> Self {
        let mut meta = SchemaMeta::default();
        meta.default = Some(Value::Object(Map::new()));
        Self {
            node_type: "object".into(),
            meta,
            dict: dict.into(),
            has_dict: true,
            ..Default::default()
        }
    }

    pub fn array(inner: SchemaNode) -> Self {
        let mut meta = SchemaMeta::default();
        meta.default = Some(Value::Array(Vec::new()));
        Self {
            node_type: "array".into(),
            meta,
            inner: Some(Box::new(inner)),
            ..Default::default()
        }
    }

    pub fn dict(inner: SchemaNode) -> Self {
        let mut meta = SchemaMeta::default();
        meta.default = Some(Value::Object(Map::new()));
        Self {
            node_type: "dict".into(),
            meta,
            inner: Some(Box::new(inner)),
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

    /// Schemastery's wire envelope (`{ uid, refs }`). The structural tree is
    /// reference-numbered here because that is the shape schema.toJSON() sends
    /// to settings clients; unknown node fields are preserved in each ref.
    pub fn to_json_value(&self) -> Value {
        encode_schema_envelope(self)
    }

    /// Decode a serialized schemastery envelope into the structural walker view.
    pub fn from_json_value(value: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }

    /// Snapshot a native executable schemastery graph.
    pub fn from_native(schema: &Schema) -> Self {
        Self::from_json_value(schema.to_json())
            .expect("native schema JSON uses the schema envelope")
    }
}

/// A schema as the live runtime exposes it. Native graphs retain executable
/// validation; serialized graphs retain every structural fact available across
/// the JavaScript bridge.
#[derive(Debug, Clone)]
pub enum SettingsSchema {
    Native(Schema),
    Serialized(SchemaNode),
}

impl SettingsSchema {
    pub fn node(&self) -> SchemaNode {
        match self {
            Self::Native(schema) => SchemaNode::from_native(schema),
            Self::Serialized(node) => node.clone(),
        }
    }

    pub fn schema_json(&self) -> Value {
        match self {
            Self::Native(schema) => SchemaNode::from_native(schema).to_json_value(),
            Self::Serialized(node) => node.to_json_value(),
        }
    }

    /// Validate and normalize one inherited layer as Cordis `resolveConfig` does.
    /// Serialized graphs cannot execute callbacks; their boundary returns the
    /// input unchanged, exactly as a schema-less runtime would.
    pub fn resolve_config(&self, config: &Config) -> Result<Value, String> {
        match self {
            Self::Native(schema) => schema
                .validate_json(&Value::Object(config.clone()))
                .map(|value| value.snapshot_json())
                .map_err(|error| error.to_string()),
            Self::Serialized(_) => Ok(Value::Object(config.clone())),
        }
    }
}

/// Effective plugin configuration as the runtime owns it. Native values keep
/// their volatile references live until the form projects them.
#[derive(Debug, Clone)]
pub enum EffectiveConfig {
    Json(Value),
    Native(SchemaValue),
}

impl EffectiveConfig {
    /// Resolve volatile references and detach ordinary data, the native
    /// equivalent of oracle `plainConfig`.
    pub fn plain(&self) -> Value {
        match self {
            Self::Json(value) => plain_config(value),
            Self::Native(value) => value.snapshot_json(),
        }
    }
}

impl From<Value> for EffectiveConfig {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<SchemaValue> for EffectiveConfig {
    fn from(value: SchemaValue) -> Self {
        Self::Native(value)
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
                let stripped = match node.inner.as_deref() {
                    Some(inner) => walk_redaction(inner, Some(entry), path, secrets),
                    None => Some(entry.clone()),
                };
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
                let stripped = match node.inner.as_deref() {
                    Some(inner) => walk_redaction(inner, Some(entry), path, secrets),
                    None => Some(entry.clone()),
                };
                path.pop();
                // JavaScript preserves the array length with an `undefined` hole.
                // JSON has no hole value; null is the closest wire-safe occupant.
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

/// Detach ordinary JSON configuration. Native volatile values are resolved by
/// [`EffectiveConfig::plain`] before conversion to JSON.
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
    let mut dict = SchemaDict::default();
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
                if number.as_f64().is_some_and(|number| number.is_finite()) {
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

impl SettingsConflictError {
    pub const CODE: &'static str = "SETTINGS_CONFLICT";
}

impl Display for SettingsConflictError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "settings namespace \"{}\" changed since it was read (expected revision {}, now {})",
            self.ns, self.expected, self.actual
        )
    }
}
impl Error for SettingsConflictError {}

/// All settings-service failures. Conflict is typed because wire owners map it
/// to a distinct outcome; every other oracle rejection crosses by message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    Conflict(SettingsConflictError),
    Rejected(String),
}

impl SettingsError {
    pub fn rejected(message: impl Into<String>) -> Self {
        Self::Rejected(message.into())
    }

    pub fn message(&self) -> String {
        match self {
            Self::Conflict(error) => error.to_string(),
            Self::Rejected(message) => message.clone(),
        }
    }
}

impl Display for SettingsError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}
impl Error for SettingsError {}

/// Opaque owner identity for per-plugin-instance presentation policy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PresentationOwner(String);

impl PresentationOwner {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Loader fiber states mirrored for filtering active configurable entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsEntryState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposed,
    Unloading,
}

/// Live Loader facts for one unique configuration-editor entry.
///
/// `raw_config` is the composed raw entry config (the oracle's
/// `entry.options.config`), while `effective_config` is the live validated
/// config. Keeping both distinct is essential: volatile references in the
/// effective value belong to the running plugin and may not be recreated by
/// revalidating raw input.
#[derive(Debug, Clone)]
pub struct SettingsRuntimeEntry {
    pub uid: u64,
    pub schema: Option<SettingsSchema>,
    pub raw_config: Config,
    pub effective_config: EffectiveConfig,
    pub state: SettingsEntryState,
    pub has_runtime: bool,
    pub presentation_owner: PresentationOwner,
}

impl SettingsRuntimeEntry {
    pub fn active(
        uid: u64,
        schema: SettingsSchema,
        raw_config: Config,
        effective_config: EffectiveConfig,
        presentation_owner: PresentationOwner,
    ) -> Self {
        Self {
            uid,
            schema: Some(schema),
            raw_config,
            effective_config,
            state: SettingsEntryState::Active,
            has_runtime: true,
            presentation_owner,
        }
    }
}

/// Native Loader catalog consumed by the settings service.
///
/// Lookup must use the exact editor entry revision, not only its id: a
/// replaced fiber must never contribute its schema or value to the successor.
#[async_trait]
pub trait SettingsRuntimeCatalog: Send + Sync {
    fn entry(&self, entry: &Entry) -> Option<SettingsRuntimeEntry>;

    /// Evaluate loader `!!js` nodes in one inherited layer. Oracle evaluation
    /// is synchronous; native integrations either pre-resolve asynchronous
    /// bridges before publishing a catalog revision or implement a synchronous
    /// evaluator here. The default handles expression-free JSON unchanged.
    fn interpolate(&self, inherited: Config) -> Result<Config, String> {
        Ok(inherited)
    }

    /// Completes after the Loader has settled every startup entry.
    async fn await_loader(&self) {}
}

/// Revision-aware in-memory catalog used by native composition owners and tests.
#[derive(Default)]
pub struct MapSettingsRuntimeCatalog {
    entries: RwLock<HashMap<(String, u64), SettingsRuntimeEntry>>,
}

impl MapSettingsRuntimeCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn upsert(&self, entry: &Entry, runtime: SettingsRuntimeEntry) {
        self.entries
            .write()
            .expect("settings runtime catalog poisoned")
            .insert((entry.id.clone(), entry.revision), runtime);
    }

    pub fn remove(&self, entry: &Entry) {
        self.entries
            .write()
            .expect("settings runtime catalog poisoned")
            .remove(&(entry.id.clone(), entry.revision));
    }
}

#[async_trait]
impl SettingsRuntimeCatalog for MapSettingsRuntimeCatalog {
    fn entry(&self, entry: &Entry) -> Option<SettingsRuntimeEntry> {
        self.entries
            .read()
            .expect("settings runtime catalog poisoned")
            .get(&(entry.id.clone(), entry.revision))
            .cloned()
    }
}

/// Change callback passed through the persistence boundary.
pub type SettingsEditChange =
    Box<dyn FnOnce(Config, Config) -> Result<Config, String> + Send + 'static>;

/// The persistence boundary exactly as Settings consumes `configEditor`.
/// Implementations must serialize edits, validate against the live plugin,
/// persist the profile patch atomically, reconcile the Loader, and roll back
/// the document when reconciliation fails.
#[async_trait]
pub trait SettingsConfigEditor: Send + Sync {
    fn entries(&self) -> Vec<Entry>;
    fn configuration(&self) -> Result<Vec<Configuration>, String>;
    fn document_path(&self) -> PathBuf;
    async fn edit(&self, entry: &Entry, change: SettingsEditChange) -> Result<(), String>;
}

#[async_trait]
impl SettingsConfigEditor for Editor {
    fn entries(&self) -> Vec<Entry> {
        Editor::entries(self)
    }

    fn configuration(&self) -> Result<Vec<Configuration>, String> {
        Editor::configuration(self).map_err(|error| format!("{error:#}"))
    }

    fn document_path(&self) -> PathBuf {
        Editor::document_path(self).to_path_buf()
    }

    async fn edit(&self, entry: &Entry, change: SettingsEditChange) -> Result<(), String> {
        Editor::edit(self, entry, move |raw, inherited| {
            change(raw, inherited).map_err(dsh_prelude::anyhow::Error::msg)
        })
        .await
        .map_err(|error| format!("{error:#}"))
    }
}

/// Profile facts used by legacy import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsProfileContext {
    pub name: String,
    pub home: PathBuf,
}

/// Payload of `settings/document-updated` on the native event plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsDocumentUpdated {
    pub ns: String,
    pub revision: u64,
}

/// Event sink used by the service. Cordis composition installs the event-plane
/// implementation; tests can observe calls through the same seam.
pub trait SettingsEventSink: Send + Sync {
    fn document_updated(&self, event: &SettingsDocumentUpdated) -> Result<(), String>;
}

/// Event sink for isolated service instances.
pub struct NullSettingsEventSink;

impl SettingsEventSink for NullSettingsEventSink {
    fn document_updated(&self, _event: &SettingsDocumentUpdated) -> Result<(), String> {
        Ok(())
    }
}

/// Native Cordis event-plane adapter for `settings/document-updated`.
pub struct CordisSettingsEventSink {
    event: Arc<Event<SettingsDocumentUpdated>>,
}

impl CordisSettingsEventSink {
    pub fn new(plane: &EventPlane) -> Self {
        Self {
            event: plane.event::<SettingsDocumentUpdated>(SETTINGS_DOCUMENT_UPDATED_EVENT),
        }
    }

    pub fn event(&self) -> Arc<Event<SettingsDocumentUpdated>> {
        self.event.clone()
    }
}

impl SettingsEventSink for CordisSettingsEventSink {
    fn document_updated(&self, event: &SettingsDocumentUpdated) -> Result<(), String> {
        self.event.emit(event).map_err(|error| error.to_string())
    }
}

/// Localized logging boundary mirroring `ctx.logger`.
pub trait SettingsLogger: Send + Sync {
    fn info(&self, message: &str);
    fn warn(&self, message: &str);
    fn error(&self, message: &str);
}

/// `tracing` implementation used in production composition.
pub struct TracingSettingsLogger;

impl SettingsLogger for TracingSettingsLogger {
    fn info(&self, message: &str) {
        dsh_prelude::tracing::info!("{message}");
    }

    fn warn(&self, message: &str) {
        dsh_prelude::tracing::warn!("{message}");
    }

    fn error(&self, message: &str) {
        dsh_prelude::tracing::error!("{message}");
    }
}

/// Wire readers always request secret redaction; local readers may opt out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SettingsDescribeOptions {
    pub redact_secrets: bool,
}

/// When the owner applies configuration changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingsApplies {
    Live,
}

/// One Loader entry's live Config fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDescriptor {
    pub ns: String,
    pub auto_generate: bool,
    pub schema: Value,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<Value>,
    pub revision: u64,
    pub applies: SettingsApplies,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Vec<RedactedSecret>>,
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

#[derive(Debug, Clone)]
struct RevisionState {
    raw: Option<String>,
    revision: u64,
    ns: String,
    auto_generate: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsPresentation {
    pub auto: Option<bool>,
}

impl SettingsPresentation {
    pub fn auto(auto: bool) -> Self {
        Self { auto: Some(auto) }
    }
}

struct PresentationRegistration {
    auto: Option<bool>,
    token: u64,
}

static NEXT_PRESENTATION_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Reversible presentation-policy registration. Only the exact registration
/// removes itself; disposing a stale closure after re-registration is a no-op,
/// matching the oracle's policy-identity check.
pub struct PresentationDisposer {
    service: Weak<SettingsForms>,
    owner: PresentationOwner,
    token: u64,
    active: AtomicBool,
}

impl PresentationDisposer {
    pub fn dispose(&self) -> bool {
        if !self.active.swap(false, Ordering::SeqCst) {
            return false;
        }
        let Some(service) = self.service.upgrade() else {
            return false;
        };
        let removed = {
            let mut presentations = service
                .presentations
                .lock()
                .expect("settings presentations poisoned");
            if presentations
                .get(&self.owner)
                .is_some_and(|registration| registration.token == self.token)
            {
                presentations.remove(&self.owner);
                true
            } else {
                false
            }
        };
        if removed {
            service.invalidate();
        }
        removed
    }
}

fn object_value(object: Config) -> Value {
    Value::Object(object)
}

fn expect_object(value: Value) -> Result<Config, String> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err("Config root must be a plain object".into()),
    }
}

fn validate_write_paths(
    value: &Map<String, Value>,
    node: &SchemaNode,
    schema: &SchemaNode,
    path: &mut Vec<String>,
) -> Result<(), String> {
    for (key, child) in value {
        path.push(key.clone());
        if is_volatile_path(schema, path) {
            path.pop();
            continue;
        }
        let field = node.dict.get(key);
        if child.is_object() && field.is_some() {
            validate_write_paths(
                child.as_object().expect("checked object"),
                field.expect("checked field"),
                schema,
                path,
            )?;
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

fn strip_nonvolatile(
    value: &Map<String, Value>,
    node: &SchemaNode,
    schema: &SchemaNode,
    path: &mut Vec<String>,
) -> Map<String, Value> {
    if is_volatile_path(schema, path) {
        return Map::new();
    }
    let mut result = value.clone();
    for (key, field) in &node.dict {
        path.push(key.clone());
        if is_volatile_path(schema, path) {
            result.remove(key);
        } else if let Some(child) = result.get(key).and_then(Value::as_object) {
            let stripped = strip_nonvolatile(child, field, schema, path);
            result.insert(key.clone(), Value::Object(stripped));
        }
        path.pop();
    }
    result
}

/// The profile-backed settings service. Instances are shared because writes
/// re-enter `describe` inside the editor transaction and invalidation is
/// scheduled asynchronously, exactly as the oracle's service instance does.
pub struct SettingsForms {
    editor: Arc<dyn SettingsConfigEditor>,
    runtime: Arc<dyn SettingsRuntimeCatalog>,
    profile: SettingsProfileContext,
    events: Arc<dyn SettingsEventSink>,
    logger: Arc<dyn SettingsLogger>,
    revisions: Mutex<IndexMap<String, RevisionState>>,
    presentations: Mutex<HashMap<PresentationOwner, PresentationRegistration>>,
    cancellation: Mutex<Option<Cancellation>>,
    closed: AtomicBool,
    scheduled: AtomicBool,
}

impl SettingsForms {
    pub fn new(
        editor: Arc<dyn SettingsConfigEditor>,
        runtime: Arc<dyn SettingsRuntimeCatalog>,
        profile: SettingsProfileContext,
        events: Arc<dyn SettingsEventSink>,
        logger: Arc<dyn SettingsLogger>,
    ) -> Arc<Self> {
        Arc::new(Self {
            editor,
            runtime,
            profile,
            events,
            logger,
            revisions: Mutex::new(IndexMap::new()),
            presentations: Mutex::new(HashMap::new()),
            cancellation: Mutex::new(None),
            closed: AtomicBool::new(false),
            scheduled: AtomicBool::new(false),
        })
    }

    fn inactive(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
            || self
                .cancellation
                .lock()
                .expect("settings cancellation poisoned")
                .as_ref()
                .is_some_and(Cancellation::is_cancelled)
    }

    /// Register the service lifetime and config-reload invalidation on a
    /// native Cordis activation, then schedule the loader-settled legacy import.
    pub fn install_lifecycle(self: &Arc<Self>, ctx: &CordisContext) -> Result<(), ContextError> {
        let service = Arc::clone(self);
        ctx.effect(move || async move {
            service.closed.store(true, Ordering::SeqCst);
        })?;
        if let Some(plane) = ctx.get::<EventPlane>(EVENT_PLANE_SERVICE_KEY) {
            let reload = plane.event::<()>(APP_BOOT_CONFIG_RELOAD_EVENT);
            let service = Arc::clone(self);
            reload.on(ctx, false, move |_input: &()| {
                service.invalidate();
                Ok::<(), EventError>(())
            })?;
        }

        // Cancellation starts before teardown effects are awaited. Keep the
        // handle itself so queued microtask-equivalents observe the oracle's
        // inactive-fiber state synchronously, independent of effect ordering.
        let cancellation = ctx.cancellation();
        *self
            .cancellation
            .lock()
            .expect("settings cancellation poisoned") = Some(cancellation.clone());

        let runtime = self.runtime.clone();
        let service = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            runtime.await_loader().await;
            if service.inactive() {
                return;
            }
            if let Err(error) = service.import_legacy_document().await {
                service.logger.error(&error.message());
            }
        });
        Ok(())
    }

    /// Mark the service closed. Cordis teardown normally owns this transition.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Register automatic-page policy for one plugin instance.
    pub fn configure(
        self: &Arc<Self>,
        presentation: SettingsPresentation,
        owner: PresentationOwner,
    ) -> Result<PresentationDisposer, SettingsError> {
        let token = NEXT_PRESENTATION_TOKEN.fetch_add(1, Ordering::Relaxed);
        {
            let mut presentations = self
                .presentations
                .lock()
                .expect("settings presentations poisoned");
            if presentations.contains_key(&owner) {
                return Err(SettingsError::rejected(
                    "Settings presentation is already configured for this plugin instance",
                ));
            }
            presentations.insert(
                owner.clone(),
                PresentationRegistration {
                    auto: presentation.auto,
                    token,
                },
            );
        }
        self.invalidate();
        Ok(PresentationDisposer {
            service: Arc::downgrade(self),
            owner,
            token,
            active: AtomicBool::new(true),
        })
    }

    /// Coalesce a form refresh onto the async task queue. Disposal and an
    /// inactive owner suppress the queued publication, matching `queueMicrotask`.
    pub fn invalidate(self: &Arc<Self>) {
        if self.inactive() || self.scheduled.swap(true, Ordering::SeqCst) {
            return;
        }
        let service = Arc::clone(self);
        let refresh = move || {
            service.scheduled.store(false, Ordering::SeqCst);
            if service.inactive() {
                return;
            }
            if let Err(error) = service.describe(SettingsDescribeOptions::default()) {
                service.logger.error(&error.message());
            }
        };
        if let Ok(handle) = dsh_prelude::tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                dsh_prelude::tokio::task::yield_now().await;
                refresh();
            });
        } else {
            // `configure` and its disposer are synchronous oracle APIs. Outside
            // an executor there is no microtask queue to join; run the same
            // coalesced refresh synchronously rather than panicking or dropping it.
            refresh();
        }
    }

    /// Whether the active profile accepts form edits.
    pub fn writable(&self) -> bool {
        true
    }

    /// Current profile patch shown by the native configuration editor.
    pub fn document_path(&self) -> PathBuf {
        self.editor.document_path()
    }

    /// Locate the profile patch for native editing.
    pub async fn prepare_document(&self) -> Result<PathBuf, SettingsError> {
        Ok(self.document_path())
    }

    fn emit_later(&self, emissions: Vec<SettingsDocumentUpdated>) -> Result<(), SettingsError> {
        for event in emissions {
            self.events
                .document_updated(&event)
                .map_err(SettingsError::Rejected)?;
        }
        Ok(())
    }

    /// Read active plugin schemas and their live values.
    pub fn describe(
        &self,
        options: SettingsDescribeOptions,
    ) -> Result<Vec<SettingsDescriptor>, SettingsError> {
        let rows = self
            .editor
            .configuration()
            .map_err(SettingsError::Rejected)?;
        let mut active = HashSet::new();
        let mut emissions = Vec::new();
        let mut descriptors = Vec::new();
        {
            let mut revisions = self.revisions.lock().expect("settings revisions poisoned");
            for row in rows {
                let Some(runtime_entry) = self.runtime.entry(&row.entry) else {
                    continue;
                };
                if !runtime_entry.has_runtime || runtime_entry.state != SettingsEntryState::Active {
                    continue;
                }
                let Some(schema) = runtime_entry.schema.clone() else {
                    continue;
                };
                let schema_node = schema.node();
                let Some(form) = volatile_form(&schema_node) else {
                    continue;
                };
                active.insert(row.entry.id.clone());
                let schema_json = schema.schema_json();
                let raw_fingerprint = serde_json::to_string(&Value::Array(vec![
                    json!(runtime_entry.uid),
                    schema_json,
                    Value::Object(runtime_entry.raw_config.clone()),
                ]))
                .expect("settings fingerprint is JSON");
                let auto_generate = {
                    let presentations = self
                        .presentations
                        .lock()
                        .expect("settings presentations poisoned");
                    presentations
                        .get(&runtime_entry.presentation_owner)
                        .and_then(|registration| registration.auto)
                        .unwrap_or(true)
                };
                let previous = revisions.get(&row.entry.id).cloned();
                let revision = previous.as_ref().map_or(0, |previous| {
                    previous.revision
                        + usize::from(previous.raw.as_deref() != Some(&raw_fingerprint)) as u64
                });
                revisions.insert(
                    row.entry.id.clone(),
                    RevisionState {
                        raw: Some(raw_fingerprint.clone()),
                        revision,
                        ns: row.entry.id.clone(),
                        auto_generate,
                    },
                );
                if previous
                    .as_ref()
                    .is_none_or(|previous| previous.raw.as_deref() != Some(&raw_fingerprint))
                    || previous
                        .as_ref()
                        .is_some_and(|previous| previous.auto_generate != auto_generate)
                {
                    emissions.push(SettingsDocumentUpdated {
                        ns: row.entry.id.clone(),
                        revision,
                    });
                }

                let value = project_form(&form, &runtime_entry.effective_config.plain());
                let interpolated = self
                    .runtime
                    .interpolate(row.inherited.clone())
                    .map_err(SettingsError::Rejected)?;
                let resolved = schema
                    .resolve_config(&interpolated)
                    .unwrap_or_else(|_| object_value(interpolated.clone()));
                let base = project_form(&form, &plain_config(&resolved));
                let user = project_form(&form, &object_value(row.r#override));
                let redacted = redact_secrets(&form, Some(&value));
                let (value, base, user, secrets) = if options.redact_secrets {
                    (
                        redacted.value.unwrap_or(Value::Null),
                        redact_secrets(&form, Some(&base)).value,
                        redact_secrets(&form, Some(&user)).value,
                        Some(redacted.secrets),
                    )
                } else {
                    (value, Some(base), Some(user), None)
                };
                descriptors.push(SettingsDescriptor {
                    auto_generate,
                    ns: row.entry.id,
                    schema: form.to_json_value(),
                    revision,
                    applies: SettingsApplies::Live,
                    value,
                    base,
                    user,
                    secrets,
                });
            }

            let disappeared: Vec<(String, RevisionState)> = revisions
                .iter()
                .filter(|(id, previous)| !active.contains(*id) && previous.raw.is_some())
                .map(|(id, previous)| (id.clone(), previous.clone()))
                .collect();
            for (id, previous) in disappeared {
                let revision = previous.revision + 1;
                revisions.insert(
                    id,
                    RevisionState {
                        raw: None,
                        revision,
                        ns: previous.ns.clone(),
                        auto_generate: previous.auto_generate,
                    },
                );
                emissions.push(SettingsDocumentUpdated {
                    ns: previous.ns,
                    revision,
                });
            }
        }
        self.emit_later(emissions)?;
        Ok(descriptors)
    }

    /// Merge editable fields into an entry's config.
    pub async fn update(
        self: &Arc<Self>,
        ns: &str,
        patch: Config,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsError> {
        self.update_value(ns, object_value(patch), expected_revision)
            .await
    }

    async fn update_value(
        self: &Arc<Self>,
        ns: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsError> {
        let input = clone_json_shaped(&patch).map_err(SettingsError::Rejected)?;
        self.write(
            ns,
            move |current, _base, _schema| Ok(merge_layers(&current, &object_value(input))),
            expected_revision,
            Vec::new(),
        )
        .await
    }

    /// Reset all live fields, then set the supplied fields; ordinary config is preserved.
    pub async fn replace(
        self: &Arc<Self>,
        ns: &str,
        section: Config,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsError> {
        let input = clone_json_shaped(&object_value(section)).map_err(SettingsError::Rejected)?;
        self.write(
            ns,
            move |_current, base, _schema| Ok(merge_layers(&base, &object_value(input))),
            expected_revision,
            Vec::new(),
        )
        .await
    }

    /// Apply field edits without restating redacted secrets; unsetting an array
    /// index removes its element, while other unsets restore the inherited value.
    pub async fn mutate(
        self: &Arc<Self>,
        ns: &str,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsError> {
        let paths = ops
            .iter()
            .map(|op| match op {
                SettingsPathOp::Set { path, .. } | SettingsPathOp::Unset { path } => path.clone(),
            })
            .collect::<Vec<_>>();
        self.write(
            ns,
            move |current, base, schema| {
                let mut value = current;
                for op in &ops {
                    match op {
                        SettingsPathOp::Set { .. } => {
                            value = object_value(apply_path_op(&value, op, &schema)?);
                        }
                        SettingsPathOp::Unset { path } => {
                            let parent = path[..path.len().saturating_sub(1)]
                                .iter()
                                .fold(Some(&value), |node, key| member(node, key));
                            if matches!(parent, Some(Value::Array(_))) {
                                value = object_value(apply_path_op(&value, op, &schema)?);
                                continue;
                            }
                            let inherited = path
                                .iter()
                                .fold(Some(&base), |node, key| member(node, key))
                                .cloned();
                            if let Some(inherited) = inherited {
                                value = object_value(apply_path_op(
                                    &value,
                                    &SettingsPathOp::Set {
                                        path: path.clone(),
                                        value: inherited,
                                    },
                                    &schema,
                                )?);
                            } else {
                                value = object_value(apply_path_op(&value, op, &schema)?);
                            }
                        }
                    }
                }
                Ok(value)
            },
            expected_revision,
            paths,
        )
        .await
    }

    async fn write<F>(
        self: &Arc<Self>,
        ns: &str,
        change: F,
        expected_revision: Option<u64>,
        paths: Vec<Vec<String>>,
    ) -> Result<(), SettingsError>
    where
        F: FnOnce(Value, Value, SchemaNode) -> Result<Value, String> + Send + 'static,
    {
        let entry = self
            .editor
            .entries()
            .into_iter()
            .find(|entry| entry.id == ns);
        let runtime_entry = entry.as_ref().and_then(|entry| self.runtime.entry(entry));
        let schema = runtime_entry
            .as_ref()
            .and_then(|entry| entry.schema.clone());
        let (entry, schema) = match (entry, schema) {
            (Some(entry), Some(schema)) => (entry, schema),
            _ => {
                return Err(SettingsError::rejected(format!(
                    "No configurable plugin entry \"{ns}\""
                )));
            }
        };
        let schema_node = schema.node();
        let Some(form) = volatile_form(&schema_node) else {
            return Err(SettingsError::rejected(format!(
                "Plugin entry \"{ns}\" has no volatile fields"
            )));
        };
        for path in &paths {
            if !path.is_empty() && !is_volatile_path(&schema_node, path) {
                return Err(SettingsError::rejected(format!(
                    "Config field \"{}\" is not volatile",
                    path.join(".")
                )));
            }
        }

        let service = Arc::clone(self);
        let ns_owned = ns.to_owned();
        let conflict = Arc::new(Mutex::new(None::<SettingsConflictError>));
        let conflict_in_edit = conflict.clone();
        let edit_change: SettingsEditChange = Box::new(move |raw, inherited| {
            let descriptor = service
                .describe(SettingsDescribeOptions::default())
                .map_err(|error| error.message())?
                .into_iter()
                .find(|row| row.ns == ns_owned);
            let Some(descriptor) = descriptor else {
                return Err(format!(
                    "Plugin entry \"{ns_owned}\" is no longer configurable"
                ));
            };
            if let Some(expected) = expected_revision {
                if descriptor.revision != expected {
                    let error = SettingsConflictError {
                        ns: ns_owned.clone(),
                        expected,
                        actual: descriptor.revision,
                    };
                    *conflict_in_edit
                        .lock()
                        .expect("settings conflict slot poisoned") = Some(error.clone());
                    return Err(error.to_string());
                }
            }
            let raw_value = object_value(raw);
            let inherited_value = object_value(inherited);
            let current = project_form(&form, &raw_value);
            let base = project_form(&form, &inherited_value);
            let next = clone_json_shaped(&change(current, base, schema_node.clone())?)?;
            validate_write_paths(&next, &form, &schema_node, &mut Vec::new())?;
            let stripped = strip_nonvolatile(
                raw_value.as_object().expect("config root object"),
                &form,
                &schema_node,
                &mut Vec::new(),
            );
            expect_object(merge_layers(&Value::Object(stripped), &Value::Object(next)))
        });
        if let Err(message) = self.editor.edit(&entry, edit_change).await {
            if let Some(conflict) = conflict
                .lock()
                .expect("settings conflict slot poisoned")
                .take()
            {
                return Err(SettingsError::Conflict(conflict));
            }
            return Err(SettingsError::Rejected(message));
        }
        self.describe(SettingsDescribeOptions::default())?;
        Ok(())
    }

    /// Move the sections of the removed `settings.yaml` into the active profile.
    /// The document is renamed before the first write, so a partial import never repeats.
    pub async fn import_legacy_document(self: &Arc<Self>) -> Result<(), SettingsError> {
        let path = self.profile.home.join("settings.yaml");
        if dsh_prelude::tokio::fs::metadata(&path).await.is_err() {
            return Ok(());
        }
        let imported = path.with_extension("yaml.imported");
        dsh_prelude::tokio::fs::rename(&path, &imported)
            .await
            .map_err(|error| {
                SettingsError::rejected(format!(
                    "rename {} to {}: {error}",
                    path.display(),
                    imported.display()
                ))
            })?;
        let text = dsh_prelude::tokio::fs::read_to_string(&imported)
            .await
            .map_err(|error| SettingsError::rejected(error.to_string()))?;
        let parsed =
            parse_entry_yaml(&text).map_err(|error| SettingsError::rejected(error.to_string()))?;
        if let Some(Value::Object(sections)) = parsed {
            for (section, values) in sections {
                let ns = legacy_section_entry(&section).to_owned();
                if let Err(error) = self.update_value(&ns, values, None).await {
                    self.logger.warn(&format!(
                        "settings: section {} of {} was not imported into entry {}",
                        section,
                        imported.display(),
                        ns
                    ));
                    self.logger.warn(&error.message());
                }
            }
        }
        self.logger.info(&format!(
            "settings: imported {} into profile {}",
            imported.display(),
            self.profile.name
        ));
        Ok(())
    }
}

/// Entry ids of removed `settings.yaml` sections whose owning entry carries another id.
pub fn legacy_section_entry(section: &str) -> &str {
    match section {
        "ui-developer-tools" => "ui-settings",
        "ui-onboarding" => "ui-settings-general",
        "shell" => {
            if cfg!(windows) {
                "pwsh-sandbox"
            } else {
                "bash-sandbox"
            }
        }
        _ => section,
    }
}

/// Native Cordis plugin mounting the settings service. The caller supplies the
/// already owned persistence and Loader-catalog adapters; this plugin owns only
/// service lifecycle, event wiring, and publication.
pub struct SettingsFormsPlugin {
    editor: Arc<dyn SettingsConfigEditor>,
    runtime: Arc<dyn SettingsRuntimeCatalog>,
    profile: SettingsProfileContext,
    logger: Arc<dyn SettingsLogger>,
}

impl SettingsFormsPlugin {
    pub fn new(
        editor: Arc<dyn SettingsConfigEditor>,
        runtime: Arc<dyn SettingsRuntimeCatalog>,
        profile: SettingsProfileContext,
    ) -> Self {
        Self::with_logger(editor, runtime, profile, Arc::new(TracingSettingsLogger))
    }

    pub fn with_logger(
        editor: Arc<dyn SettingsConfigEditor>,
        runtime: Arc<dyn SettingsRuntimeCatalog>,
        profile: SettingsProfileContext,
        logger: Arc<dyn SettingsLogger>,
    ) -> Self {
        Self {
            editor,
            runtime,
            profile,
            logger,
        }
    }
}

#[async_trait]
impl Plugin for SettingsFormsPlugin {
    fn name(&self) -> &'static str {
        "settings"
    }

    async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
        let events: Arc<dyn SettingsEventSink> =
            match ctx.get::<EventPlane>(EVENT_PLANE_SERVICE_KEY) {
                Some(plane) => Arc::new(CordisSettingsEventSink::new(&plane)),
                None => Arc::new(NullSettingsEventSink),
            };
        let service = SettingsForms::new(
            self.editor.clone(),
            self.runtime.clone(),
            self.profile.clone(),
            events,
            self.logger.clone(),
        );
        service.install_lifecycle(ctx)?;
        ctx.provide(SETTINGS_SERVICE_KEY, service)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::events::EventPlaneProvider;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;

    fn schema() -> SchemaNode {
        let mut dict = BTreeMap::new();
        dict.insert("apiKey".into(), SchemaNode::secret("string").volatile());
        dict.insert("model".into(), SchemaNode::scalar("string").volatile());
        dict.insert("staticField".into(), SchemaNode::scalar("string"));
        SchemaNode::object(dict)
    }

    fn array_schema() -> SchemaNode {
        let mut row = BTreeMap::new();
        row.insert("name".into(), SchemaNode::scalar("string"));
        row.insert("token".into(), SchemaNode::secret("string"));
        let mut dict = BTreeMap::new();
        dict.insert(
            "list".into(),
            SchemaNode::array(SchemaNode::object(row)).volatile(),
        );
        dict.insert("count".into(), SchemaNode::scalar("number").volatile());
        dict.insert("ordinary".into(), SchemaNode::scalar("string"));
        SchemaNode::object(dict)
    }

    fn nested_schema() -> SchemaNode {
        let mut nested = BTreeMap::new();
        nested.insert("fixed".into(), SchemaNode::scalar("string"));
        nested.insert("live".into(), SchemaNode::scalar("number").volatile());
        let mut dict = BTreeMap::new();
        dict.insert("ordinary".into(), SchemaNode::scalar("string"));
        dict.insert("nested".into(), SchemaNode::object(nested));
        dict.insert("count".into(), SchemaNode::scalar("number").volatile());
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
    fn schema_envelope_preserves_absent_empty_and_unknown_members() {
        let mut node = SchemaNode::object(BTreeMap::new());
        node.extra.insert("x-native".into(), json!(true));
        let encoded = node.to_json_value();
        assert_eq!(encoded["uid"], json!(1));
        assert_eq!(encoded["refs"]["1"]["dict"], json!({}));
        assert_eq!(encoded["refs"]["1"]["x-native"], json!(true));
        assert!(encoded["refs"]["1"].get("list").is_none());
        let decoded = SchemaNode::from_json_value(encoded.clone()).unwrap();
        assert_eq!(decoded.to_json_value(), encoded);
    }

    #[test]
    fn schema_member_order_and_redaction_order_follow_declaration_order() {
        let decoded = SchemaNode::from_json_value(json!({
            "type":"object",
            "meta":{},
            "dict":{
                "zSecret":{"type":"string","meta":{"role":"secret"}},
                "aSecret":{"type":"string","meta":{"role":"secret"}}
            }
        }))
        .unwrap();
        assert_eq!(
            decoded
                .dict
                .into_iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
            vec!["zSecret", "aSecret"]
        );
        let redacted = redact_secrets(&decoded, Some(&json!({"zSecret":"z","aSecret":"a"})));
        assert_eq!(
            redacted.secrets,
            vec![
                RedactedSecret {
                    path: vec!["zSecret".into()],
                    set: true
                },
                RedactedSecret {
                    path: vec!["aSecret".into()],
                    set: true
                },
            ]
        );
    }

    #[test]
    fn malformed_container_nodes_passthrough_and_union_branches_redact() {
        let mut malformed_dict = SchemaNode::scalar("dict");
        malformed_dict.has_dict = false;
        assert_eq!(
            redact_secrets(&malformed_dict, Some(&json!({"k":"v"}))).value,
            Some(json!({"k":"v"}))
        );
        let malformed_array = SchemaNode::scalar("array");
        assert_eq!(
            redact_secrets(&malformed_array, Some(&json!(["v"]))).value,
            Some(json!(["v"]))
        );

        let mut union = SchemaNode::scalar("union");
        let mut branch = BTreeMap::new();
        branch.insert("token".into(), SchemaNode::secret("string"));
        union.list = vec![
            SchemaNode::object(branch.clone()),
            SchemaNode::object(branch),
        ];
        union.has_list = true;
        let mut root = BTreeMap::new();
        root.insert("union".into(), union);
        let root = SchemaNode::object(root);
        let redacted = redact_secrets(&root, Some(&json!({"union":{"token":"secret"}})));
        assert_eq!(redacted.value, Some(json!({"union":{}})));
        assert_eq!(
            redacted.secrets,
            vec![RedactedSecret {
                path: vec!["union".into(), "token".into()],
                set: true
            }]
        );
    }

    #[test]
    fn oracle_reference_envelopes_rehydrate_into_structural_nodes() {
        let decoded = SchemaNode::from_json_value(json!({
            "uid": 5,
            "refs": {
                "5":{"type":"object","meta":{},"dict":{"models":6}},
                "6":{"type":"array","meta":{},"inner":7},
                "7":{"type":"object","meta":{},"dict":{"id":8}},
                "8":{"type":"string","meta":{"required":true}}
            }
        }))
        .unwrap();
        assert_eq!(decoded.node_type, "object");
        assert_eq!(decoded.dict["models"].node_type, "array");
        assert_eq!(
            decoded.dict["models"].inner.as_deref().unwrap().dict["id"].node_type,
            "string"
        );
        let encoded = decoded.to_json_value();
        assert!(encoded["refs"].as_object().unwrap().len() == 4);
        assert!(encoded["refs"][encoded["uid"].to_string()]["dict"]["models"].is_number());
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
    fn unset_root_restores_inherited_section() {
        let schema = schema();
        let current = json!({"model":"custom","apiKey":"secret"});
        let base = json!({"model":"base"});
        let parent = Vec::<String>::new()
            .iter()
            .fold(Some(&base), |node, key| member(node, key));
        assert_eq!(parent, Some(&base));
        let restored = apply_path_op(
            &current,
            &SettingsPathOp::Set {
                path: vec![],
                value: base.clone(),
            },
            &schema,
        )
        .unwrap();
        assert_eq!(Value::Object(restored), base);
    }

    #[derive(Default)]
    struct MemoryEditor {
        entries: Vec<Entry>,
        configurations: StdMutex<HashMap<String, (Config, Config)>>,
        current: StdMutex<HashMap<String, Config>>,
        edits: StdMutex<Vec<Config>>,
    }

    impl MemoryEditor {
        fn add_with_entry(&self, entry: Entry, raw: Config, inherited: Config, override_: Config) {
            self.current
                .lock()
                .unwrap()
                .insert(entry.id.clone(), raw.clone());
            self.configurations
                .lock()
                .unwrap()
                .insert(entry.id.clone(), (inherited, override_));
        }
    }

    #[async_trait]
    impl SettingsConfigEditor for MemoryEditor {
        fn entries(&self) -> Vec<Entry> {
            self.entries.clone()
        }

        fn configuration(&self) -> Result<Vec<Configuration>, String> {
            let configurations = self.configurations.lock().unwrap();
            Ok(self
                .entries
                .iter()
                .map(|entry| {
                    let (inherited, override_) =
                        configurations.get(&entry.id).cloned().unwrap_or_default();
                    Configuration {
                        entry: entry.clone(),
                        inherited,
                        r#override: override_,
                    }
                })
                .collect())
        }

        fn document_path(&self) -> PathBuf {
            PathBuf::from("/profile/cordis.patch.yml")
        }

        async fn edit(&self, entry: &Entry, change: SettingsEditChange) -> Result<(), String> {
            let inherited = self
                .configurations
                .lock()
                .unwrap()
                .get(&entry.id)
                .map(|row| row.0.clone())
                .unwrap_or_default();
            let current = self
                .current
                .lock()
                .unwrap()
                .get(&entry.id)
                .cloned()
                .unwrap_or_default();
            let next = change(current, inherited)?;
            self.current
                .lock()
                .unwrap()
                .insert(entry.id.clone(), next.clone());
            self.edits.lock().unwrap().push(next);
            Ok(())
        }
    }

    impl MemoryEditor {
        fn with_entry(mut self, entry: Entry) -> Self {
            self.entries.push(entry);
            self
        }
    }

    /// Test catalog whose snapshots follow the editor's reconciled current config,
    /// as a real Loader owner does after reconciliation.
    struct MemoryCatalog {
        editor: Arc<MemoryEditor>,
        templates: RwLock<HashMap<String, SettingsRuntimeEntry>>,
    }

    impl MemoryCatalog {
        fn new(editor: Arc<MemoryEditor>) -> Self {
            Self {
                editor,
                templates: RwLock::new(HashMap::new()),
            }
        }

        fn upsert(&self, entry: &Entry, runtime: SettingsRuntimeEntry) {
            self.templates
                .write()
                .expect("catalog templates poisoned")
                .insert(entry.id.clone(), runtime);
        }

        fn remove(&self, entry: &Entry) {
            self.templates
                .write()
                .expect("catalog templates poisoned")
                .remove(&entry.id);
        }
    }

    #[async_trait]
    impl SettingsRuntimeCatalog for MemoryCatalog {
        fn entry(&self, entry: &Entry) -> Option<SettingsRuntimeEntry> {
            let mut runtime = self
                .templates
                .read()
                .expect("catalog templates poisoned")
                .get(&entry.id)
                .cloned()?;
            let raw = self
                .editor
                .current
                .lock()
                .unwrap()
                .get(&entry.id)
                .cloned()
                .unwrap_or_default();
            let raw_value = Value::Object(raw.clone());
            runtime.effective_config = match &runtime.schema {
                Some(SettingsSchema::Native(schema)) => schema
                    .validate_json(&raw_value)
                    .map(|value| value.snapshot_json())
                    .unwrap_or(raw_value)
                    .into(),
                _ => raw_value.into(),
            };
            runtime.raw_config = raw;
            Some(runtime)
        }
    }

    struct MemoryLogger {
        warnings: StdMutex<Vec<String>>,
        infos: StdMutex<Vec<String>>,
        errors: StdMutex<Vec<String>>,
    }

    impl MemoryLogger {
        fn new() -> Self {
            Self {
                warnings: StdMutex::new(Vec::new()),
                infos: StdMutex::new(Vec::new()),
                errors: StdMutex::new(Vec::new()),
            }
        }
    }

    impl SettingsLogger for MemoryLogger {
        fn info(&self, message: &str) {
            self.infos.lock().unwrap().push(message.into());
        }

        fn warn(&self, message: &str) {
            self.warnings.lock().unwrap().push(message.into());
        }

        fn error(&self, message: &str) {
            self.errors.lock().unwrap().push(message.into());
        }
    }

    fn map_config(value: Value) -> Config {
        value.as_object().expect("object fixture").clone()
    }

    fn service_fixture_with_schema(
        schema: SettingsSchema,
        raw: Value,
        inherited: Value,
    ) -> (
        Arc<SettingsForms>,
        Arc<MemoryEditor>,
        Arc<MemoryCatalog>,
        Arc<MemoryLogger>,
        Entry,
    ) {
        let entry = Entry {
            id: "first".into(),
            name: "probe".into(),
            revision: 0,
        };
        let editor = Arc::new(MemoryEditor::default().with_entry(entry.clone()));
        editor.add_with_entry(
            entry.clone(),
            map_config(raw.clone()),
            map_config(inherited),
            Map::new(),
        );
        let catalog = Arc::new(MemoryCatalog::new(editor.clone()));
        catalog.upsert(
            &entry,
            SettingsRuntimeEntry::active(
                7,
                schema,
                map_config(raw.clone()),
                raw.into(),
                PresentationOwner::new("first-owner"),
            ),
        );
        let logger = Arc::new(MemoryLogger::new());
        let service = SettingsForms::new(
            editor.clone(),
            catalog.clone(),
            SettingsProfileContext {
                name: "test".into(),
                home: PathBuf::from("/unused"),
            },
            Arc::new(NullSettingsEventSink),
            logger.clone(),
        );
        (service, editor, catalog, logger, entry)
    }

    fn service_fixture() -> (
        Arc<SettingsForms>,
        Arc<MemoryEditor>,
        Arc<MemoryCatalog>,
        Arc<MemoryLogger>,
        Entry,
    ) {
        service_fixture_with_schema(
            SettingsSchema::Serialized(schema()),
            json!({"model":"custom","staticField":"keep","apiKey":"private"}),
            json!({"model":"base"}),
        )
    }

    #[tokio::test]
    async fn service_update_mutate_replace_and_conflict_use_editor_boundary() {
        let (service, editor, _catalog, _logger, _entry) = service_fixture();
        let initial = service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].revision, 0);

        service
            .update("first", map_config(json!({"model":"next"})), Some(0))
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["model"],
            json!("next")
        );
        assert_eq!(
            editor.current.lock().unwrap()["first"]["staticField"],
            json!("keep")
        );
        let after = service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        assert_eq!(after[0].revision, 1);

        let error = service
            .update("first", map_config(json!({"model":"stale"})), Some(0))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            SettingsError::Conflict(SettingsConflictError {
                ns: "first".into(),
                expected: 0,
                actual: 1,
            })
        );
        assert!(error.message().contains("changed since it was read"));

        service
            .mutate(
                "first",
                vec![SettingsPathOp::Unset {
                    path: vec!["model".into()],
                }],
                Some(1),
            )
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["model"],
            json!("base")
        );

        service.replace("first", Map::new(), Some(2)).await.unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["model"],
            json!("base")
        );
        assert_eq!(
            editor.current.lock().unwrap()["first"]["staticField"],
            json!("keep")
        );
    }

    #[tokio::test]
    async fn describe_redacts_layered_values_and_tracks_disappearance_once() {
        let (service, _editor, catalog, _logger, entry) = service_fixture();
        let redacted = service
            .describe(SettingsDescribeOptions {
                redact_secrets: true,
            })
            .unwrap();
        assert_eq!(redacted[0].value, json!({"model":"custom"}));
        assert!(
            redacted[0]
                .secrets
                .as_ref()
                .unwrap()
                .contains(&RedactedSecret {
                    path: vec!["apiKey".into()],
                    set: true,
                })
        );
        catalog.remove(&entry);
        assert!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn presentation_policy_is_instance_scoped_duplicate_checked_and_reversible() {
        let (service, _editor, _catalog, _logger, _entry) = service_fixture();
        let owner = PresentationOwner::new("first-owner");
        let disposer = service
            .configure(SettingsPresentation::auto(false), owner.clone())
            .unwrap();
        assert!(
            service
                .configure(SettingsPresentation::auto(true), owner.clone())
                .is_err()
        );
        assert!(
            !service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .auto_generate
        );
        assert!(disposer.dispose());
        assert!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .auto_generate
        );
        let next = service
            .configure(SettingsPresentation::auto(false), owner)
            .unwrap();
        assert!(!disposer.dispose());
        assert!(
            !service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .auto_generate
        );
        assert!(next.dispose());
    }

    #[tokio::test]
    async fn array_path_edits_append_remove_and_reject_out_of_range_without_partial_writes() {
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(array_schema()),
            json!({"ordinary":"fixed","count":2,"list":[]}),
            json!({"ordinary":"fixed","count":2,"list":[]}),
        );
        service
            .update(
                "first",
                map_config(json!({"list":[{"name":"first","token":"hidden"}]})),
                None,
            )
            .await
            .unwrap();
        service
            .mutate(
                "first",
                vec![
                    SettingsPathOp::Set {
                        path: vec!["list".into(), "0".into(), "name".into()],
                        value: json!("renamed"),
                    },
                    SettingsPathOp::Set {
                        path: vec!["list".into(), "1".into()],
                        value: json!({"name":"second"}),
                    },
                ],
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["list"],
            json!([{ "name":"renamed", "token":"hidden" }, { "name":"second" }])
        );
        service
            .mutate(
                "first",
                vec![SettingsPathOp::Unset {
                    path: vec!["list".into(), "1".into()],
                }],
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["list"],
            json!([{ "name":"renamed", "token":"hidden" }])
        );

        let before = editor.current.lock().unwrap()["first"].clone();
        for op in [
            SettingsPathOp::Set {
                path: vec!["list".into(), "-1".into()],
                value: json!("x"),
            },
            SettingsPathOp::Set {
                path: vec!["list".into(), "2".into()],
                value: json!("x"),
            },
            SettingsPathOp::Set {
                path: vec!["list".into(), "1".into(), "name".into()],
                value: json!("x"),
            },
            SettingsPathOp::Unset {
                path: vec!["list".into(), "1".into()],
            },
            SettingsPathOp::Set {
                path: vec![],
                value: json!([]),
            },
        ] {
            assert!(
                service
                    .mutate("first", vec![op], None)
                    .await
                    .unwrap_err()
                    .message()
                    .contains("Config")
            );
        }
        assert_eq!(editor.current.lock().unwrap()["first"], before);
    }

    #[tokio::test]
    async fn nested_writes_reject_ordinary_fields_and_reset_preserves_ordinary_siblings() {
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(nested_schema()),
            json!({"ordinary":"fixed","nested":{"fixed":"keep","live":8},"count":7}),
            json!({"ordinary":"fixed","nested":{"fixed":"keep","live":3},"count":2}),
        );
        assert_eq!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .value,
            json!({"nested":{"live":8},"count":7})
        );
        let error = service
            .update(
                "first",
                map_config(json!({"nested":{"fixed":"different"}})),
                None,
            )
            .await
            .unwrap_err();
        assert!(error.message().contains("not volatile"));
        service
            .update("first", map_config(json!({"nested":{"live":9}})), None)
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["nested"],
            json!({"fixed":"keep","live":9})
        );
        service.replace("first", Map::new(), None).await.unwrap();
        assert_eq!(
            Value::Object(editor.current.lock().unwrap()["first"].clone()),
            json!({"ordinary":"fixed","nested":{"fixed":"keep","live":3},"count":2})
        );
    }

    #[tokio::test]
    async fn unset_restores_inherited_secret_without_disclosing_it() {
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(schema()),
            json!({"model":"custom","staticField":"keep","apiKey":"private"}),
            json!({"model":"base","apiKey":"inherited-secret"}),
        );
        service
            .update("first", map_config(json!({"apiKey":"changed"})), None)
            .await
            .unwrap();
        service
            .mutate(
                "first",
                vec![SettingsPathOp::Unset {
                    path: vec!["apiKey".into()],
                }],
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["apiKey"],
            json!("inherited-secret")
        );
        let redacted = service
            .describe(SettingsDescribeOptions {
                redact_secrets: true,
            })
            .unwrap();
        let wire = serde_json::to_string(&redacted).unwrap();
        assert!(!wire.contains("inherited-secret"));
    }

    #[tokio::test]
    async fn native_schema_resolution_supplies_inherited_defaults_on_reset() {
        let mut dict = BTreeMap::new();
        dict.insert(
            "count".into(),
            Schema::number()
                .default(SchemaValue::from(2_i64))
                .volatile(),
        );
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Native(Schema::object(dict)),
            json!({"count":4}),
            json!({}),
        );
        let first = service
            .describe(SettingsDescribeOptions::default())
            .unwrap()
            .remove(0);
        assert_eq!(first.base, Some(json!({"count":2})));
        service.replace("first", Map::new(), None).await.unwrap();
        // Persistence stores the inherited raw document (empty here); the
        // running fiber's validated effective value carries the schema default.
        assert_eq!(
            Value::Object(editor.current.lock().unwrap()["first"].clone()),
            json!({})
        );
        assert_eq!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .value,
            json!({"count":2})
        );
    }

    #[tokio::test]
    async fn writes_preserve_unevaluated_expression_objects() {
        let expression = json!({"__jsExpr":"'expression-value'"});
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(schema()),
            json!({"model":"custom","staticField":expression.clone(),"apiKey":"private"}),
            json!({"model":"base"}),
        );
        service
            .update("first", map_config(json!({"model":"next"})), None)
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["staticField"],
            expression
        );
    }

    #[tokio::test]
    async fn volatile_root_allows_ordinary_members_and_reset_restores_inherited_root() {
        let mut dict = BTreeMap::new();
        dict.insert("ordinary".into(), SchemaNode::scalar("string"));
        dict.insert("count".into(), SchemaNode::scalar("number"));
        let schema = SchemaNode::object(dict).volatile();
        let (service, editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(schema),
            json!({"ordinary":"custom","count":9}),
            json!({"ordinary":"fixed","count":2}),
        );
        service
            .update("first", map_config(json!({"ordinary":"changed"})), None)
            .await
            .unwrap();
        assert_eq!(
            editor.current.lock().unwrap()["first"]["ordinary"],
            json!("changed")
        );
        service.replace("first", Map::new(), None).await.unwrap();
        assert_eq!(
            Value::Object(editor.current.lock().unwrap()["first"].clone()),
            json!({"ordinary":"fixed","count":2})
        );
    }

    #[tokio::test]
    async fn missing_and_ordinary_only_entries_are_rejected() {
        let (service, _editor, _catalog, _logger, _entry) = service_fixture();
        assert!(
            service
                .update("missing", Map::new(), None)
                .await
                .unwrap_err()
                .message()
                .contains("No configurable")
        );
        let mut dict = BTreeMap::new();
        dict.insert("ordinary".into(), SchemaNode::scalar("string"));
        let (ordinary, _editor, _catalog, _logger, _entry) = service_fixture_with_schema(
            SettingsSchema::Serialized(SchemaNode::object(dict)),
            json!({"ordinary":"fixed"}),
            json!({"ordinary":"fixed"}),
        );
        assert!(
            ordinary
                .update("first", Map::new(), None)
                .await
                .unwrap_err()
                .message()
                .contains("no volatile fields")
        );
        assert!(
            ordinary
                .describe(SettingsDescribeOptions::default())
                .unwrap()
                .is_empty()
        );
    }

    struct MemoryEvents {
        events: StdMutex<Vec<SettingsDocumentUpdated>>,
    }

    impl SettingsEventSink for MemoryEvents {
        fn document_updated(&self, event: &SettingsDocumentUpdated) -> Result<(), String> {
            self.events.lock().unwrap().push(event.clone());
            Ok(())
        }
    }

    #[tokio::test]
    async fn document_events_publish_appearance_change_and_single_disappearance() {
        let (_service, editor, catalog, logger, entry) = service_fixture();
        let events = Arc::new(MemoryEvents {
            events: StdMutex::new(Vec::new()),
        });
        let service = SettingsForms::new(
            editor,
            catalog.clone(),
            SettingsProfileContext {
                name: "test".into(),
                home: PathBuf::from("/unused"),
            },
            events.clone(),
            logger,
        );
        service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        assert_eq!(
            events.events.lock().unwrap().as_slice(),
            &[SettingsDocumentUpdated {
                ns: "first".into(),
                revision: 0
            }]
        );
        service
            .update("first", map_config(json!({"model":"changed"})), None)
            .await
            .unwrap();
        assert_eq!(
            events.events.lock().unwrap().as_slice(),
            &[
                SettingsDocumentUpdated {
                    ns: "first".into(),
                    revision: 0
                },
                SettingsDocumentUpdated {
                    ns: "first".into(),
                    revision: 1
                }
            ]
        );
        catalog.remove(&entry);
        service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        service
            .describe(SettingsDescribeOptions::default())
            .unwrap();
        assert_eq!(
            events.events.lock().unwrap().as_slice(),
            &[
                SettingsDocumentUpdated {
                    ns: "first".into(),
                    revision: 0
                },
                SettingsDocumentUpdated {
                    ns: "first".into(),
                    revision: 1
                },
                SettingsDocumentUpdated {
                    ns: "first".into(),
                    revision: 2
                }
            ]
        );
        drop(service);
    }

    #[tokio::test]
    async fn replacing_schema_identity_revisions_even_when_shape_is_equal() {
        fn native_schema() -> Schema {
            let mut dict = BTreeMap::new();
            dict.insert("count".into(), Schema::number().volatile());
            Schema::object(dict)
        }

        let (service, _editor, catalog, _logger, entry) = service_fixture_with_schema(
            SettingsSchema::Native(native_schema()),
            json!({"count":2}),
            json!({"count":2}),
        );
        assert_eq!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .revision,
            0
        );
        catalog.upsert(
            &entry,
            SettingsRuntimeEntry::active(
                7,
                SettingsSchema::Native(native_schema()),
                map_config(json!({"count":2})),
                json!({"count":2}).into(),
                PresentationOwner::new("first-owner"),
            ),
        );
        assert_eq!(
            service
                .describe(SettingsDescribeOptions::default())
                .unwrap()[0]
                .revision,
            1
        );
    }

    struct DocumentObserver {
        plane: Arc<EventPlane>,
        seen: Arc<StdMutex<Vec<SettingsDocumentUpdated>>>,
    }

    #[async_trait]
    impl Plugin for DocumentObserver {
        fn name(&self) -> &'static str {
            "settings-document-observer"
        }

        async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
            let seen = self.seen.clone();
            self.plane
                .event::<SettingsDocumentUpdated>(SETTINGS_DOCUMENT_UPDATED_EVENT)
                .on(ctx, false, move |event: &SettingsDocumentUpdated| {
                    seen.lock().unwrap().push(event.clone());
                    Ok(())
                })?;
            Ok(())
        }
    }

    async fn wait_until(mut ready: impl FnMut() -> bool) {
        for _ in 0..50 {
            if ready() {
                return;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        panic!("condition was not reached")
    }

    #[tokio::test]
    async fn plugin_mounts_service_and_reload_invalidation_stops_at_shutdown() {
        let (_direct, editor, catalog, logger, _entry) = service_fixture();
        let plane = Arc::new(EventPlane::new());
        let mut runtime = dsh_cordis::Runtime::new();
        runtime
            .mount(&EventPlaneProvider::new(plane.clone()))
            .await
            .unwrap();
        let plugin = SettingsFormsPlugin::with_logger(
            editor.clone(),
            catalog.clone(),
            SettingsProfileContext {
                name: "test".into(),
                home: PathBuf::from("/unused-plugin-test"),
            },
            logger.clone(),
        );
        runtime.mount(&plugin).await.unwrap();
        let service = runtime
            .get::<SettingsForms>(SETTINGS_SERVICE_KEY)
            .expect("settings service is published");
        assert!(service.writable());
        assert_eq!(service.document_path(), editor.document_path());

        let seen = Arc::new(StdMutex::new(Vec::new()));
        let observer = DocumentObserver {
            plane: plane.clone(),
            seen: seen.clone(),
        };
        runtime.mount(&observer).await.unwrap();
        plane
            .event::<()>(APP_BOOT_CONFIG_RELOAD_EVENT)
            .emit(&())
            .unwrap();
        wait_until(|| !seen.lock().unwrap().is_empty()).await;
        assert_eq!(seen.lock().unwrap()[0].ns, "first");

        runtime.shutdown().await;
        let count = seen.lock().unwrap().len();
        plane
            .event::<()>(APP_BOOT_CONFIG_RELOAD_EVENT)
            .emit(&())
            .unwrap();
        for _ in 0..5 {
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(seen.lock().unwrap().len(), count);
    }

    struct GatedCatalog {
        inner: Arc<MemoryCatalog>,
        release: Arc<dsh_prelude::tokio::sync::Notify>,
    }

    #[async_trait]
    impl SettingsRuntimeCatalog for GatedCatalog {
        fn entry(&self, entry: &Entry) -> Option<SettingsRuntimeEntry> {
            self.inner.entry(entry)
        }

        async fn await_loader(&self) {
            self.release.notified().await;
        }
    }

    #[tokio::test]
    async fn lifecycle_import_waits_for_loader_settlement() {
        let directory = tempfile::tempdir().unwrap();
        let legacy = directory.path().join("settings.yaml");
        std::fs::write(&legacy, "first:\n  model: settled\n").unwrap();
        let (_direct, editor, catalog, logger, _entry) = service_fixture();
        let release = Arc::new(dsh_prelude::tokio::sync::Notify::new());
        let gated = Arc::new(GatedCatalog {
            inner: catalog,
            release: release.clone(),
        });
        let plugin = SettingsFormsPlugin::with_logger(
            editor.clone(),
            gated,
            SettingsProfileContext {
                name: "test".into(),
                home: directory.path().to_path_buf(),
            },
            logger.clone(),
        );
        let mut runtime = dsh_cordis::Runtime::new();
        runtime.mount(&plugin).await.unwrap();
        for _ in 0..5 {
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert!(legacy.exists());

        release.notify_one();
        wait_until(|| !legacy.exists()).await;
        wait_until(|| editor.current.lock().unwrap()["first"]["model"] == json!("settled")).await;
        assert_eq!(
            editor.current.lock().unwrap()["first"]["model"],
            json!("settled")
        );
        runtime.shutdown().await;
    }

    #[tokio::test]
    async fn legacy_import_renames_first_and_imports_only_accepted_sections() {
        let directory = tempfile::tempdir().unwrap();
        let legacy = directory.path().join("settings.yaml");
        std::fs::write(
            &legacy,
            "first:\n  model: legacy\nmissing:\n  model: rejected\n",
        )
        .unwrap();
        let (service, editor, _catalog, logger, _entry) = service_fixture();
        let service = SettingsForms::new(
            editor.clone(),
            service.runtime.clone(),
            SettingsProfileContext {
                name: "test".into(),
                home: directory.path().to_path_buf(),
            },
            Arc::new(NullSettingsEventSink),
            logger.clone(),
        );
        service.import_legacy_document().await.unwrap();
        assert!(!legacy.exists());
        assert!(directory.path().join("settings.yaml.imported").exists());
        assert_eq!(
            editor.current.lock().unwrap()["first"]["model"],
            json!("legacy")
        );
        assert!(
            logger
                .warnings
                .lock()
                .unwrap()
                .iter()
                .any(|message| message.contains("missing"))
        );
        assert!(!logger.infos.lock().unwrap().is_empty());
    }
}
