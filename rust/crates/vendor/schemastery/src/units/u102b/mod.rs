//! Rust port of `vendor/schemastery` unit `u102b`.
//!
//! Schemastery is JavaScript's runtime schema DSL. This port keeps the same
//! validation semantics over a native dynamic value tree. JSON data validates
//! losslessly; native-only values (dates, regular expressions, binary data,
//! and volatile references) are represented explicitly rather than erased.

use dsh_prelude::serde_json::{Map, Number, Value, json};
use dsh_vendor_cosmokit::units::u101a::volatile::{Volatile, create_volatile, update_volatile};
use regex::{Regex, RegexBuilder};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

static NEXT_UID: AtomicU64 = AtomicU64::new(0);

/// Dynamic output produced by schema validation.
#[derive(Debug, Clone)]
pub enum SchemaValue {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<SchemaValue>),
    Object(BTreeMap<String, SchemaValue>),
    Binary(Vec<u8>),
    /// Milliseconds since the Unix epoch, the value represented by a JavaScript Date.
    Date(i64),
    RegExp {
        source: String,
        flags: String,
    },
    Volatile(Volatile<SchemaValue>),
}

impl PartialEq for SchemaValue {
    fn eq(&self, other: &Self) -> bool {
        if matches!(self, Self::Volatile(_)) || matches!(other, Self::Volatile(_)) {
            return matches!(self, Self::Volatile(_)) && matches!(other, Self::Volatile(_));
        }
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a.as_f64() == b.as_f64(),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            (Self::Binary(a), Self::Binary(b)) => a == b,
            (Self::Date(a), Self::Date(b)) => a == b,
            (
                Self::RegExp {
                    source: as_,
                    flags: af,
                },
                Self::RegExp {
                    source: bs,
                    flags: bf,
                },
            ) => as_ == bs && af == bf,
            _ => false,
        }
    }
}
impl Eq for SchemaValue {}

impl SchemaValue {
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(v) => Self::Bool(*v),
            Value::Number(v) => Self::Number(v.clone()),
            Value::String(v) => Self::String(v.clone()),
            Value::Array(items) => Self::Array(items.iter().map(Self::from_json).collect()),
            Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), Self::from_json(value)))
                    .collect(),
            ),
        }
    }

    /// Produce a plain JSON snapshot. Native-only values use their JSON.stringify
    /// equivalents where JavaScript defines one; binary data is base64 text.
    pub fn snapshot_json(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(*value),
            Self::Number(value) => Value::Number(value.clone()),
            Self::String(value) => Value::String(value.clone()),
            Self::Array(items) => Value::Array(items.iter().map(Self::snapshot_json).collect()),
            Self::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), value.snapshot_json()))
                    .collect(),
            ),
            Self::Binary(bytes) => Value::String(
                dsh_vendor_cosmokit::units::u101a::array_buffer_to_base64(bytes),
            ),
            Self::Date(ms) => dsh_prelude::chrono::DateTime::from_timestamp_millis(*ms)
                .map(|dt| Value::String(dt.to_rfc3339()))
                .unwrap_or(Value::Null),
            Self::RegExp { source, flags } => Value::String(format!("/{source}/{flags}")),
            Self::Volatile(reference) => reference.get().snapshot_json(),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) => "array",
            Self::Object(_) => "object",
            Self::Binary(_) => "binary",
            Self::Date(_) => "date",
            Self::RegExp { .. } => "regexp",
            Self::Volatile(_) => "volatile",
        }
    }

    fn display(&self) -> String {
        match self {
            Self::String(value) => value.clone(),
            Self::Number(value) => value.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Null => "null".into(),
            _ => self.snapshot_json().to_string(),
        }
    }
}

impl From<&Value> for SchemaValue {
    fn from(value: &Value) -> Self {
        Self::from_json(value)
    }
}

impl From<Value> for SchemaValue {
    fn from(value: Value) -> Self {
        Self::from_json(&value)
    }
}

impl From<&str> for SchemaValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for SchemaValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<f64> for SchemaValue {
    fn from(value: f64) -> Self {
        Self::Number(Number::from_f64(value).unwrap_or_else(|| Number::from(0)))
    }
}

impl From<i64> for SchemaValue {
    fn from(value: i64) -> Self {
        Self::Number(Number::from(value))
    }
}

impl From<usize> for SchemaValue {
    fn from(value: usize) -> Self {
        Self::Number(Number::from(value))
    }
}

impl From<bool> for SchemaValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

/// One volatile reference and its fixed object-key path.
#[derive(Debug, Clone)]
pub struct SchemaVolatileEntry {
    pub path: Vec<String>,
    pub reference: Volatile<SchemaValue>,
}

/// Collect config references without descending into their snapshots.
pub fn volatile_entries(value: &SchemaValue) -> Vec<SchemaVolatileEntry> {
    fn visit(value: &SchemaValue, path: Vec<String>, output: &mut Vec<SchemaVolatileEntry>) {
        match value {
            SchemaValue::Volatile(reference) => output.push(SchemaVolatileEntry {
                path,
                reference: reference.clone(),
            }),
            SchemaValue::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    let mut child_path = path.clone();
                    child_path.push(index.to_string());
                    visit(child, child_path, output);
                }
            }
            SchemaValue::Object(map) => {
                for (key, child) in map {
                    let mut child_path = path.clone();
                    child_path.push(key.clone());
                    visit(child, child_path, output);
                }
            }
            _ => {}
        }
    }
    let mut output = Vec::new();
    visit(value, Vec::new(), &mut output);
    output
}

/// Commit an already validated immutable snapshot from another reference.
pub fn update_schema_volatile(target: &Volatile<SchemaValue>, source: &Volatile<SchemaValue>) {
    update_volatile(target, source);
}

/// Runtime validation options shared by schema calls.
#[derive(Clone, Default)]
pub struct Options {
    /// Remove invalid object properties instead of throwing when possible.
    pub autofix: bool,
    /// Skip validation for selected values and schema nodes.
    pub ignore: Option<Arc<dyn Fn(Option<&SchemaValue>, &Schema) -> bool + Send + Sync>>,
    /// Path used to format nested validation errors.
    pub path: Vec<String>,
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("autofix", &self.autofix)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Validation failure whose display form matches upstream's `$`-prefixed path.
#[derive(Debug, Clone)]
pub struct ValidationError {
    pub message: String,
    pub options: Options,
}

impl ValidationError {
    pub fn new(message: impl Into<String>, options: &Options) -> Self {
        Self {
            message: message.into(),
            options: options.clone(),
        }
    }

    fn at(&self, message: impl Into<String>) -> String {
        let mut prefix = "$".to_owned();
        for segment in &self.options.path {
            if segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
            {
                prefix.push('.');
                prefix.push_str(segment);
            } else {
                prefix.push_str(&format!("[{}]", segment));
            }
        }
        if prefix == "$" {
            message.into()
        } else {
            format!("{prefix} {}", message.into())
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.clone().at(self.message.clone()))
    }
}

impl std::error::Error for ValidationError {}

/// Standard-schema compatible issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub message: String,
    pub path: Vec<String>,
}

/// Standard-schema compatible validation outcome.
#[derive(Debug, Clone)]
pub enum StandardResult {
    Success { value: SchemaValue },
    Issues { issues: Vec<Issue> },
}

/// UI and validation metadata attached by schema builder methods.
#[derive(Debug, Clone, Default)]
pub struct Meta {
    pub default: Option<SchemaValue>,
    pub required: bool,
    /// Parse this node as a stable config reference; its type and UI metadata remain unchanged.
    pub volatile: bool,
    pub disabled: bool,
    pub collapse: bool,
    pub badges: Vec<(String, String)>,
    pub hidden: bool,
    pub loose: bool,
    pub role: Option<String>,
    pub extra: Option<SchemaValue>,
    pub link: Option<String>,
    pub description: BTreeMap<String, String>,
    pub comment: Option<String>,
    pub pattern: Option<(String, Option<String>)>,
    pub max: Option<f64>,
    pub min: Option<f64>,
    pub step: Option<f64>,
}

pub type TransformCallback =
    Arc<dyn Fn(SchemaValue, &Options) -> Result<SchemaValue, ValidationError> + Send + Sync>;
type LazyBuilder = Arc<dyn Fn() -> Schema + Send + Sync>;

#[derive(Clone)]
pub enum SchemaKind {
    Any,
    Never,
    Const(SchemaValue),
    String,
    Number,
    Boolean,
    Bitset(BTreeMap<String, u64>),
    Function,
    Is(String),
    Array(Box<Schema>),
    Dict(Box<Schema>, Box<Schema>),
    Tuple(Vec<Schema>),
    Object(BTreeMap<String, Schema>),
    Union(Vec<Schema>),
    Intersect(Vec<Schema>),
    Transform {
        inner: Box<Schema>,
        callback: TransformCallback,
        preserve: bool,
    },
    Lazy {
        builder: LazyBuilder,
        cache: Arc<RwLock<Option<Schema>>>,
    },
}

impl fmt::Debug for SchemaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Any => "any",
            Self::Never => "never",
            Self::Const(_) => "const",
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Bitset(_) => "bitset",
            Self::Function => "function",
            Self::Is(_) => "is",
            Self::Array(_) => "array",
            Self::Dict(..) => "dict",
            Self::Tuple(_) => "tuple",
            Self::Object(_) => "object",
            Self::Union(_) => "union",
            Self::Intersect(_) => "intersect",
            Self::Transform { .. } => "transform",
            Self::Lazy { .. } => "lazy",
        })
    }
}

/// Callable-schema equivalent. Instances are immutable builder values; every
/// metadata method returns a clone exactly like the JavaScript implementation.
#[derive(Debug, Clone)]
pub struct Schema {
    pub uid: u64,
    pub kind: SchemaKind,
    pub meta: Meta,
}

impl Schema {
    fn new(kind: SchemaKind) -> Self {
        let mut meta = Meta::default();
        match kind {
            SchemaKind::Object(_) | SchemaKind::Dict(..) => {
                meta.default = Some(SchemaValue::Object(BTreeMap::new()))
            }
            SchemaKind::Array(_) | SchemaKind::Tuple(_) => {
                meta.default = Some(SchemaValue::Array(Vec::new()))
            }
            SchemaKind::Bitset(_) => meta.default = Some(SchemaValue::Number(Number::from(0))),
            _ => {}
        }
        Self {
            uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
            kind,
            meta,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            SchemaKind::Any => "any",
            SchemaKind::Never => "never",
            SchemaKind::Const(_) => "const",
            SchemaKind::String => "string",
            SchemaKind::Number => "number",
            SchemaKind::Boolean => "boolean",
            SchemaKind::Bitset(_) => "bitset",
            SchemaKind::Function => "function",
            SchemaKind::Is(_) => "is",
            SchemaKind::Array(_) => "array",
            SchemaKind::Dict(..) => "dict",
            SchemaKind::Tuple(_) => "tuple",
            SchemaKind::Object(_) => "object",
            SchemaKind::Union(_) => "union",
            SchemaKind::Intersect(_) => "intersect",
            SchemaKind::Transform { .. } => "transform",
            SchemaKind::Lazy { .. } => "lazy",
        }
    }

    pub fn any() -> Self {
        Self::new(SchemaKind::Any)
    }
    pub fn never() -> Self {
        Self::new(SchemaKind::Never)
    }
    pub fn constant(value: impl Into<SchemaValue>) -> Self {
        Self::new(SchemaKind::Const(value.into()))
    }
    pub fn string() -> Self {
        Self::new(SchemaKind::String)
    }
    pub fn number() -> Self {
        Self::new(SchemaKind::Number)
    }
    pub fn natural() -> Self {
        Self::number().step(1.0).min(0.0)
    }
    pub fn percent() -> Self {
        Self::number()
            .step(0.01)
            .min(0.0)
            .max(1.0)
            .role("slider", None)
    }
    pub fn boolean() -> Self {
        Self::new(SchemaKind::Boolean)
    }
    pub fn function() -> Self {
        Self::new(SchemaKind::Function)
    }
    pub fn is(name: impl Into<String>) -> Self {
        Self::new(SchemaKind::Is(name.into()))
    }
    pub fn bitset(bits: BTreeMap<String, u64>) -> Self {
        Self::new(SchemaKind::Bitset(bits)).default(SchemaValue::Number(Number::from(0)))
    }
    pub fn array(inner: Schema) -> Self {
        Self::new(SchemaKind::Array(Box::new(inner))).default(SchemaValue::Array(Vec::new()))
    }
    pub fn dict(inner: Schema, key: Option<Schema>) -> Self {
        Self::new(SchemaKind::Dict(
            Box::new(inner),
            Box::new(key.unwrap_or_else(Self::string)),
        ))
        .default(SchemaValue::Object(BTreeMap::new()))
    }
    pub fn tuple(list: Vec<Schema>) -> Self {
        Self::new(SchemaKind::Tuple(list)).default(SchemaValue::Array(Vec::new()))
    }
    pub fn object(dict: BTreeMap<String, Schema>) -> Self {
        Self::new(SchemaKind::Object(dict)).default(SchemaValue::Object(BTreeMap::new()))
    }
    pub fn union(list: Vec<Schema>) -> Self {
        Self::new(SchemaKind::Union(list))
    }
    pub fn intersect(list: Vec<Schema>) -> Self {
        Self::new(SchemaKind::Intersect(list))
    }
    pub fn transform(inner: Schema, callback: TransformCallback, preserve: bool) -> Self {
        Self::new(SchemaKind::Transform {
            inner: Box::new(inner),
            callback,
            preserve,
        })
    }
    pub fn lazy(builder: impl Fn() -> Schema + Send + Sync + 'static) -> Self {
        Self::new(SchemaKind::Lazy {
            builder: Arc::new(builder),
            cache: Arc::new(RwLock::new(None)),
        })
    }

    /// Accept `Date` values or parse RFC3339/datetime strings into timestamps.
    pub fn date() -> Self {
        Self::union(vec![
            Self::is("Date"),
            Self::transform(
                Self::string().role("datetime", None),
                Arc::new(|value, options| match value {
                    SchemaValue::String(text) => parse_date_value(&text)
                        .map(SchemaValue::Date)
                        .ok_or_else(|| {
                            ValidationError::new(format!("invalid date \"{text}\""), options)
                        }),
                    other => Ok(other),
                }),
                true,
            ),
        ])
    }

    /// Accept regular expressions or parse pattern strings with optional flags.
    pub fn reg_exp(flags: &str) -> Self {
        let owned = flags.to_owned();
        Self::union(vec![
            Self::is("RegExp"),
            Self::transform(
                Self::string().role("regexp", Some(SchemaValue::String(owned.clone()))),
                Arc::new(move |value, options| match value {
                    SchemaValue::String(source) => compile_regex(&source, &owned)
                        .map(|_| SchemaValue::RegExp {
                            source,
                            flags: owned.clone(),
                        })
                        .ok_or_else(|| ValidationError::new("invalid regular expression", options)),
                    other => Ok(other),
                }),
                true,
            ),
        ])
    }

    /// Accept binary data, optionally decoding strings as hex or base64.
    pub fn array_buffer(encoding: Option<&str>) -> Self {
        let encoding = encoding.map(str::to_owned);
        let mut variants = vec![Self::is("ArrayBuffer")];
        if let Some(encoding) = encoding {
            variants.push(Self::transform(
                Self::string(),
                Arc::new(move |value, options| match value {
                    SchemaValue::String(text) if encoding == "base64" => Ok(SchemaValue::Binary(
                        dsh_vendor_cosmokit::units::u101a::base64_to_array_buffer(&text),
                    )),
                    SchemaValue::String(text) if encoding == "hex" => Ok(SchemaValue::Binary(
                        dsh_vendor_cosmokit::units::u101a::hex_to_array_buffer(&text),
                    )),
                    _ => Err(ValidationError::new("invalid binary encoding", options)),
                }),
                true,
            ));
        }
        Self::union(variants)
    }

    /// Validate JSON input and return the native output tree.
    pub fn validate_json(&self, value: &Value) -> Result<SchemaValue, ValidationError> {
        self.validate_value(SchemaValue::from_json(value))
    }

    /// Validate a native dynamic input.
    pub fn validate_value(&self, value: SchemaValue) -> Result<SchemaValue, ValidationError> {
        self.resolve(Some(value), &Options::default(), false)
            .map(|pair| pair.0)
    }

    /// Standard-schema shaped validation entry point.
    pub fn standard_validate(&self, value: &Value) -> StandardResult {
        match self.validate_json(value) {
            Ok(value) => StandardResult::Success { value },
            Err(error) => StandardResult::Issues {
                issues: vec![Issue {
                    message: error.to_string(),
                    path: error.options.path.clone(),
                }],
            },
        }
    }

    fn child_options(options: &Options, key: impl Into<String>) -> Options {
        let mut child = options.clone();
        child.path.push(key.into());
        child
    }

    fn nullable(value: Option<&SchemaValue>) -> bool {
        value.is_none_or(|value| value.is_null())
    }

    fn default_for(&self) -> Option<SchemaValue> {
        let mut current = self;
        let mut fallback = current.meta.default.clone();
        while let SchemaKind::Intersect(list) = &current.kind {
            if fallback.is_some() || list.is_empty() {
                break;
            }
            current = &list[0];
            fallback = current.meta.default.clone();
        }
        fallback
    }

    fn resolve(
        &self,
        data: Option<SchemaValue>,
        options: &Options,
        strict: bool,
    ) -> Result<(SchemaValue, Option<SchemaValue>), ValidationError> {
        validate_volatile_schema(self, &options.path, false, &mut HashSet::new())?;
        if let Some(ignore) = &options.ignore
            && ignore(data.as_ref(), self)
        {
            return Ok((data.unwrap_or(SchemaValue::Null), None));
        }

        if self.meta.volatile {
            let mut inner = self.clone();
            inner.meta.volatile = false;
            let (value, adapted) = inner.resolve(data, options, strict)?;
            return Ok((SchemaValue::Volatile(create_volatile(value)), adapted));
        }

        let mut data = data;
        if Self::nullable(data.as_ref()) && !matches!(self.kind, SchemaKind::Lazy { .. }) {
            if self.meta.required {
                return Err(ValidationError::new("missing required value", options));
            }
            match self.default_for() {
                Some(fallback) => data = Some(fallback),
                None => return Ok((data.unwrap_or(SchemaValue::Null), None)),
            }
        }

        let result = self.resolve_non_null(data.unwrap_or(SchemaValue::Null), options, strict);
        match result {
            Ok(value) => Ok(value),
            Err(_error) if self.meta.loose => {
                Ok((self.meta.default.clone().unwrap_or(SchemaValue::Null), None))
            }
            Err(error) => Err(error),
        }
    }

    fn resolve_non_null(
        &self,
        data: SchemaValue,
        options: &Options,
        strict: bool,
    ) -> Result<(SchemaValue, Option<SchemaValue>), ValidationError> {
        match &self.kind {
            SchemaKind::Any => Ok((data, None)),
            SchemaKind::Never => Err(ValidationError::new(
                format!("expected nullable but got {}", data.display()),
                options,
            )),
            SchemaKind::Const(expected) => {
                if &data == expected {
                    Ok((expected.clone(), None))
                } else {
                    Err(ValidationError::new(
                        format!("expected {} but got {}", expected.display(), data.display()),
                        options,
                    ))
                }
            }
            SchemaKind::String => {
                let SchemaValue::String(text) = data else {
                    return Err(ValidationError::new(
                        format!("expected string but got {}", data.display()),
                        options,
                    ));
                };
                if let Some((source, flags)) = &self.meta.pattern {
                    let regexp = compile_regex(source, flags.as_deref().unwrap_or(""))
                        .ok_or_else(|| ValidationError::new("invalid schema regexp", options))?;
                    if !regexp.is_match(&text) {
                        return Err(ValidationError::new(
                            format!(
                                "expect string to match regexp /{source}/{}",
                                flags.clone().unwrap_or_default()
                            ),
                            options,
                        ));
                    }
                }
                check_range(
                    text.len() as f64,
                    &self.meta,
                    "string length",
                    options,
                    false,
                )?;
                Ok((SchemaValue::String(text), None))
            }
            SchemaKind::Number => {
                let SchemaValue::Number(number) = data else {
                    return Err(ValidationError::new(
                        format!("expected number but got {}", data.display()),
                        options,
                    ));
                };
                let value = number
                    .as_f64()
                    .ok_or_else(|| ValidationError::new("expected finite number", options))?;
                check_range(value, &self.meta, "number", options, false)?;
                if let Some(step) = self.meta.step
                    && step != 0.0
                    && !is_multiple_of(value, self.meta.min.unwrap_or(0.0), step)
                {
                    return Err(ValidationError::new(
                        format!("expected number multiple of {step} but got {value}"),
                        options,
                    ));
                }
                Ok((SchemaValue::Number(number), None))
            }
            SchemaKind::Boolean => match data {
                SchemaValue::Bool(value) => Ok((SchemaValue::Bool(value), None)),
                _ => Err(ValidationError::new(
                    format!("expected boolean but got {}", data.display()),
                    options,
                )),
            },
            SchemaKind::Bitset(bits) => self.resolve_bitset(data, bits, options),
            SchemaKind::Function => Err(ValidationError::new(
                "function values are not representable in native config data",
                options,
            )),
            SchemaKind::Is(constructor) => {
                let valid = match constructor.as_str() {
                    "Date" => matches!(data, SchemaValue::Date(_)),
                    "RegExp" => matches!(data, SchemaValue::RegExp { .. }),
                    "ArrayBuffer" | "SharedArrayBuffer" => matches!(data, SchemaValue::Binary(_)),
                    _ => false,
                };
                if valid {
                    Ok((data, None))
                } else {
                    Err(ValidationError::new(
                        format!("expected {constructor} but got {}", data.display()),
                        options,
                    ))
                }
            }
            SchemaKind::Array(inner) => {
                let SchemaValue::Array(items) = data else {
                    return Err(ValidationError::new(
                        format!("expected array but got {}", data.display()),
                        options,
                    ));
                };
                check_range(
                    items.len() as f64,
                    &self.meta,
                    "array length",
                    options,
                    inner.meta.default.is_some(),
                )?;
                let mut output = Vec::with_capacity(items.len());
                for (index, item) in items.into_iter().enumerate() {
                    output.push(
                        resolve_property(
                            Some(item),
                            inner,
                            &Self::child_options(options, index.to_string()),
                            options.autofix,
                        )?
                        .0,
                    );
                }
                Ok((SchemaValue::Array(output), None))
            }
            SchemaKind::Dict(inner, key_schema) => {
                let SchemaValue::Object(map) = data else {
                    return Err(ValidationError::new(
                        format!("expected object but got {}", data.display()),
                        options,
                    ));
                };
                let mut output = BTreeMap::new();
                for (key, value) in map {
                    let key_value = SchemaValue::String(key.clone());
                    let resolved_key = match key_schema.resolve(Some(key_value), options, strict) {
                        Ok((SchemaValue::String(key), _)) => key,
                        Ok(_) => key.clone(),
                        Err(error) => {
                            if strict {
                                continue;
                            } else {
                                return Err(error);
                            }
                        }
                    };
                    let child = Self::child_options(options, &key);
                    output.insert(
                        resolved_key,
                        resolve_property(Some(value), inner, &child, options.autofix)?.0,
                    );
                }
                Ok((SchemaValue::Object(output), None))
            }
            SchemaKind::Tuple(list) => {
                let SchemaValue::Array(items) = data else {
                    return Err(ValidationError::new(
                        format!("expected array but got {}", data.display()),
                        options,
                    ));
                };
                let mut output = Vec::new();
                for (index, inner) in list.iter().enumerate() {
                    let child = Self::child_options(options, index.to_string());
                    output.push(
                        resolve_property(
                            items.get(index).cloned(),
                            inner,
                            &child,
                            options.autofix,
                        )?
                        .0,
                    );
                }
                if !strict {
                    output.extend(items.into_iter().skip(list.len()));
                }
                Ok((SchemaValue::Array(output), None))
            }
            SchemaKind::Object(dict) => {
                let SchemaValue::Object(map) = data else {
                    return Err(ValidationError::new(
                        format!("expected object but got {}", data.display()),
                        options,
                    ));
                };
                let mut output = BTreeMap::new();
                for (key, inner) in dict {
                    let existed = map.contains_key(key);
                    let child = Self::child_options(options, key);
                    let value =
                        resolve_property(map.get(key).cloned(), inner, &child, options.autofix)?.0;
                    if !value.is_null() || existed {
                        output.insert(key.clone(), value);
                    }
                }
                if !strict {
                    for (key, value) in map {
                        output.entry(key).or_insert(value);
                    }
                }
                Ok((SchemaValue::Object(output), None))
            }
            SchemaKind::Union(list) => {
                for inner in list {
                    if let Ok(value) = inner.resolve(Some(data.clone()), options, strict) {
                        return Ok(value);
                    }
                }
                Err(ValidationError::new(
                    format!(
                        "expected {} but got {}",
                        self.type_string(false),
                        data.snapshot_json()
                    ),
                    options,
                ))
            }
            SchemaKind::Intersect(list) => {
                if list.is_empty() {
                    return Ok((data, None));
                }
                let mut result: Option<SchemaValue> = None;
                for inner in list {
                    let value = inner.resolve(Some(data.clone()), options, true)?.0;
                    if value.is_null() {
                        continue;
                    }
                    match (&mut result, value) {
                        (None, value) => result = Some(value),
                        (Some(SchemaValue::Object(target)), SchemaValue::Object(source)) => {
                            for (key, value) in source {
                                target.entry(key).or_insert(value);
                            }
                        }
                        (Some(existing), value) if existing.type_name() != value.type_name() => {
                            return Err(ValidationError::new(
                                format!(
                                    "expected {} but got {}",
                                    self.type_string(false),
                                    data.snapshot_json()
                                ),
                                options,
                            ));
                        }
                        (Some(existing), value) if *existing != value => {
                            return Err(ValidationError::new(
                                format!(
                                    "expected {} but got {}",
                                    self.type_string(false),
                                    data.snapshot_json()
                                ),
                                options,
                            ));
                        }
                        _ => {}
                    }
                }
                let mut result = result.unwrap_or(SchemaValue::Null);
                if !strict
                    && let (SchemaValue::Object(target), SchemaValue::Object(source)) =
                        (&mut result, &data)
                {
                    for (key, value) in source {
                        target.entry(key.clone()).or_insert_with(|| value.clone());
                    }
                }
                Ok((result, None))
            }
            SchemaKind::Transform {
                inner,
                callback,
                preserve,
            } => {
                let (result, adapted) = inner.resolve(Some(data.clone()), options, true)?;
                let transformed = callback(result, options)?;
                if *preserve {
                    Ok((transformed, None))
                } else {
                    let adapted = adapted.unwrap_or(data);
                    let adapted_transformed = callback(adapted, options)?;
                    Ok((transformed, Some(adapted_transformed)))
                }
            }
            SchemaKind::Lazy { builder, cache } => {
                let inner = {
                    if let Some(inner) = cache.read().expect("lazy schema poisoned").clone() {
                        inner
                    } else {
                        let mut inner = builder();
                        inner.meta = merge_meta(&self.meta, &inner.meta);
                        *cache.write().expect("lazy schema poisoned") = Some(inner.clone());
                        inner
                    }
                };
                inner.resolve(Some(data), options, strict)
            }
        }
    }

    fn resolve_bitset(
        &self,
        data: SchemaValue,
        bits: &BTreeMap<String, u64>,
        options: &Options,
    ) -> Result<(SchemaValue, Option<SchemaValue>), ValidationError> {
        let (value, keys) = match data {
            SchemaValue::Number(number) => {
                let value = number.as_u64().unwrap_or(0);
                let keys = bits
                    .iter()
                    .filter(|(_, bit)| value & **bit != 0)
                    .map(|(key, _)| key.clone())
                    .collect();
                (value, keys)
            }
            SchemaValue::Array(items) => {
                let mut value = 0;
                let mut keys = Vec::new();
                for item in items {
                    let SchemaValue::String(key) = item else {
                        return Err(ValidationError::new(
                            format!("expected string but got {}", item.display()),
                            options,
                        ));
                    };
                    if let Some(bit) = bits.get(&key) {
                        value |= bit;
                        keys.push(key);
                    }
                }
                (value, keys)
            }
            other => {
                return Err(ValidationError::new(
                    format!("expected number or array but got {}", other.display()),
                    options,
                ));
            }
        };
        let output = SchemaValue::Number(Number::from(value));
        if Some(&output) == self.meta.default.as_ref() {
            Ok((output, None))
        } else {
            Ok((
                output,
                Some(SchemaValue::Array(
                    keys.into_iter().map(SchemaValue::String).collect(),
                )),
            ))
        }
    }

    /// Remove values equal to schema defaults from normalized output.
    /// Returns `None` where upstream emits `null` for an entirely default node.
    pub fn simplify(&self, value: &SchemaValue) -> Option<SchemaValue> {
        let value = match value {
            SchemaValue::Volatile(reference) => reference.get(),
            other => other.clone(),
        };
        if self.meta.default.as_ref().is_some_and(|default| {
            schema_deep_equal(&value, default, matches!(self.kind, SchemaKind::Dict(..)))
        }) {
            return None;
        }
        if value.is_null() {
            return Some(value);
        }
        match &self.kind {
            SchemaKind::Object(dict) => {
                let SchemaValue::Object(map) = value else {
                    return Some(value);
                };
                let mut result = BTreeMap::new();
                for (key, item) in map {
                    if let Some(inner) = dict.get(&key) {
                        if let Some(simplified) = inner.simplify(&item) {
                            result.insert(key, simplified);
                        }
                    } else {
                        result.insert(key, item);
                    }
                }
                if self.meta.default.as_ref().is_some_and(|default| {
                    schema_deep_equal(&SchemaValue::Object(result.clone()), default, false)
                }) {
                    None
                } else {
                    Some(SchemaValue::Object(result))
                }
            }
            SchemaKind::Dict(inner, _) => {
                let SchemaValue::Object(map) = value else {
                    return Some(value);
                };
                let result = map
                    .into_iter()
                    .map(|(key, item)| {
                        let simplified = inner.simplify(&item).unwrap_or(SchemaValue::Null);
                        (key, simplified)
                    })
                    .collect();
                Some(SchemaValue::Object(result))
            }
            SchemaKind::Array(inner) => {
                let SchemaValue::Array(items) = value else {
                    return Some(value);
                };
                Some(SchemaValue::Array(
                    items
                        .iter()
                        .map(|item| inner.simplify(item).unwrap_or_else(|| item.clone()))
                        .collect(),
                ))
            }
            SchemaKind::Tuple(list) => {
                let SchemaValue::Array(items) = value else {
                    return Some(value);
                };
                Some(SchemaValue::Array(
                    items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            list.get(index)
                                .and_then(|inner| inner.simplify(item))
                                .unwrap_or_else(|| item.clone())
                        })
                        .collect(),
                ))
            }
            SchemaKind::Intersect(list) => {
                let mut result = BTreeMap::new();
                for inner in list {
                    if let Some(SchemaValue::Object(map)) = inner.simplify(&value) {
                        result.extend(map);
                    }
                }
                if result.is_empty() {
                    Some(value)
                } else {
                    Some(SchemaValue::Object(result))
                }
            }
            SchemaKind::Union(list) => {
                for inner in list {
                    if inner
                        .resolve(Some(value.clone()), &Options::default(), false)
                        .is_ok()
                    {
                        return inner.simplify(&value);
                    }
                }
                Some(value)
            }
            _ => Some(value),
        }
    }

    /// Add or replace an object property schema.
    pub fn set(mut self, key: impl Into<String>, value: Schema) -> Self {
        if let SchemaKind::Object(dict) = &mut self.kind {
            dict.insert(key.into(), value);
        }
        self
    }

    /// Append a tuple, union, or intersection member schema.
    pub fn push(mut self, value: Schema) -> Self {
        match &mut self.kind {
            SchemaKind::Tuple(list) | SchemaKind::Union(list) | SchemaKind::Intersect(list) => {
                list.push(value)
            }
            _ => {}
        }
        self
    }

    fn clone_with_meta(mut self, update: impl FnOnce(&mut Meta)) -> Self {
        update(&mut self.meta);
        self
    }

    pub fn required(self, value: bool) -> Self {
        self.clone_with_meta(|meta| meta.required = value)
    }
    pub fn hidden(self, value: bool) -> Self {
        self.clone_with_meta(|meta| meta.hidden = value)
    }
    pub fn loose(self, value: bool) -> Self {
        self.clone_with_meta(|meta| meta.loose = value)
    }
    pub fn disabled(self, value: bool) -> Self {
        self.clone_with_meta(|meta| meta.disabled = value)
    }
    pub fn collapse(self, value: bool) -> Self {
        self.clone_with_meta(|meta| meta.collapse = value)
    }
    pub fn default(self, value: SchemaValue) -> Self {
        self.clone_with_meta(|meta| meta.default = Some(value))
    }
    pub fn comment(self, text: impl Into<String>) -> Self {
        self.clone_with_meta(|meta| meta.comment = Some(text.into()))
    }
    pub fn link(self, link: impl Into<String>) -> Self {
        self.clone_with_meta(|meta| meta.link = Some(link.into()))
    }
    pub fn max(self, value: f64) -> Self {
        self.clone_with_meta(|meta| meta.max = Some(value))
    }
    pub fn min(self, value: f64) -> Self {
        self.clone_with_meta(|meta| meta.min = Some(value))
    }
    pub fn step(self, value: f64) -> Self {
        self.clone_with_meta(|meta| meta.step = Some(value))
    }
    pub fn pattern(self, source: impl Into<String>, flags: Option<String>) -> Self {
        self.clone_with_meta(|meta| meta.pattern = Some((source.into(), flags)))
    }
    pub fn role(self, role: impl Into<String>, extra: Option<SchemaValue>) -> Self {
        self.clone_with_meta(|meta| {
            meta.role = Some(role.into());
            meta.extra = extra;
        })
    }
    pub fn extra(self, extra: SchemaValue) -> Self {
        self.clone_with_meta(|meta| meta.extra = Some(extra))
    }
    pub fn deprecated(self) -> Self {
        self.clone_with_meta(|meta| meta.badges.push(("deprecated".into(), "danger".into())))
    }
    pub fn experimental(self) -> Self {
        self.clone_with_meta(|meta| meta.badges.push(("experimental".into(), "warning".into())))
    }
    pub fn volatile(self) -> Self {
        if self.meta.volatile {
            panic!("volatile schema is already wrapped");
        }
        self.clone_with_meta(|meta| meta.volatile = true)
    }
    pub fn description(self, locale: impl Into<String>, text: impl Into<String>) -> Self {
        self.clone_with_meta(|meta| {
            meta.description.insert(locale.into(), text.into());
        })
    }

    /// Return a schema clone with descriptions merged from locale messages.
    /// Message lookup follows `$value`/`$inner`, nested object keys, array indexes,
    /// and `$key` exactly in shape even though Rust maps are typed.
    pub fn i18n(self, messages: &BTreeMap<String, Value>) -> Self {
        fn pick_message(data: Option<&Value>) -> Option<String> {
            match data {
                Some(Value::String(text)) => Some(text.clone()),
                Some(Value::Object(map)) => map
                    .get("$description")
                    .or_else(|| map.get("$desc"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                _ => None,
            }
        }
        let mut schema = self;
        for (locale, message) in messages {
            if let Some(text) = pick_message(Some(message)) {
                schema.meta.description.insert(locale.clone(), text);
            }
        }
        schema
    }

    /// Format this schema as a compact TypeScript-like type string.
    pub fn type_string(&self, inline: bool) -> String {
        match &self.kind {
            SchemaKind::Any => "any".into(),
            SchemaKind::Never => "never".into(),
            SchemaKind::Const(value) => match value {
                SchemaValue::String(text) => json!(text).to_string(),
                other => other.display(),
            },
            SchemaKind::String => "string".into(),
            SchemaKind::Number => "number".into(),
            SchemaKind::Boolean => "boolean".into(),
            SchemaKind::Bitset(_) => "bitset".into(),
            SchemaKind::Function => "function".into(),
            SchemaKind::Is(name) => name.clone(),
            SchemaKind::Array(inner) => format!("{}[]", inner.type_string(true)),
            SchemaKind::Dict(inner, key) => format!(
                "{{ [key: {}]: {} }}",
                key.type_string(false),
                inner.type_string(false)
            ),
            SchemaKind::Tuple(list) => format!(
                "[{}]",
                list.iter()
                    .map(|s| s.type_string(false))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            SchemaKind::Object(dict) => {
                if dict.is_empty() {
                    return "{}".into();
                }
                format!(
                    "{{ {} }}",
                    dict.iter()
                        .map(|(key, inner)| {
                            format!(
                                "{key}{}: {}",
                                if inner.meta.required { "" } else { "?" },
                                inner.type_string(false)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            SchemaKind::Union(list) => {
                let result = list
                    .iter()
                    .map(|s| s.type_string(false))
                    .collect::<Vec<_>>()
                    .join(" | ");
                if inline {
                    format!("({result})")
                } else {
                    result
                }
            }
            SchemaKind::Intersect(list) => list
                .iter()
                .map(|s| s.type_string(true))
                .collect::<Vec<_>>()
                .join(" & "),
            SchemaKind::Transform { inner, .. } => inner.type_string(inline),
            SchemaKind::Lazy { .. } => "lazy".into(),
        }
    }

    /// Serialize the schema structure. Transform callbacks and lazy builders are
    /// native closures and are represented by their type names rather than source.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("uid".into(), json!(self.uid));
        object.insert("type".into(), json!(self.kind_name()));
        let mut meta = Map::new();
        if let Some(default) = &self.meta.default {
            meta.insert("default".into(), default.snapshot_json());
        }
        if self.meta.required {
            meta.insert("required".into(), json!(true));
        }
        if self.meta.volatile {
            meta.insert("volatile".into(), json!(true));
        }
        if self.meta.hidden {
            meta.insert("hidden".into(), json!(true));
        }
        if self.meta.loose {
            meta.insert("loose".into(), json!(true));
        }
        if let Some(role) = &self.meta.role {
            meta.insert("role".into(), json!(role));
        }
        if !self.meta.description.is_empty() {
            meta.insert("description".into(), json!(self.meta.description));
        }
        object.insert("meta".into(), Value::Object(meta));
        match &self.kind {
            SchemaKind::Array(inner) | SchemaKind::Transform { inner, .. } => {
                object.insert("inner".into(), inner.to_json());
            }
            SchemaKind::Dict(inner, key) => {
                object.insert("inner".into(), inner.to_json());
                object.insert("sKey".into(), key.to_json());
            }
            SchemaKind::Tuple(list) | SchemaKind::Union(list) | SchemaKind::Intersect(list) => {
                object.insert(
                    "list".into(),
                    Value::Array(list.iter().map(Schema::to_json).collect()),
                );
            }
            SchemaKind::Object(dict) => {
                object.insert(
                    "dict".into(),
                    Value::Object(dict.iter().map(|(k, v)| (k.clone(), v.to_json())).collect()),
                );
            }
            SchemaKind::Const(value) => {
                object.insert("value".into(), value.snapshot_json());
            }
            SchemaKind::Bitset(bits) => {
                object.insert("bits".into(), json!(bits));
            }
            SchemaKind::Is(name) => {
                object.insert("constructor".into(), json!(name));
            }
            _ => {}
        }
        Value::Object(object)
    }
}

fn merge_meta(outer: &Meta, inner: &Meta) -> Meta {
    let mut merged = inner.clone();
    if outer.default.is_some() {
        merged.default = outer.default.clone();
    }
    merged.required |= outer.required;
    merged.volatile |= outer.volatile;
    merged.hidden |= outer.hidden;
    merged.loose |= outer.loose;
    if outer.role.is_some() {
        merged.role = outer.role.clone();
    }
    if outer.extra.is_some() {
        merged.extra = outer.extra.clone();
    }
    merged.description.extend(outer.description.clone());
    merged
}

fn resolve_property(
    data: Option<SchemaValue>,
    schema: &Schema,
    options: &Options,
    autofix: bool,
) -> Result<(SchemaValue, Option<SchemaValue>), ValidationError> {
    match schema.resolve(data, options, false) {
        Ok(result) => Ok(result),
        Err(_error) if autofix => Ok((
            schema.meta.default.clone().unwrap_or(SchemaValue::Null),
            None,
        )),
        Err(error) => Err(error),
    }
}

fn check_range(
    data: f64,
    meta: &Meta,
    description: &str,
    options: &Options,
    skip_min: bool,
) -> Result<(), ValidationError> {
    if let Some(max) = meta.max
        && data > max
    {
        return Err(ValidationError::new(
            format!("expected {description} <= {max} but got {data}"),
            options,
        ));
    }
    if let Some(min) = meta.min
        && data < min
        && !skip_min
    {
        return Err(ValidationError::new(
            format!("expected {description} >= {min} but got {data}"),
            options,
        ));
    }
    Ok(())
}

fn decimal_shift(data: f64, digits: usize) -> f64 {
    data * 10_f64.powi(digits as i32)
}

fn is_multiple_of(data: f64, min: f64, step: f64) -> bool {
    let step = step.abs();
    if step == 0.0 {
        return true;
    }
    let scale = step.fract().to_string().len().saturating_sub(2);
    let quotient =
        (decimal_shift(data, scale) - decimal_shift(min, scale)) / decimal_shift(step, scale);
    (quotient - quotient.round()).abs() < 1e-9
}

fn compile_regex(source: &str, flags: &str) -> Option<Regex> {
    let mut builder = RegexBuilder::new(source);
    for flag in flags.chars() {
        match flag {
            'i' => {
                builder.case_insensitive(true);
            }
            'm' => {
                builder.multi_line(true);
            }
            's' => {
                builder.dot_matches_new_line(true);
            }
            'x' => {
                builder.ignore_whitespace(true);
            }
            _ => {}
        }
    }
    builder.build().ok()
}

fn parse_date_value(text: &str) -> Option<i64> {
    dsh_prelude::chrono::DateTime::parse_from_rfc3339(text)
        .map(|dt| dt.timestamp_millis())
        .ok()
        .or_else(|| {
            dsh_prelude::chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|dt| dt.and_utc().timestamp_millis())
        })
}

/// Validate volatile placement: references require fixed object paths and may
/// not be nested inside arrays, dictionaries, alternatives, or another volatile field.
fn validate_volatile_schema(
    schema: &Schema,
    path: &[String],
    blocked: bool,
    seen: &mut HashSet<(u64, bool)>,
) -> Result<(), ValidationError> {
    if !seen.insert((schema.uid, blocked)) {
        return Ok(());
    }
    let options = Options {
        path: path.to_vec(),
        ..Options::default()
    };
    if schema.meta.volatile && blocked {
        return Err(ValidationError::new(
            "volatile fields require a fixed object path without an enclosing volatile field",
            &options,
        ));
    }
    let nested = blocked || schema.meta.volatile;
    match &schema.kind {
        SchemaKind::Object(dict) => {
            for (key, child) in dict {
                let mut child_path = path.to_vec();
                child_path.push(key.clone());
                validate_volatile_schema(child, &child_path, nested, seen)?;
            }
        }
        SchemaKind::Array(inner) | SchemaKind::Transform { inner, .. } => {
            let mut child_path = path.to_vec();
            child_path.push("*".into());
            validate_volatile_schema(inner, &child_path, true, seen)?;
        }
        SchemaKind::Dict(inner, key) => {
            let mut child_path = path.to_vec();
            child_path.push("*".into());
            validate_volatile_schema(inner, &child_path, true, seen)?;
            child_path = path.to_vec();
            child_path.push("<key>".into());
            validate_volatile_schema(key, &child_path, true, seen)?;
        }
        SchemaKind::Tuple(list) | SchemaKind::Union(list) | SchemaKind::Intersect(list) => {
            for (index, child) in list.iter().enumerate() {
                let mut child_path = path.to_vec();
                child_path.push(index.to_string());
                validate_volatile_schema(child, &child_path, true, seen)?;
            }
        }
        SchemaKind::Lazy { cache, .. } => {
            if let Some(inner) = cache.read().expect("lazy schema poisoned").as_ref() {
                validate_volatile_schema(inner, path, true, seen)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Deep equality with the same volatile rule as cosmokit: two volatile references
/// are equal regardless of their current snapshots.
pub fn schema_deep_equal(a: &SchemaValue, b: &SchemaValue, strict: bool) -> bool {
    if matches!(a, SchemaValue::Volatile(_)) || matches!(b, SchemaValue::Volatile(_)) {
        return matches!(a, SchemaValue::Volatile(_)) && matches!(b, SchemaValue::Volatile(_));
    }
    if !strict && a.is_null() && b.is_null() {
        return true;
    }
    match (a, b) {
        (SchemaValue::Array(a), SchemaValue::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| schema_deep_equal(a, b, strict))
        }
        (SchemaValue::Object(a), SchemaValue::Object(b)) => {
            let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
            keys.into_iter().all(|key| match (a.get(key), b.get(key)) {
                (Some(a), Some(b)) => schema_deep_equal(a, b, strict),
                (None, None) => true,
                (Some(v), None) | (None, Some(v)) => !strict && v.is_null(),
            })
        }
        _ => a == b,
    }
}

/// Convenience constructors matching the upstream `z.object({...})` style.
pub fn object(entries: impl IntoIterator<Item = (impl Into<String>, Schema)>) -> Schema {
    Schema::object(
        entries
            .into_iter()
            .map(|(key, schema)| (key.into(), schema))
            .collect(),
    )
}

pub fn array(inner: Schema) -> Schema {
    Schema::array(inner)
}
pub fn dict(inner: Schema) -> Schema {
    Schema::dict(inner, None)
}
pub fn union(list: Vec<Schema>) -> Schema {
    Schema::union(list)
}
pub fn intersect(list: Vec<Schema>) -> Schema {
    Schema::intersect(list)
}
pub fn string() -> Schema {
    Schema::string()
}
pub fn number() -> Schema {
    Schema::number()
}
pub fn natural() -> Schema {
    Schema::natural()
}
pub fn percent() -> Schema {
    Schema::percent()
}
pub fn boolean() -> Schema {
    Schema::boolean()
}
pub fn constant(value: impl Into<SchemaValue>) -> Schema {
    Schema::constant(value)
}
pub fn any() -> Schema {
    Schema::any()
}
pub fn never() -> Schema {
    Schema::never()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn object_defaults_and_unknown_fields_match_non_strict_mode() {
        let schema = object([
            ("name", string().required(true)),
            ("enabled", boolean().default(true.into())),
        ]);
        let output = schema
            .validate_json(&json!({"name":"x","extra":1}))
            .unwrap();
        let snapshot = output.snapshot_json();
        assert_eq!(snapshot["enabled"], true);
        assert_eq!(snapshot["extra"], 1);
    }

    #[test]
    fn required_and_pattern_errors_carry_paths() {
        let schema = object([("name", string().required(true).pattern("^a+$", None))]);
        let error = schema.validate_json(&json!({"name":"bbb"})).unwrap_err();
        assert!(error.to_string().starts_with("$.name "));
    }

    #[test]
    fn union_and_intersect_validate_like_upstream() {
        let union = union(vec![string(), number()]);
        assert!(union.validate_json(&json!("x")).is_ok());
        assert!(union.validate_json(&json!(1)).is_ok());
        assert!(union.validate_json(&json!(true)).is_err());

        let mut left = BTreeMap::new();
        left.insert("a".into(), string().required(true));
        let mut right = BTreeMap::new();
        right.insert("b".into(), number().required(true));
        let both = intersect(vec![Schema::object(left), Schema::object(right)]);
        let output = both.validate_json(&json!({"a":"x","b":1})).unwrap();
        assert_eq!(output.snapshot_json()["a"], "x");
        assert_eq!(output.snapshot_json()["b"], 1);
    }

    #[test]
    fn volatile_wraps_output_and_entries_are_discoverable() {
        let schema = object([("token", string().volatile())]);
        let output = schema.validate_json(&json!({"token":"secret"})).unwrap();
        let entries = volatile_entries(&output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, ["token"]);
        assert_eq!(entries[0].reference.get().snapshot_json(), json!("secret"));
    }

    #[test]
    fn volatile_rejects_non_fixed_paths() {
        let schema = array(string().volatile());
        let error = schema.validate_json(&json!(["x"])).unwrap_err();
        assert!(error.to_string().contains("volatile fields require"));
    }

    #[test]
    fn bitset_accepts_keys_and_normalizes_to_number() {
        let mut bits = BTreeMap::new();
        bits.insert("read".into(), 1);
        bits.insert("write".into(), 2);
        let output = Schema::bitset(bits)
            .validate_json(&json!(["read", "write"]))
            .unwrap();
        assert_eq!(output.snapshot_number(), 3);
    }

    trait SnapshotNumber {
        fn snapshot_number(&self) -> u64;
    }
    impl SnapshotNumber for SchemaValue {
        fn snapshot_number(&self) -> u64 {
            self.snapshot_json().as_u64().unwrap()
        }
    }
}
