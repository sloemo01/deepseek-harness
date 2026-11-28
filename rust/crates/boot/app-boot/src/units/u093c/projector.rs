//! Project native Config input constraints without executing their validators
//! or transform callbacks.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/projector.ts`. The oracle
//! walks live Schemastery JavaScript objects keyed by object identity, invokes
//! lazy builders, and validates literal defaults with Ajv. The native
//! implementation walks the serialized graph snapshot:
//!
//! - Tree positions replace object identity. A serialized tree cannot contain
//!   cycles or shared subtrees, so identity-keyed caching degenerates to
//!   position-keyed caching and recursion detection can never fire; both are
//!   retained for structural fidelity with the oracle.
//! - Lazy nodes must carry a resolved `inner` schema. Native execution cannot
//!   invoke JavaScript builder callbacks, so the serialization boundary
//!   resolves builders before projection; an unresolved lazy builder surfaces
//!   the oracle's error text.
//! - Default validation uses the native JSON Schema subset validator in
//!   [`validation`], covering the keywords this projector itself emits.
//! - Non-finite numeric meta is visible through the bridge's string encoding
//!   (`"Infinity"`, `"-Infinity"`, `"NaN"`).

use super::pattern::PatternCheck;
use super::types::NativeConfigSchema;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub mod validation;

/// Definition that projected value positions reference as `#/$defs/loaderExpression`;
/// an enclosing document must define it.
pub fn loader_expression_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "__jsExpr": { "type": "string" } },
        "required": ["__jsExpr"],
        "description": "Inert representation of a YAML !!js scalar from the Cordis entry-list parser. Its result is evaluated and validated only at runtime. Extra marker-object fields are ignored by interpolation.",
    })
}

/// One Config projection; unknown omission behavior is explicit rather than an invented default.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigProjection {
    /// Object-form root: value positions are wrapped in `anyOf` with the loader-expression reference.
    pub schema: Value,
    pub definitions: BTreeMap<String, Value>,
    pub accepts_missing: AcceptsMissing,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptsMissing {
    Yes,
    No,
    Unknown,
}

#[derive(Debug, Clone)]
struct NodeProjection {
    schema: Value,
    accepts_missing: AcceptsMissing,
    exact: bool,
    recursive: bool,
    /// Native adaptation, key normalization, or opaque code may affect surrounding validation.
    effectful: bool,
    /// Native resolution may write adapted values or renamed keys into the input before a later union branch reads it.
    mutating: bool,
}

/// `Object.getOwnPropertyNames(Object.prototype)`: native constant equality
/// treats inherited members as freely present.
const INHERITED_OBJECT_MEMBERS: &[&str] = &[
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

fn escape_regex_literal(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ".*+?^${}()|[]\\".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Native constant equality treats omitted and null-valued object members alike.
/// `object_comparison` fires once per object node encountered, as in the oracle.
fn constant(value: &Value, object_comparison: &mut dyn FnMut()) -> Value {
    if let Value::Array(items) = value {
        let mut schema = json!({
            "type": "array",
            "minItems": items.len(),
            "maxItems": items.len(),
            "items": false,
        });
        if !items.is_empty() {
            let prefix: Vec<Value> = items
                .iter()
                .map(|item| constant(item, object_comparison))
                .collect();
            schema["prefixItems"] = Value::Array(prefix);
        }
        return schema;
    }
    if let Value::Object(object) = value {
        object_comparison();
        let properties: Map<String, Value> = object
            .iter()
            .map(|(key, child)| (key.clone(), constant(child, object_comparison)))
            .collect();
        let required: Vec<Value> = object
            .keys()
            .filter(|key| {
                !INHERITED_OBJECT_MEMBERS.contains(&key.as_str())
                    && !object.get(*key).is_none_or(Value::is_null)
            })
            .map(|key| Value::String(key.clone()))
            .collect();
        let pattern = INHERITED_OBJECT_MEMBERS
            .iter()
            .map(|key| escape_regex_literal(key))
            .collect::<Vec<_>>()
            .join("|");
        let mut schema = json!({
            "type": "object",
            "properties": Value::Object(properties),
            "additionalProperties": { "type": "null" },
            "patternProperties": { format!("^(?:{pattern})$"): {} },
        });
        if !required.is_empty() {
            schema["required"] = Value::Array(required);
        }
        return schema;
    }
    json!({ "const": value.clone() })
}

/// Add or remove null acceptance; a type list stays deduplicated because a
/// wrapped projection may already accept null.
fn nullable(core: &Value, accepts: bool) -> Value {
    if let Some(passes) = core.as_bool() {
        return match (accepts, passes) {
            // `core || { type: 'null' }` / `core && { not: ... }` on booleans.
            (true, true) => Value::Bool(true),
            (true, false) => json!({ "type": "null" }),
            (false, true) => json!({ "not": { "type": "null" } }),
            (false, false) => Value::Bool(false),
        };
    }
    let Some(object) = core.as_object() else {
        return core.clone();
    };
    let types: Option<Vec<String>> = match object.get("type") {
        Some(Value::String(single)) => Some(vec![single.clone()]),
        Some(Value::Array(list)) => Some(
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
        ),
        _ => None,
    };
    let Some(types) = types else {
        if accepts {
            return json!({ "anyOf": [core.clone(), { "type": "null" }] });
        }
        let mut result = object.clone();
        result.insert("not".into(), json!({ "type": "null" }));
        return Value::Object(result);
    };
    let deduped: Vec<String> = if accepts {
        let mut seen = types.clone();
        if !seen.iter().any(|t| t == "null") {
            seen.push("null".into());
        }
        seen
    } else {
        types.iter().filter(|t| *t != "null").cloned().collect()
    };
    if deduped.is_empty() {
        return Value::Bool(false);
    }
    let mut result = object.clone();
    if deduped.len() == 1 {
        result.insert("type".into(), Value::String(deduped[0].clone()));
    } else {
        result.insert(
            "type".into(),
            Value::Array(deduped.into_iter().map(Value::String).collect()),
        );
    }
    Value::Object(result)
}

/// Add expression alternatives only at config VALUE positions, not property
/// names or applicator branches.
fn expressions(schema: &Value, value_position: bool, enabled: bool) -> Value {
    let Some(object) = schema.as_object() else {
        return schema.clone();
    };
    let mut result = object.clone();
    if let Some(Value::Object(properties)) = object.get("properties").cloned() {
        result.insert(
            "properties".into(),
            Value::Object(
                properties
                    .into_iter()
                    .map(|(key, child)| (key, expressions(&child, true, enabled)))
                    .collect(),
            ),
        );
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child) = object.get(key).cloned() {
            if child.as_bool() == Some(false) {
                result.insert(key.into(), Value::Bool(false));
            } else {
                result.insert(key.into(), expressions(&child, true, enabled));
            }
        }
    }
    if let Some(child) = object.get("propertyNames").cloned() {
        result.insert("propertyNames".into(), expressions(&child, false, false));
    }
    if let Some(Value::Array(prefix)) = object.get("prefixItems").cloned() {
        result.insert(
            "prefixItems".into(),
            Value::Array(
                prefix
                    .iter()
                    .map(|child| expressions(child, true, enabled))
                    .collect(),
            ),
        );
    }
    if let Some(Value::Array(any_of)) = object.get("anyOf").cloned() {
        result.insert(
            "anyOf".into(),
            Value::Array(
                any_of
                    .iter()
                    .map(|child| expressions(child, false, enabled))
                    .collect(),
            ),
        );
    }
    if let Some(child) = object.get("not").cloned() {
        result.insert("not".into(), expressions(&child, false, false));
    }
    if !value_position || !enabled {
        return Value::Object(result);
    }
    let mut annotations = Map::new();
    for key in ["title", "description", "default", "$comment", "x-cordis"] {
        if let Some(value) = result.shift_remove(key) {
            annotations.insert(key.to_owned(), value);
        }
    }
    annotations.insert(
        "anyOf".into(),
        json!([Value::Object(result), { "$ref": "#/$defs/loaderExpression" }]),
    );
    Value::Object(annotations)
}

/// Projection failure mirroring the oracle's thrown `Error` messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectError(pub String);

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProjectError {}

type ProjectResult<T> = Result<T, ProjectError>;

fn error(message: impl Into<String>) -> ProjectError {
    ProjectError(message.into())
}

/// Check native volatile containment without evaluating values or invoking
/// unresolved lazy builders. The `seen` key is the node position path joined
/// with its blocked state; serialized trees have no shared nodes, so positions
/// identify nodes.
fn validate_volatile_placement(
    node: &NativeConfigSchema,
    path: &str,
    blocked: bool,
    seen: &mut HashSet<(String, bool)>,
) -> ProjectResult<()> {
    if !seen.insert((path.to_owned(), blocked)) {
        return Ok(());
    }
    if node.meta_flag("volatile") && blocked {
        return Err(error(format!(
            "{path}: volatile fields require a fixed object path without an enclosing volatile field"
        )));
    }
    let nested = blocked || node.meta_flag("volatile");
    if let Some(dict) = &node.dict {
        for (key, child) in dict {
            validate_volatile_placement(child, &format!("{path}/{key}"), nested, seen)?;
        }
    }
    if let Some(s_key) = &node.s_key {
        validate_volatile_placement(s_key, &format!("{path}/keys"), true, seen)?;
    }
    // Lazy inners participate only when the serialized graph carries a resolved
    // schema; unresolved builders are never inspected, matching the oracle.
    if let Some(inner) = &node.inner {
        validate_volatile_placement(inner, &format!("{path}/inner"), true, seen)?;
    }
    if let Some(list) = &node.list {
        for (index, child) in list.iter().enumerate() {
            validate_volatile_placement(child, &format!("{path}/{index}"), true, seen)?;
        }
    }
    Ok(())
}

/// Numeric meta reader over a filtered meta map, accepting the bridge's
/// non-finite string encoding.
fn meta_number(meta: &Map<String, Value>, key: &str) -> Option<f64> {
    let value = meta.get(key)?;
    if let Some(number) = value.as_f64() {
        return Some(number);
    }
    match value.as_str()? {
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "NaN" => Some(f64::NAN),
        _ => None,
    }
}

struct ProjectionState {
    completed: HashMap<(String, bool), NodeProjection>,
    active: HashSet<(String, bool)>,
    recursive_names: HashMap<(String, bool), String>,
    definitions: BTreeMap<String, Value>,
    limitations: Vec<String>,
    metadata_effects: Vec<String>,
}

impl ProjectionState {
    fn limitation(&mut self, path: &str, message: &str) -> String {
        let text = format!("{path}: {message}");
        self.limitations.push(text.clone());
        text
    }
}

/// An invocation-local projector. Mirrors `createConfigProjector`: one instance
/// projects every Config graph of one document.
pub struct ConfigProjector {
    pattern_check: PatternCheck,
}

impl Default for ConfigProjector {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigProjector {
    pub fn new() -> Self {
        Self {
            pattern_check: PatternCheck::new(),
        }
    }

    /// Project one trusted native Config graph into the enclosing document's definitions.
    pub fn project(
        &self,
        root: &NativeConfigSchema,
        prefix: &str,
    ) -> ProjectResult<ConfigProjection> {
        validate_volatile_placement(root, "config", false, &mut HashSet::new())?;
        let mut state = ProjectionState {
            completed: HashMap::new(),
            active: HashSet::new(),
            recursive_names: HashMap::new(),
            definitions: BTreeMap::new(),
            limitations: Vec::new(),
            metadata_effects: Vec::new(),
        };
        let result = self.visit(root, "config", false, prefix, &mut state)?;
        let schema = expressions(&result.schema, true, true);
        let definitions = state
            .definitions
            .iter()
            .map(|(key, value)| (key.clone(), expressions(value, false, true)))
            .collect();
        let schema = if state.metadata_effects.is_empty() {
            schema
        } else {
            json!({ "anyOf": [schema, {}] })
        };
        let mut dedup = BTreeSet::new();
        let limitations: Vec<String> = state
            .limitations
            .into_iter()
            .filter(|item| dedup.insert(item.clone()))
            .collect();
        Ok(ConfigProjection {
            schema,
            definitions,
            accepts_missing: if state.metadata_effects.is_empty() {
                result.accepts_missing
            } else {
                AcceptsMissing::Unknown
            },
            limitations,
        })
    }

    fn visit(
        &self,
        node: &NativeConfigSchema,
        path: &str,
        strict: bool,
        prefix: &str,
        state: &mut ProjectionState,
    ) -> ProjectResult<NodeProjection> {
        // The oracle keys its cache by object identity, with strict visits using
        // one memoized shallow clone per node. In a serialized tree the position
        // path is the node identity, and (path, strict) plays the clone's role.
        let key = (path.to_owned(), strict);
        if let Some(cached) = state.completed.get(&key) {
            return Ok(cached.clone());
        }
        if state.active.contains(&key) {
            let name = match state.recursive_names.get(&key) {
                Some(name) => name.clone(),
                None => {
                    let name = format!("{prefix}Recursive{}", state.recursive_names.len());
                    state.recursive_names.insert(key.clone(), name.clone());
                    name
                }
            };
            return Ok(NodeProjection {
                schema: json!({ "$ref": format!("#/$defs/{name}") }),
                accepts_missing: if node.type_ != "lazy" && node.meta_flag("required") {
                    AcceptsMissing::No
                } else {
                    AcceptsMissing::Unknown
                },
                exact: true,
                recursive: true,
                effectful: true,
                mutating: true,
            });
        }
        state.active.insert(key.clone());

        let result = if node.type_ == "lazy" {
            self.visit_lazy(node, path, strict, prefix, state)
        } else {
            self.visit_concrete(node, path, strict, prefix, state)
        };

        state.active.remove(&key);
        let mut projection = result?;
        if let Some(name) = state.recursive_names.get(&key).cloned() {
            state
                .definitions
                .insert(name.clone(), projection.schema.clone());
            projection = NodeProjection {
                schema: json!({ "$ref": format!("#/$defs/{name}") }),
                ..projection
            };
        }
        state.completed.insert(key, projection.clone());
        Ok(projection)
    }

    fn visit_lazy(
        &self,
        node: &NativeConfigSchema,
        path: &str,
        strict: bool,
        prefix: &str,
        state: &mut ProjectionState,
    ) -> ProjectResult<NodeProjection> {
        let mut inner: NativeConfigSchema = node.clone();
        let mut meta: Map<String, Value> = if node.meta_flag("volatile") {
            let mut meta = node.meta.as_object().cloned().unwrap_or_default();
            meta.shift_remove("volatile");
            meta
        } else {
            node.meta.as_object().cloned().unwrap_or_default()
        };
        let mut chain: HashSet<String> = HashSet::new();
        let mut loose_projection: Option<NodeProjection> = None;
        let mut depth = 0usize;
        while inner.type_ == "lazy" {
            let cached_inner = inner.inner.is_some();
            let loose = meta.get("loose").and_then(Value::as_bool).unwrap_or(false);
            if loose {
                let message = state.limitation(
                    path,
                    "lazy loose fallback can accept inputs rejected by its inner schema",
                );
                if !cached_inner {
                    let effect = state.limitation(
                        path,
                        "unresolved loose lazy metadata propagation may affect shared schemas",
                    );
                    state.metadata_effects.push(effect);
                }
                loose_projection = Some(NodeProjection {
                    schema: json!({ "x-cordis": { "loose": true, "limitations": [message] } }),
                    accepts_missing: AcceptsMissing::Yes,
                    exact: false,
                    recursive: false,
                    effectful: true,
                    mutating: false,
                });
                break;
            }
            // Serialized trees cannot cycle; every chain step descends into the
            // node's own inner child, so the chain always terminates. The
            // oracle's identity-based cycle check is retained structurally.
            if !chain.insert(format!("{path}/lazy#{depth}")) {
                return Err(error(format!("{path}: lazy cycle has no concrete schema")));
            }
            depth += 1;
            let next: NativeConfigSchema = if cached_inner {
                inner.inner.as_deref().expect("checked above").clone()
            } else {
                // Native execution cannot invoke JavaScript lazy builders; the
                // serialization boundary must resolve them before projection.
                return Err(error(format!(
                    "{path}: lazy schema has no native builder result or resolved inner schema"
                )));
            };
            if !cached_inner
                && [
                    "required", "default", "min", "max", "step", "pattern", "loose", "volatile",
                ]
                .iter()
                .any(|key| {
                    meta.contains_key(*key)
                        && !next.meta_has(key)
                        && (if ["required", "loose", "volatile"].contains(key) {
                            meta.get(*key).and_then(Value::as_bool).unwrap_or(false)
                        } else {
                            !meta.get(*key).is_none_or(Value::is_null)
                        })
                })
            {
                let effect = state.limitation(
                    path,
                    "lazy metadata propagation may affect shared schemas; validation requires native execution",
                );
                state.metadata_effects.push(effect);
            }
            // Native lazy resolution merges outer metadata only when it first invokes the builder.
            meta = if cached_inner {
                next.meta.as_object().cloned().unwrap_or_default()
            } else {
                let mut merged = meta;
                if let Some(extra) = next.meta.as_object() {
                    for (key, value) in extra {
                        merged.insert(key.clone(), value.clone());
                    }
                }
                merged
            };
            let volatile_check = NativeConfigSchema {
                meta: Value::Object(meta.clone()),
                ..next.clone()
            };
            validate_volatile_placement(
                &volatile_check,
                &format!("{path}/lazy"),
                true,
                &mut HashSet::new(),
            )?;
            inner = next;
        }
        let mut projection = match loose_projection {
            Some(loose) => loose,
            None => {
                let resolved = NativeConfigSchema {
                    meta: Value::Object(meta),
                    ..inner
                };
                self.visit(&resolved, &format!("{path}/lazy"), strict, prefix, state)?
            }
        };
        if node.meta_flag("volatile") {
            let mut schema = projection.schema.as_object().cloned().unwrap_or_default();
            let mut xcordis = schema
                .get("x-cordis")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            xcordis.insert("volatile".into(), Value::Bool(true));
            schema.insert("x-cordis".into(), Value::Object(xcordis));
            projection = NodeProjection {
                schema: Value::Object(schema),
                ..projection
            };
        }
        Ok(projection)
    }

    #[allow(clippy::too_many_lines)]
    fn visit_concrete(
        &self,
        node: &NativeConfigSchema,
        path: &str,
        strict: bool,
        prefix: &str,
        state: &mut ProjectionState,
    ) -> ProjectResult<NodeProjection> {
        let mut own_limitations: Vec<String> = Vec::new();
        let mut input_limitations: Vec<String> = Vec::new();
        let mut unsupported = false;

        // The meta copy the oracle deletes non-finite constraints from.
        let mut meta = node.meta.as_object().cloned().unwrap_or_default();
        for key in ["min", "max", "step"] {
            if !meta.contains_key(key) {
                continue;
            }
            let parsed = meta_number(&meta, key);
            if parsed.is_some_and(f64::is_finite) {
                continue;
            }
            let value = parsed.unwrap_or(f64::NAN);
            // Native range checks default to [-Infinity, Infinity]; a -Infinity
            // origin still breaks step validation.
            let inert = if key == "max" {
                value == f64::INFINITY
            } else {
                key == "min" && value == f64::NEG_INFINITY && !meta.contains_key("step")
            };
            if !inert {
                let message = format!(
                    "non-finite {key} constraint is omitted; native validation is required"
                );
                input_limitations.push(message.clone());
                own_limitations.push(state.limitation(path, &message));
            }
            meta.shift_remove(key);
        }

        let mut children: Vec<NodeProjection> = Vec::new();
        let mut core: Value;
        let mut dictionary_validation: Option<(Value, Value)> = None;

        // Child visit helper as a macro so borrowck accepts the recursive call.
        macro_rules! child {
            ($value:expr, $suffix:expr, $child_strict:expr) => {{
                let value: Option<&NativeConfigSchema> = $value;
                let Some(value) = value else {
                    return Err(error(format!(
                        "{path}: {} schema is missing {}",
                        node.type_, $suffix
                    )));
                };
                let result = self.visit(
                    value,
                    &format!("{path}/{}", $suffix),
                    $child_strict,
                    prefix,
                    state,
                )?;
                children.push(result.clone());
                result
            }};
        }

        match node.type_.as_str() {
            "any" => core = Value::Bool(true),
            "never" => core = Value::Bool(false),
            "const" => {
                let raw = node.value.clone().unwrap_or(Value::Null);
                if raw.is_null() {
                    core = Value::Bool(false);
                } else {
                    let mut object_seen = false;
                    core = constant(&raw, &mut || {
                        object_seen = true;
                    });
                    if object_seen {
                        let message = "object constant inherited-member comparison requires native validation";
                        input_limitations.push(message.to_string());
                        own_limitations.push(state.limitation(path, message));
                    }
                }
            }
            "boolean" => core = json!({ "type": "boolean" }),
            "string" => {
                core = json!({ "type": "string" });
                if let Some(min) = meta_number(&meta, "min") {
                    if min <= 1.0 {
                        core["minLength"] = json!(min.max(0.0).ceil() as u64);
                    } else {
                        let message = "UTF-16 minimum length requires native validation";
                        input_limitations.push(message.to_string());
                        own_limitations.push(state.limitation(path, message));
                    }
                }
                if let Some(max) = meta_number(&meta, "max") {
                    if max < 0.0 {
                        core = Value::Bool(false);
                    } else {
                        let maximum = max.floor() as u64;
                        core["maxLength"] = json!(maximum);
                        if maximum > 0 {
                            let message = "UTF-16 maximum length requires native validation";
                            input_limitations.push(message.to_string());
                            own_limitations.push(state.limitation(path, message));
                        }
                    }
                }
                if let Some(pattern) = node.meta_pattern() {
                    if !core.is_boolean() {
                        if self
                            .pattern_check
                            .is_portable(&pattern.source, pattern.flags.as_deref())
                        {
                            core["pattern"] = Value::String(pattern.source.clone());
                        } else {
                            let message = "regular-expression syntax or Unicode semantics require native validation";
                            input_limitations.push(message.to_string());
                            own_limitations.push(state.limitation(path, message));
                        }
                    }
                }
            }
            "number" => {
                core = json!({ "type": "number" });
                if let Some(min) = meta_number(&meta, "min") {
                    if let Some(number) = finite_json(min) {
                        core["minimum"] = number;
                    }
                }
                if let Some(max) = meta_number(&meta, "max") {
                    if let Some(number) = finite_json(max) {
                        core["maximum"] = number;
                    }
                }
                if let Some(step) = meta_number(&meta, "step") {
                    if step != 0.0 {
                        let step = step.abs();
                        let origin = meta_number(&meta, "min").unwrap_or(0.0);
                        if step.fract() != 0.0 || origin % step != 0.0 {
                            let message =
                                "fractional or offset numeric step requires native validation";
                            input_limitations.push(message.to_string());
                            own_limitations.push(state.limitation(path, message));
                        } else if step == 1.0 {
                            core["type"] = json!("integer");
                        } else if let Some(number) = finite_json(step) {
                            core["multipleOf"] = number;
                        }
                    }
                }
            }
            "object" => {
                let mut required: Vec<Value> = Vec::new();
                let mut properties = Map::new();
                if let Some(dict) = &node.dict {
                    for (key, field) in dict {
                        let value = child!(Some(field), key, false);
                        if value.accepts_missing == AcceptsMissing::No {
                            required.push(Value::String(key.clone()));
                        }
                        properties.insert(key.clone(), value.schema.clone());
                    }
                }
                core = json!({ "type": "object", "properties": Value::Object(properties) });
                if !required.is_empty() {
                    core["required"] = Value::Array(required);
                }
            }
            "array" => {
                let item = child!(node.inner.as_deref(), "items", false);
                core = json!({ "type": "array", "items": item.schema });
                let inner_default_absent = node
                    .inner
                    .as_deref()
                    .and_then(|inner| inner.meta_value("default"))
                    .is_none_or(Value::is_null);
                if let Some(min) = meta_number(&meta, "min") {
                    if inner_default_absent {
                        core["minItems"] = json!(min.max(0.0).ceil() as u64);
                    }
                }
                if let Some(max) = meta_number(&meta, "max") {
                    if max < 0.0 {
                        core = Value::Bool(false);
                    } else {
                        core["maxItems"] = json!(max.floor() as u64);
                    }
                }
            }
            "dict" => {
                let value_schema = child!(node.inner.as_deref(), "values", false).schema;
                core = json!({ "type": "object", "additionalProperties": value_schema });
                if let Some(s_key) = &node.s_key {
                    let key_projection = child!(Some(s_key.as_ref()), "keys", false);
                    let total_string = s_key.type_ == "string"
                        && s_key.meta_value("min").is_none()
                        && s_key.meta_value("max").is_none()
                        && s_key.meta_value("pattern").is_none();
                    if !total_string && (strict || key_projection.effectful) {
                        dictionary_validation = Some((
                            key_projection.schema.clone(),
                            core["additionalProperties"].clone(),
                        ));
                        core = json!({ "type": "object" });
                        let message = if key_projection.effectful {
                            "dictionary key normalization can overwrite unvalidated values; native validation is required"
                        } else {
                            "strict dictionary filtering and value validation require native validation"
                        };
                        input_limitations.push(message.to_string());
                        own_limitations.push(state.limitation(path, message));
                    } else {
                        core["propertyNames"] = key_projection.schema;
                    }
                }
            }
            "tuple" => {
                let Some(list) = node.list.clone() else {
                    return Err(error(format!("{path}: tuple schema is missing its list")));
                };
                let mut values = Vec::new();
                for (index, item) in list.iter().enumerate() {
                    values.push(child!(Some(item), index.to_string().as_str(), false));
                }
                core = json!({ "type": "array" });
                if !values.is_empty() {
                    core["prefixItems"] =
                        Value::Array(values.iter().map(|item| item.schema.clone()).collect());
                }
                let minimum = values
                    .iter()
                    .enumerate()
                    .fold(0u64, |length, (index, value)| {
                        if value.accepts_missing == AcceptsMissing::No {
                            index as u64 + 1
                        } else {
                            length
                        }
                    });
                if minimum > 0 {
                    core["minItems"] = json!(minimum);
                }
            }
            "union" => {
                let Some(list) = node.list.clone() else {
                    return Err(error(format!("{path}: union schema is missing its list")));
                };
                let mut variants = Vec::new();
                for (index, item) in list.iter().enumerate() {
                    variants.push(child!(Some(item), index.to_string().as_str(), strict));
                }
                if variants.len() > 1 && variants[..variants.len() - 1].iter().any(|v| v.mutating) {
                    core = Value::Bool(true);
                    let message = "earlier union branches may alter later validation inputs; native validation is required";
                    input_limitations.push(message.to_string());
                    own_limitations.push(state.limitation(path, message));
                } else if variants.is_empty() {
                    core = Value::Bool(false);
                } else {
                    let any_of: Vec<Value> = variants.iter().map(|v| v.schema.clone()).collect();
                    core = json!({ "anyOf": any_of });
                }
            }
            "transform" => {
                core = child!(node.inner.as_deref(), "input", true).schema;
                let message =
                    "transform callback validation and normalization are not executed or projected";
                input_limitations.push(message.to_string());
                own_limitations.push(state.limitation(path, message));
            }
            other => {
                core = Value::Bool(true);
                unsupported = true;
                let message = format!("native schema type {other} is not statically projected");
                input_limitations.push(message.clone());
                own_limitations.push(state.limitation(path, &message));
            }
        }
        if node.meta_flag("loose") {
            core = Value::Bool(true);
            let message = "loose validation can replace invalid values with defaults";
            input_limitations.push(message.to_string());
            own_limitations.push(state.limitation(path, message));
        }
        let recursive = children.iter().any(|value| value.recursive);
        // Only containers write adapted values or renamed keys back; a bare
        // primitive branch cannot alter the input.
        let container = ["object", "array", "dict", "tuple"].contains(&node.type_.as_str());
        let mutating = unsupported
            || children
                .iter()
                .any(|value| value.mutating || (container && value.effectful));
        let exact = input_limitations.is_empty() && children.iter().all(|value| value.exact);

        // `meta.default == null` covers absence and null; a present non-null
        // default is always JSON-compatible in the serialized graph.
        let fallback = meta.get("default").filter(|value| !value.is_null());
        let accepts_missing: AcceptsMissing = if node.meta_flag("required") {
            AcceptsMissing::No
        } else if unsupported {
            AcceptsMissing::Unknown
        } else if fallback.is_none() {
            AcceptsMissing::Yes
        } else if recursive {
            let message = "recursive default validation cannot be decided statically";
            input_limitations.push(message.to_string());
            own_limitations.push(state.limitation(path, message));
            AcceptsMissing::Unknown
        } else if !exact {
            AcceptsMissing::Unknown
        } else {
            let valid = validation::validate(&core, fallback.expect("checked above"));
            if valid {
                AcceptsMissing::Yes
            } else {
                AcceptsMissing::No
            }
        };

        let mut annotations = Map::new();
        if let Some(fallback) = fallback {
            annotations.insert("default".into(), fallback.clone());
        }
        let mut native = Map::new();
        if let Some(description) = meta.get("description") {
            if let Some(text) = description.as_str() {
                annotations.insert("description".into(), Value::String(text.to_owned()));
            } else if description.is_object() {
                native.insert("descriptions".into(), description.clone());
                let chosen = description
                    .get("en")
                    .or_else(|| description.get(""))
                    .or_else(|| description.as_object().and_then(|map| map.values().next()));
                if let Some(text) = chosen.and_then(Value::as_str) {
                    annotations.insert("description".into(), Value::String(text.to_owned()));
                }
            }
        }
        if let Some((key_schema, value_schema)) = &dictionary_validation {
            native.insert(
                "dictionaryValidation".into(),
                json!({ "keySchema": key_schema, "valueSchema": value_schema }),
            );
        }
        for key in [
            "role", "extra", "hidden", "disabled", "collapse", "link", "comment", "badges",
            "loose", "volatile",
        ] {
            if let Some(value) = meta.get(key) {
                native.insert(key.to_owned(), value.clone());
            }
        }
        if let Some(pattern) = node.meta_pattern() {
            if let Some(flags) = &pattern.flags {
                native.insert("patternFlags".into(), Value::String(flags.clone()));
            }
        }
        if node.type_ == "union" {
            native.insert("branchSelection".into(), json!("first-success"));
        }
        if accepts_missing == AcceptsMissing::Unknown {
            native.insert("omissionValidation".into(), json!("runtime"));
        }
        if !own_limitations.is_empty() {
            native.insert("type".into(), Value::String(node.type_.clone()));
            for key in ["min", "max", "step", "pattern"] {
                // The filtered meta copy: non-finite range constraints deleted
                // above do not reappear in the annotations.
                if let Some(value) = meta.get(key) {
                    native.insert(key.to_owned(), value.clone());
                }
            }
            native.insert(
                "limitations".into(),
                Value::Array(own_limitations.into_iter().map(Value::String).collect()),
            );
        }
        if !native.is_empty() {
            annotations.insert("x-cordis".into(), Value::Object(native));
        }
        let input = nullable(&core, accepts_missing != AcceptsMissing::No);
        let mut schema = match input {
            Value::Bool(true) => Map::new(),
            Value::Bool(false) => {
                let mut map = Map::new();
                map.insert("not".into(), json!({}));
                map
            }
            other => other.as_object().cloned().unwrap_or_default(),
        };
        for (key, value) in annotations {
            schema.insert(key, value);
        }
        Ok(NodeProjection {
            schema: Value::Object(schema),
            accepts_missing,
            exact: exact && accepts_missing != AcceptsMissing::Unknown,
            recursive,
            effectful: unsupported
                || node.type_ == "transform"
                || node.meta_flag("loose")
                || children.iter().any(|child| child.effectful),
            mutating,
        })
    }
}

fn finite_json(value: f64) -> Option<Value> {
    serde_json::Number::from_f64(value).map(Value::Number)
}

/// Convenience free function mirroring `createConfigProjector` usage.
pub fn project_config(root: &NativeConfigSchema, prefix: &str) -> ProjectResult<ConfigProjection> {
    ConfigProjector::new().project(root, prefix)
}
