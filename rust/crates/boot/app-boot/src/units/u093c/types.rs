//! JSON Schema output and native graph inputs for boot-free configuration inspection.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/types.ts`. JSON Schema
//! documents are represented as [`serde_json::Value`] because the object-form
//! schema is an open keyword map; the typed surface covers the `x-cordis`
//! annotations, the entry/diagnostic rows, and the native graph protocol.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Object-form JSON Schema; vocabulary extensions are annotations, not executable validators.
pub type ConfigJsonSchema = Value;

/// A collection or projection diagnostic, without independently collected config values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigSchemaDiagnostic {
    pub level: DiagnosticLevel,
    /// Structural position in the discovered entry tree, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticLevel {
    Warning,
    Error,
}

impl ConfigSchemaDiagnostic {
    pub fn warning(path: Option<String>, message: impl Into<String>) -> Self {
        Self {
            level: DiagnosticLevel::Warning,
            path,
            message: message.into(),
        }
    }

    pub fn error(path: Option<String>, message: impl Into<String>) -> Self {
        Self {
            level: DiagnosticLevel::Error,
            path,
            message: message.into(),
        }
    }
}

/// Collection status of one declared entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigSchemaEntryStatus {
    Schema,
    Partial,
    Absent,
    Unsupported,
    Error,
}

/// Native Loader carrier, whose config is not interpolated as an ordinary plugin config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryTree {
    Group,
    Include,
}

/// One declared entry and its generated Config reference; include paths describe
/// discovery, not root JSON pointers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigSchemaEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Omitted when a malformed row has no literal plugin name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub status: ConfigSchemaEntryStatus,
    #[serde(default, rename = "configRef", skip_serializing_if = "Option::is_none")]
    pub config_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<EntryTree>,
}

/// JSON Schema for a composed entry list; `$defs.patchList` describes profile overlays.
///
/// The document root is a JSON object value; this type models the `x-cordis`
/// member so callers can read the annotations without re-validating the document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XCordisAnnotations {
    pub profile: String,
    /// False for error diagnostics, partial/unsupported/error entries, or ambiguous
    /// plugin-name schemas; includes disabled declarations.
    pub complete: bool,
    pub entries: Vec<ConfigSchemaEntry>,
    pub diagnostics: Vec<ConfigSchemaDiagnostic>,
    #[serde(rename = "patchSchema")]
    pub patch_schema: String,
}

/// Regex pattern annotation of a native schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativePattern {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<String>,
}

/// Native Schemastery graph protocol after its identity marker has been checked.
///
/// In the TypeScript runtime these nodes are live JavaScript objects carrying
/// the `Symbol.for('schemastery')` marker; in the native migration the graph is
/// a serialized snapshot. Numeric meta fields may be non-finite; the bridge
/// encodes `Infinity`, `-Infinity`, and `NaN` as those JSON strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeConfigSchema {
    #[serde(rename = "type")]
    pub type_: String,
    pub meta: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dict: Option<BTreeMap<String, NativeConfigSchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner: Option<Box<NativeConfigSchema>>,
    #[serde(default, rename = "sKey", skip_serializing_if = "Option::is_none")]
    pub s_key: Option<Box<NativeConfigSchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<NativeConfigSchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Opaque lazy-builder marker. Native execution cannot invoke JavaScript
    /// builder callbacks; unresolved lazy nodes surface the oracle error unless
    /// the caller supplies a pre-resolved inner schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<Value>,
}

impl NativeConfigSchema {
    /// Read one meta field as a JSON value.
    pub fn meta_value(&self, key: &str) -> Option<&Value> {
        self.meta.as_object().and_then(|meta| meta.get(key))
    }

    /// Whether the meta object carries an own property, including JSON null.
    pub fn meta_has(&self, key: &str) -> bool {
        self.meta
            .as_object()
            .is_some_and(|meta| meta.contains_key(key))
    }

    /// Read a meta field as a boolean flag; absent or non-boolean reads false.
    pub fn meta_flag(&self, key: &str) -> bool {
        self.meta_value(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Read a numeric meta field, accepting the bridge's non-finite string encoding.
    pub fn meta_number(&self, key: &str) -> Option<f64> {
        let value = self.meta_value(key)?;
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

    /// Read the regex pattern annotation.
    pub fn meta_pattern(&self) -> Option<NativePattern> {
        let value = self.meta_value("pattern")?;
        let source = value.get("source")?.as_str()?.to_owned();
        let flags = value
            .get("flags")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Some(NativePattern { source, flags })
    }

    /// Insert or replace a meta key, preserving every other annotation.
    pub fn with_meta_value(&self, key: &str, value: Value) -> Self {
        let mut node = self.clone();
        let mut meta = node.meta.as_object().cloned().unwrap_or_default();
        meta.insert(key.to_owned(), value);
        node.meta = Value::Object(meta);
        node
    }

    /// Remove one meta key.
    pub fn without_meta_value(&self, key: &str) -> Self {
        let mut node = self.clone();
        if let Some(meta) = node.meta.as_object_mut() {
            meta.remove(key);
        }
        node
    }

    /// Merge `over` meta fields over this node's meta, as object spread does.
    pub fn merged_meta(&self, over: &Value) -> Value {
        let mut base = self.meta.as_object().cloned().unwrap_or_default();
        if let Some(extra) = over.as_object() {
            for (key, value) in extra {
                base.insert(key.clone(), value.clone());
            }
        }
        Value::Object(base)
    }
}

/// Collected declaration used only while constructing the JSON Schema document.
#[derive(Debug, Clone, PartialEq)]
pub struct CollectedConfigEntry {
    pub entry: ConfigSchemaEntry,
    pub native: Option<NativeConfigSchema>,
}

impl CollectedConfigEntry {
    pub fn new(path: String, id: Option<String>, name: Option<String>) -> Self {
        Self {
            entry: ConfigSchemaEntry {
                path,
                id,
                name,
                status: ConfigSchemaEntryStatus::Error,
                config_ref: None,
                tree: None,
            },
            native: None,
        }
    }
}

/// Helper for building object-form schemas as JSON values.
pub fn schema_object(pairs: impl IntoIterator<Item = (String, Value)>) -> Value {
    Value::Object(Map::from_iter(pairs))
}
