use dsh_prelude::serde_json::{Map, Value};
use std::collections::HashSet;

/// Rehydrated Schemastery graph. References remain graph edges (including recursive schemas).
#[derive(Clone, Debug)]
pub struct SchemaNode {
    wire: Value,
}

/// A node in a rehydrated settings schema.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    raw: &'a Value,
    refs: Option<&'a Map<String, Value>>,
}

impl<'a> Node<'a> {
    /// The wire type discriminator.
    pub fn kind(self) -> &'a str {
        self.raw["type"].as_str().unwrap_or_default()
    }

    /// Metadata used by editors, including localized description, default and role.
    pub fn metadata(self) -> Option<&'a Map<String, Value>> {
        self.raw.get("meta")?.as_object()
    }

    fn meta(self, name: &str) -> Option<&'a Value> {
        self.metadata()?.get(name)
    }

    fn boolean(self, name: &str) -> bool {
        self.meta(name).and_then(Value::as_bool).unwrap_or(false)
    }

    /// Resolve a raw node or graph reference in this node's envelope.
    fn resolve(self, value: &'a Value) -> Option<Self> {
        let raw = if value.is_object() {
            value
        } else {
            self.refs?.get(&reference(value)?)?
        };
        raw.get("type")?.as_str()?;
        Some(Self {
            raw,
            refs: self.refs,
        })
    }

    fn relation(self, name: &str) -> Option<Self> {
        self.resolve(self.raw.get(name)?)
    }

    /// Named children in the same order as the original JavaScript editor.
    pub fn fields(self) -> impl Iterator<Item = (&'a str, Self)> {
        let mut fields: Vec<_> = self
            .raw
            .get("dict")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(move |(key, value)| Some((key.as_str(), self.resolve(value)?)))
            .collect();
        fields.sort_by_key(|(key, _)| {
            key.parse::<u32>()
                .ok()
                .filter(|n| n.to_string() == *key)
                .unwrap_or(u32::MAX)
        });
        fields.into_iter()
    }

    /// Repeated item/value schema, when present.
    pub fn inner(self) -> Option<Self> {
        self.relation("inner")
    }

    /// Tuple or union/intersection branches in declared order.
    pub fn alternatives(self) -> impl Iterator<Item = Self> {
        self.raw
            .get("list")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(move |value| self.resolve(value))
    }

    /// The literal value of a constant node, if defined.
    pub fn constant(self) -> Option<&'a Value> {
        self.raw.get("value").filter(|_| self.kind() == "const")
    }

    /// Follow object keys, dictionary values and array elements, as in the client schema service.
    pub fn node_at_path(self, path: &[String]) -> Option<Self> {
        path.iter().try_fold(self, |node, key| match node.kind() {
            "object" => node.resolve(node.raw.get("dict")?.get(key)?),
            "dict" | "array" => node.inner(),
            _ => None,
        })
    }

    fn format(self, inline: bool, stack: &mut Vec<*const Value>) -> String {
        let key = self.raw as *const Value;
        if stack.contains(&key) {
            return self.kind().to_owned();
        }
        stack.push(key);
        let result = match self.kind() {
            "const" => self
                .constant()
                .map(Value::to_string)
                .unwrap_or_else(|| "undefined".into()),
            "is" => self.raw["constructor"]
                .as_str()
                .unwrap_or("undefined")
                .into(),
            "array" => self
                .inner()
                .map(|node| format!("{}[]", node.format(true, stack)))
                .unwrap_or_else(|| "array".into()),
            "dict" => match (self.relation("sKey"), self.inner()) {
                (Some(key), Some(value)) => format!(
                    "{{ [key: {}]: {} }}",
                    key.format(false, stack),
                    value.format(false, stack)
                ),
                _ => "dict".into(),
            },
            "tuple" => format!(
                "[{}]",
                self.alternatives()
                    .map(|node| node.format(false, stack))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "object" => {
                let fields = self
                    .fields()
                    .map(|(key, node)| {
                        let optional = if node.boolean("required") { "" } else { "?" };
                        format!("{key}{optional}: {}", node.format(false, stack))
                    })
                    .collect::<Vec<_>>();
                if fields.is_empty() {
                    "{}".into()
                } else {
                    format!("{{ {} }}", fields.join(", "))
                }
            }
            "union" => {
                let result = self
                    .alternatives()
                    .map(|node| node.format(false, stack))
                    .collect::<Vec<_>>()
                    .join(" | ");
                if inline {
                    format!("({result})")
                } else {
                    result
                }
            }
            "intersect" => self
                .alternatives()
                .map(|node| node.format(true, stack))
                .collect::<Vec<_>>()
                .join(" & "),
            "transform" | "lazy" => self
                .inner()
                .map(|node| node.format(inline, stack))
                .unwrap_or_else(|| self.kind().into()),
            kind => kind.into(),
        };
        stack.pop();
        result
    }
}

fn reference(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| value.as_str().map(str::to_owned))
}

/// Compatibility boundary for the executable part of a legacy schema.
/// Native schemas should resolve transforms in their Host owner; never evaluate
/// arbitrary schema source in the GPUI process.
pub trait LegacySchemaTransforms {
    /// Apply an already registered legacy transform to its resolved JSON input.
    fn transform(&self, source: &str, input: Value) -> Result<Value, String>;
}

/// Synchronous settings schema and immutable draft operations.
#[derive(Default)]
pub struct SettingsSchemaService {
    transforms: Option<std::rc::Rc<dyn LegacySchemaTransforms>>,
}

impl SettingsSchemaService {
    /// Provide the legacy plugin adapter for serialized transform callbacks.
    pub fn with_legacy_transforms(transforms: std::rc::Rc<dyn LegacySchemaTransforms>) -> Self {
        Self {
            transforms: Some(transforms),
        }
    }

    /// Rehydrate a Schemastery `{uid, refs}` envelope (or a direct node).
    pub fn rehydrate(&self, wire: &Value) -> Result<SchemaNode, String> {
        let schema = SchemaNode { wire: wire.clone() };
        let root = schema
            .try_root()
            .ok_or_else(|| "invalid settings schema envelope".to_owned())?;
        check_structure(root, &mut HashSet::new())?;
        Ok(schema)
    }

    /// Validate a draft without replacing its values with resolved defaults.
    pub fn validate(&self, schema: &SchemaNode, draft: &Value) -> Result<(), String> {
        let root = schema.root();
        check_volatile(root, "$", false, &mut HashSet::new())?;
        self.resolve(root, Some(draft), "$", false, &mut HashSet::new())
            .map(|_| ())
    }

    fn resolve(
        &self,
        node: Node<'_>,
        data: Option<&Value>,
        path: &str,
        strict: bool,
        active: &mut HashSet<(*const Value, String)>,
    ) -> Result<Option<Value>, String> {
        let mut fallback = None;
        if data.is_none_or(Value::is_null) && node.kind() != "lazy" {
            if node.boolean("required") {
                return Err(at(path, "missing required value"));
            }
            let mut current = Some(node);
            let mut seen = HashSet::new();
            while let Some(next) = current {
                if !seen.insert(next.raw as *const Value) {
                    break;
                }
                if let Some(default) = next.meta("default").filter(|v| !v.is_null()) {
                    fallback = Some(default);
                    break;
                }
                current = if next.kind() == "intersect" {
                    next.alternatives().next()
                } else {
                    None
                };
            }
            if fallback.is_none() {
                return Ok(data.cloned());
            }
        }
        let data = fallback.or(data);
        let default_key = (node.raw as *const Value, String::new());
        if fallback.is_some() && !active.insert(default_key.clone()) {
            return Err(at(path, "recursive settings schema default"));
        }
        let key = (node.raw as *const Value, path.to_owned());
        if !active.insert(key.clone()) {
            if fallback.is_some() {
                active.remove(&default_key);
            }
            return Err(at(path, "recursive settings schema without a nested value"));
        }
        let result = self.resolve_kind(node, data, path, strict, active);
        active.remove(&key);
        if fallback.is_some() {
            active.remove(&default_key);
        }
        match result {
            Err(_) if node.boolean("loose") => Ok(node.meta("default").cloned()),
            result => result,
        }
    }

    fn resolve_kind(
        &self,
        node: Node<'_>,
        data: Option<&Value>,
        path: &str,
        strict: bool,
        active: &mut HashSet<(*const Value, String)>,
    ) -> Result<Option<Value>, String> {
        let got = || data.map(js_string).unwrap_or_else(|| "undefined".into());
        let expected = |kind: &str| at(path, &format!("expected {kind} but got {}", got()));
        let expected_expr = || {
            at(
                path,
                &format!(
                    "expected {} but got {}",
                    node.format(false, &mut Vec::new()),
                    data.map(Value::to_string)
                        .unwrap_or_else(|| "undefined".into())
                ),
            )
        };
        let malformed = || at(path, "invalid settings schema relation");
        let result = match node.kind() {
            "any" => return Ok(data.cloned()),
            "never" => return Err(expected("nullable")),
            "const" => {
                let value = node.constant().ok_or_else(malformed)?;
                if !data.is_some_and(|data| json_equal(data, value)) {
                    return Err(expected(&js_string(value)));
                }
                value.clone()
            }
            "string" => {
                let value = data
                    .and_then(Value::as_str)
                    .ok_or_else(|| expected("string"))?;
                if let Some(pattern) = node.meta("pattern") {
                    let source = pattern["source"].as_str().unwrap_or_default();
                    let flags = pattern["flags"].as_str().unwrap_or_default();
                    let regex = regex::RegexBuilder::new(source)
                        .case_insensitive(flags.contains('i'))
                        .multi_line(flags.contains('m'))
                        .dot_matches_new_line(flags.contains('s'))
                        .unicode(flags.contains('u') || flags.contains('v'))
                        .build()
                        .map_err(|e| at(path, &e.to_string()))?;
                    let matched = regex
                        .find(value)
                        .is_some_and(|m| !flags.contains('y') || m.start() == 0);
                    if !matched {
                        return Err(at(
                            path,
                            &format!("expect string to match regexp /{source}/{flags}"),
                        ));
                    }
                }
                range(
                    node,
                    value.encode_utf16().count() as f64,
                    "string length",
                    path,
                    false,
                )?;
                Value::String(value.into())
            }
            "number" => {
                let value = data
                    .and_then(Value::as_f64)
                    .ok_or_else(|| expected("number"))?;
                range(node, value, "number", path, false)?;
                if let Some(step) = node
                    .meta("step")
                    .and_then(Value::as_f64)
                    .filter(|step| *step != 0.0)
                {
                    let min = node.meta("min").and_then(Value::as_f64).unwrap_or(0.);
                    if !is_multiple_of(value, min, step) {
                        return Err(at(
                            path,
                            &format!("expected number multiple of {step} but got {value}"),
                        ));
                    }
                }
                data.cloned().ok_or_else(|| expected("number"))?
            }
            "boolean" => Value::Bool(
                data.and_then(Value::as_bool)
                    .ok_or_else(|| expected("boolean"))?,
            ),
            "array" | "tuple" => {
                let values = data
                    .and_then(Value::as_array)
                    .ok_or_else(|| expected("array"))?;
                let result = if node.kind() == "array" {
                    let inner = node.inner().ok_or_else(malformed)?;
                    range(
                        node,
                        values.len() as f64,
                        "array length",
                        path,
                        inner.meta("default").is_some_and(|v| !v.is_null()),
                    )?;
                    values
                        .iter()
                        .enumerate()
                        .map(|(index, value)| {
                            self.resolve(
                                inner,
                                Some(value),
                                &format!("{path}[{index}]"),
                                false,
                                active,
                            )
                            .map(|v| v.unwrap_or(Value::Null))
                        })
                        .collect::<Result<_, _>>()?
                } else {
                    let mut result: Vec<_> = node
                        .alternatives()
                        .enumerate()
                        .map(|(index, inner)| {
                            self.resolve(
                                inner,
                                values.get(index),
                                &format!("{path}[{index}]"),
                                false,
                                active,
                            )
                            .map(|v| v.unwrap_or(Value::Null))
                        })
                        .collect::<Result<_, _>>()?;
                    if !strict {
                        result.extend(values.iter().skip(result.len()).cloned());
                    }
                    result
                };
                Value::Array(result)
            }
            "object" | "dict" => {
                let values = data
                    .and_then(Value::as_object)
                    .ok_or_else(|| expected("object"))?;
                let mut result = Map::new();
                if node.kind() == "object" {
                    for (key, child) in node.fields() {
                        if let Some(value) = self.resolve(
                            child,
                            values.get(key),
                            &format!("{path}.{key}"),
                            false,
                            active,
                        )? {
                            result.insert(key.into(), value);
                        }
                    }
                    if !strict {
                        for (key, value) in values {
                            result.entry(key.clone()).or_insert_with(|| value.clone());
                        }
                    }
                } else {
                    let inner = node.inner().ok_or_else(malformed)?;
                    for (key, value) in values {
                        let mut resolved_key = key.clone();
                        if let Some(key_schema) = node.relation("sKey") {
                            match self.resolve(
                                key_schema,
                                Some(&Value::String(key.clone())),
                                path,
                                false,
                                active,
                            ) {
                                Ok(Some(value)) => resolved_key = js_string(&value),
                                Ok(None) => resolved_key = "undefined".into(),
                                Err(_) if strict => continue,
                                Err(err) => return Err(err),
                            }
                        }
                        if let Some(value) = self.resolve(
                            inner,
                            Some(value),
                            &format!("{path}.{key}"),
                            false,
                            active,
                        )? {
                            result.insert(resolved_key, value);
                        }
                    }
                }
                Value::Object(result)
            }
            "union" => {
                for branch in node.alternatives() {
                    if let Ok(result) = self.resolve(branch, data, path, strict, active) {
                        return Ok(result);
                    }
                }
                return Err(expected_expr());
            }
            "intersect" => {
                let mut branches = node.alternatives().peekable();
                if branches.peek().is_none() {
                    return Ok(data.cloned());
                }
                let mut result = None;
                for branch in branches {
                    let Some(next) = self
                        .resolve(branch, data, path, true, active)?
                        .filter(|v| !v.is_null())
                    else {
                        continue;
                    };
                    match (&mut result, next) {
                        (None, value) => result = Some(value),
                        (Some(Value::Object(old)), Value::Object(new)) => {
                            for (key, value) in new {
                                old.entry(key).or_insert(value);
                            }
                        }
                        (Some(Value::Array(old)), Value::Array(new)) => {
                            old.extend(new.into_iter().skip(old.len()))
                        }
                        (Some(old), new) if json_equal(old, &new) => {}
                        _ => return Err(expected_expr()),
                    }
                }
                if !strict
                    && let (Some(Value::Object(result)), Some(Value::Object(original))) =
                        (&mut result, data)
                {
                    for (key, value) in original {
                        result.entry(key.clone()).or_insert_with(|| value.clone());
                    }
                }
                return Ok(result);
            }
            "bitset" => {
                if let Some(number) = data.filter(|v| v.is_number()) {
                    return Ok(Some(number.clone()));
                }
                let list = data
                    .and_then(Value::as_array)
                    .ok_or_else(|| expected("number or array"))?;
                let mut bits = 0_i32;
                for value in list {
                    let key = value.as_str().ok_or_else(|| {
                        at(
                            path,
                            &format!("expected string but got {}", js_string(value)),
                        )
                    })?;
                    bits |= node.raw["bits"]
                        .get(key)
                        .and_then(Value::as_i64)
                        .unwrap_or_default() as i32;
                }
                Value::from(bits)
            }
            "lazy" => {
                return self.resolve(
                    node.inner().ok_or_else(malformed)?,
                    data,
                    path,
                    strict,
                    active,
                );
            }
            "transform" => {
                let value = self
                    .resolve(
                        node.inner().ok_or_else(malformed)?,
                        data,
                        path,
                        true,
                        active,
                    )?
                    .unwrap_or(Value::Null);
                let source = node.raw["callback"].as_str().ok_or_else(malformed)?;
                let transforms = self
                    .transforms
                    .as_ref()
                    .ok_or_else(|| at(path, "legacy settings schema transform is unavailable"))?;
                let result = transforms
                    .transform(source, value)
                    .map_err(|err| at(path, &err))?;
                if !node.raw["preserve"].as_bool().unwrap_or(false)
                    && let Some(data) = data
                {
                    transforms
                        .transform(source, data.clone())
                        .map_err(|err| at(path, &err))?;
                }
                result
            }
            "function" => return Err(expected("function")),
            "is" => {
                let constructor = node.raw["constructor"].as_str().unwrap_or("undefined");
                let valid = data.is_some_and(|data| match constructor {
                    "Object" => !data.is_null(),
                    "Array" => data.is_array(),
                    "String" => data.is_string(),
                    "Number" => data.is_number(),
                    "Boolean" => data.is_boolean(),
                    _ => false,
                });
                if !valid {
                    return Err(expected(constructor));
                }
                data.cloned().ok_or_else(|| expected(constructor))?
            }
            kind => return Err(at(path, &format!("unsupported type \"{kind}\""))),
        };
        Ok(Some(result))
    }
}

fn is_multiple_of(value: f64, min: f64, step: f64) -> bool {
    let step = step.abs();
    if !(1e-6..1e21).contains(&step) {
        return (value - min) % step == 0.;
    }
    let step_text = step.to_string();
    let Some((_, fraction)) = step_text.split_once('.') else {
        return (value - min) % step == 0.;
    };
    let digits = fraction.len();
    let shift = |value: f64| {
        let number = value.to_string();
        let integer = number.split('.').next().unwrap_or_default();
        let fraction = number.split_once('.').map(|(_, f)| f).unwrap_or_default();
        if fraction.is_empty() || !(1e-6..1e21).contains(&value.abs()) {
            value * 10_f64.powi(digits as i32)
        } else {
            let shifted = if fraction.len() <= digits {
                format!("{integer}{fraction:0<digits$}")
            } else {
                format!("{integer}{}.{}", &fraction[..digits], &fraction[digits..])
            };
            shifted.parse().unwrap_or(f64::NAN)
        }
    };
    (shift(value) - shift(min)).abs() % shift(step) == 0.
}

fn check_structure(node: Node<'_>, seen: &mut HashSet<*const Value>) -> Result<(), String> {
    if !seen.insert(node.raw as *const Value) {
        return Ok(());
    }
    let mut children = Vec::new();
    for key in ["inner", "sKey"] {
        if let Some(value) = node.raw.get(key) {
            children.push(value);
        }
    }
    if let Some(list) = node.raw.get("list") {
        children.extend(list.as_array().ok_or("invalid settings schema list")?);
    }
    if let Some(dict) = node.raw.get("dict") {
        children.extend(
            dict.as_object()
                .ok_or("invalid settings schema fields")?
                .values(),
        );
    }
    for child in children {
        check_structure(
            node.resolve(child)
                .ok_or("invalid settings schema reference")?,
            seen,
        )?;
    }
    Ok(())
}

fn check_volatile(
    node: Node<'_>,
    path: &str,
    blocked: bool,
    seen: &mut HashSet<(*const Value, bool)>,
) -> Result<(), String> {
    if !seen.insert((node.raw as *const Value, blocked)) {
        return Ok(());
    }
    let volatile = node.boolean("volatile");
    if blocked && volatile {
        return Err(at(
            path,
            "volatile fields require a fixed object path without an enclosing volatile field",
        ));
    }
    for (key, child) in node.fields() {
        check_volatile(child, &format!("{path}.{key}"), blocked || volatile, seen)?;
    }
    for (key, child) in [("<key>", node.relation("sKey")), ("*", node.inner())] {
        if let Some(child) = child {
            check_volatile(child, &format!("{path}.{key}"), true, seen)?;
        }
    }
    for (index, child) in node.alternatives().enumerate() {
        check_volatile(child, &format!("{path}.{index}"), true, seen)?;
    }
    Ok(())
}

impl SchemaNode {
    fn try_root(&self) -> Option<Node<'_>> {
        let (raw, refs) = if let Some(refs) = self.wire.get("refs") {
            let refs = refs.as_object()?;
            (refs.get(&reference(self.wire.get("uid")?)?)?, Some(refs))
        } else {
            (&self.wire, None)
        };
        raw.get("type")?.as_str()?;
        Some(Node { raw, refs })
    }

    /// Root node of the validated envelope.
    pub fn root(&self) -> Node<'_> {
        self.try_root().expect("rehydrated schema has a root")
    }
}

fn at(path: &str, message: &str) -> String {
    if path == "$" {
        message.into()
    } else {
        format!("{path} {message}")
    }
}

fn range(
    node: Node<'_>,
    value: f64,
    label: &str,
    path: &str,
    skip_min: bool,
) -> Result<(), String> {
    if let Some(max) = node
        .meta("max")
        .and_then(Value::as_f64)
        .filter(|max| value > *max)
    {
        return Err(at(
            path,
            &format!("expected {label} <= {max} but got {value}"),
        ));
    }
    if !skip_min
        && let Some(min) = node
            .meta("min")
            .and_then(Value::as_f64)
            .filter(|min| value < *min)
    {
        return Err(at(
            path,
            &format!("expected {label} >= {min} but got {value}"),
        ));
    }
    Ok(())
}

fn js_string(value: &Value) -> String {
    match value {
        Value::Object(_) => "[object Object]".into(),
        Value::Array(values) => values
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::String(value) => value.clone(),
        Value::Number(value) => value
            .as_f64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| value.to_string()),
        _ => value.to_string(),
    }
}

fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| json_equal(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| json_equal(value, other)))
        }
        _ => left == right,
    }
}

fn array_index(key: &str) -> Option<usize> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    for (prefix, base) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = trimmed.strip_prefix(prefix) {
            return u32::from_str_radix(digits, base)
                .ok()
                .filter(|n| *n != u32::MAX)
                .map(|n| n as usize);
        }
    }
    let number = trimmed.parse::<f64>().ok()?;
    (number >= 0. && number < f64::from(u32::MAX) && number.fract() == 0.)
        .then_some(number as usize)
}

fn child<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Array(values) => values.get(array_index(key)?),
        Value::Object(values) => values.get(key),
        _ => None,
    }
}

/// Read a draft at a path; a present null is distinct from a missing leaf.
pub fn get_path<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(root, |value, key| child(value, key))
}

/// Test whether a draft explicitly contains the path.
pub fn has_path(root: &Value, path: &[String]) -> bool {
    get_path(root, path).is_some()
}

/// Set a key without mutating the input, filling missing array positions with JSON nulls.
pub fn set_path(root: &Value, path: &[String], value: Value) -> Result<Value, String> {
    if path.is_empty() {
        return Err("ui-settings: setPath needs a non-empty path".into());
    }
    let mut root = root.clone();
    set_child(&mut root, path, value)?;
    Ok(root)
}

fn set_child(root: &mut Value, path: &[String], value: Value) -> Result<(), String> {
    let (key, rest) = path.split_first().expect("non-empty path");
    let slot = match root {
        Value::Array(values) => {
            let index = array_index(key)
                .ok_or_else(|| format!("ui-settings: invalid array index {key}"))?;
            if index >= values.len() {
                values.resize(index + 1, Value::Null);
            }
            &mut values[index]
        }
        Value::Object(values) => values.entry(key.clone()).or_insert(Value::Null),
        _ => return Err("ui-settings: expected an object draft".into()),
    };
    if let Some(next) = rest.first() {
        if !(slot.is_array() || slot.is_object()) {
            *slot = if !next.is_empty() && next.bytes().all(|b| b.is_ascii_digit()) {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            };
        }
        set_child(slot, rest, value)
    } else {
        *slot = value;
        Ok(())
    }
}

/// Delete a key without mutating the input; array deletion splices the element.
/// Returns a borrowed root when there is nothing to delete.
pub fn delete_path<'a>(
    root: &'a Value,
    path: &[String],
) -> Result<std::borrow::Cow<'a, Value>, String> {
    if path.is_empty() {
        return Err("ui-settings: deletePath needs a non-empty path".into());
    }
    if !has_path(root, path) {
        return Ok(std::borrow::Cow::Borrowed(root));
    }
    let mut next = root.clone();
    let (leaf, parents) = path.split_last().expect("non-empty path");
    let mut parent = &mut next;
    for key in parents {
        parent = match parent {
            Value::Array(values) => &mut values[array_index(key).expect("present array index")],
            Value::Object(values) => values.get_mut(key).expect("present object key"),
            _ => unreachable!("present path has container parents"),
        };
    }
    match parent {
        Value::Array(values) => {
            values.remove(array_index(leaf).expect("present array index"));
        }
        Value::Object(values) => {
            values.remove(leaf);
        }
        _ => unreachable!("present path has a container parent"),
    }
    Ok(std::borrow::Cow::Owned(next))
}
